//! The loop body both REPL runtimes run.
//!
//! [`ReplDriver`] is synchronous and holds no channel: a runtime feeds it what
//! arrived (events, diagnostics, capabilities, input lines, the end of the
//! input, a timer tick) and hands it a closure that sends a command. The tokio
//! binary collects the commands and awaits each send; the Bevy binary writes
//! them as messages.

use std::collections::VecDeque;
use std::time::Instant;

use sl_proto::{AgentKey, CircuitCode, Command, Diagnostic, Event, Uuid};
use sl_repl::{
    MetaCommand, ReplAction, ScriptDriver, ScriptLine, ScriptOutput, SessionContext,
    format_command, format_diagnostic, format_event, help_lines, parse_line, smoke_battery,
};

/// Whether the session goes on after an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// Keep going.
    Continue,
    /// The session ended (logged out or disconnected).
    SessionEnded,
}

/// Where the REPL's input is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputState {
    /// Lines may still arrive.
    Open,
    /// The input ended; the logout waits for the held lines and verbs.
    Ended,
    /// The logout has been sent.
    LoggedOut,
}

/// The REPL's per-session state and the logic both runtimes share.
#[derive(Debug)]
pub struct ReplDriver {
    /// The placeholder context, seeded from login facts and updated from events.
    ctx: SessionContext,
    /// The `script` verbs.
    scripts: ScriptDriver,
    /// The lines held back while a `script` verb is in progress.
    held: VecDeque<String>,
    /// Where the input is.
    input: InputState,
    /// Whether to fire the read-only smoke battery on the region handshake.
    smoke: bool,
    /// Whether the smoke battery has already been fired this session.
    smoke_fired: bool,
    /// The logged-in avatar's agent id, once known.
    self_agent: Option<AgentKey>,
}

impl ReplDriver {
    /// A driver for a new session; `smoke` fires the smoke battery on the
    /// first region handshake.
    #[must_use]
    pub fn new(smoke: bool) -> Self {
        Self {
            ctx: SessionContext::new(),
            scripts: ScriptDriver::new(),
            held: VecDeque::new(),
            input: InputState::Open,
            smoke,
            smoke_fired: false,
            self_agent: None,
        }
    }

    /// The placeholder context.
    #[must_use]
    pub const fn context(&self) -> &SessionContext {
        &self.ctx
    }

    /// Fold the login's identity facts — which the event stream does not
    /// carry — into the context: `$self`, `$session` and `$circuit` once all
    /// three are known, and `$cap:Seed`.
    pub fn set_identity(
        &mut self,
        agent: Option<AgentKey>,
        session: Option<Uuid>,
        circuit: Option<CircuitCode>,
        seed_capability: Option<&str>,
    ) {
        if let (Some(agent), Some(session), Some(circuit)) = (agent, session, circuit) {
            self.ctx.set_identity(agent.uuid(), session, circuit);
        }
        if let Some(seed) = seed_capability {
            self.ctx.set_cap("Seed", seed);
        }
        self.self_agent = agent;
    }

    /// Replace the capability map `$cap:Name` resolves against.
    pub fn set_caps(&mut self, caps: impl IntoIterator<Item = (String, String)>) {
        self.ctx.set_caps(caps.into_iter().collect());
    }

    /// Handle one session event: fold it into the context, log it, let the
    /// `script` verbs see it, and fire the smoke battery on the first region
    /// handshake.
    pub fn on_event(
        &mut self,
        event: &Event,
        now: Instant,
        send: &mut impl FnMut(Command),
    ) -> Flow {
        self.ctx.apply_event(event);
        tracing::info!("{}", format_event(event, &self.ctx));
        let out = self.scripts.on_event(event, now);
        apply_script(out, &self.ctx, send);
        match event {
            Event::RegionHandshakeComplete => {
                if self.smoke && !self.smoke_fired {
                    self.smoke_fired = true;
                    if let Some(agent) = self.self_agent {
                        for command in smoke_battery(agent) {
                            send(command);
                        }
                    }
                }
                Flow::Continue
            }
            Event::LoggedOut | Event::Disconnected(_) => Flow::SessionEnded,
            _other => Flow::Continue,
        }
    }

    /// Log a diagnostic about the link itself.
    pub fn on_diagnostic(&self, diagnostic: &Diagnostic) {
        tracing::warn!("{}", format_diagnostic(diagnostic));
    }

    /// Take an input line; it is carried out by the next [`pump`](Self::pump)
    /// unless a `script` verb is still in progress.
    pub fn push_line(&mut self, raw: String) {
        self.held.push_back(raw);
    }

    /// The input has ended: once the held lines and verbs are done,
    /// [`pump`](Self::pump) logs out.
    pub fn end_input(&mut self) {
        if self.input == InputState::Open {
            self.input = InputState::Ended;
        }
    }

    /// Advance the `script` verbs' timers.
    pub fn tick(&mut self, now: Instant, send: &mut impl FnMut(Command)) {
        let out = self.scripts.tick(now);
        apply_script(out, &self.ctx, send);
    }

    /// Carry out the held lines — each one waits while a `script` verb is in
    /// progress, so the next line of a replayed script sees it finished — and
    /// log out once the input has ended and nothing is left to do.
    pub fn pump(&mut self, send: &mut impl FnMut(Command)) {
        while !self.scripts.is_busy()
            && let Some(raw) = self.held.pop_front()
        {
            self.handle_input(&raw, send);
        }
        if self.input == InputState::Ended && self.held.is_empty() && !self.scripts.is_busy() {
            self.input = InputState::LoggedOut;
            send(Command::Logout);
        }
    }

    /// Handle one input line: a meta command updates the context, a grid
    /// command is resolved against the context and sent, a `script` verb is
    /// started on the driver, and anything malformed is logged.
    fn handle_input(&mut self, raw: &str, send: &mut impl FnMut(Command)) {
        match parse_line(raw) {
            Ok(None) => {}
            Ok(Some(ReplAction::Meta(meta))) => apply_meta(meta, &mut self.ctx),
            Ok(Some(ReplAction::Command(pending))) => match pending.resolve(&self.ctx) {
                Ok(command) => {
                    tracing::info!("{}", format_command(&command, &self.ctx));
                    send(command);
                }
                Err(error) => tracing::warn!("could not build command: {error}"),
            },
            Ok(Some(ReplAction::Script(request))) => match request.resolve(&self.ctx) {
                Ok(verb) => {
                    let out = self.scripts.start(verb, Instant::now());
                    apply_script(out, &self.ctx, send);
                }
                Err(error) => tracing::warn!("could not start script verb: {error}"),
            },
            Err(error) => tracing::warn!("could not parse line: {error}"),
        }
    }
}

/// Apply a parsed REPL meta command to the placeholder context.
fn apply_meta(meta: MetaCommand, ctx: &mut SessionContext) {
    match meta {
        MetaCommand::Comment(_) | MetaCommand::Sleep(_) => {}
        MetaCommand::Set { name, value } => ctx.set_var(&name, &value),
        MetaCommand::Unset(name) => {
            let _removed = ctx.unset_var(&name);
        }
        MetaCommand::Vars => {
            for (name, value) in ctx.vars() {
                tracing::info!("var ${name} = {value}");
            }
        }
        MetaCommand::Help(name) => match help_lines(name.as_deref()) {
            Ok(lines) => {
                for line in lines {
                    tracing::info!("{line}");
                }
            }
            Err(error) => tracing::warn!("{error}"),
        },
    }
}

/// Log a `script` verb's lines and send its commands.
fn apply_script(out: ScriptOutput, ctx: &SessionContext, send: &mut impl FnMut(Command)) {
    for line in out.lines {
        match line {
            ScriptLine::Info(text) => tracing::info!("{text}"),
            ScriptLine::Warn(text) => tracing::warn!("{text}"),
        }
    }
    for command in out.commands {
        tracing::info!("{}", format_command(&command, ctx));
        send(command);
    }
}

#[cfg(test)]
mod test {
    use super::{Flow, ReplDriver};
    use pretty_assertions::assert_eq;
    use sl_proto::{AgentKey, CircuitCode, Command, DisconnectReason, Event, Uuid};
    use sl_repl::{ReplContext as _, smoke_battery};
    use std::time::Instant;

    /// The agent the tests log in as.
    fn agent() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0x1234))
    }

    /// Hand `event` to `driver`, returning the flow and the commands it sent.
    fn event(driver: &mut ReplDriver, event: &Event) -> (Flow, Vec<Command>) {
        let mut commands = Vec::new();
        let flow = driver.on_event(event, Instant::now(), &mut |command| commands.push(command));
        (flow, commands)
    }

    /// Pump `driver`, returning the commands it sent.
    fn pump(driver: &mut ReplDriver) -> Vec<Command> {
        let mut commands = Vec::new();
        driver.pump(&mut |command| commands.push(command));
        commands
    }

    /// Whether `commands` is exactly one logout.
    fn is_one_logout(commands: &[Command]) -> bool {
        matches!(commands, [Command::Logout])
    }

    #[test]
    fn identity_seeds_the_placeholders() {
        let mut driver = ReplDriver::new(false);
        driver.set_identity(
            Some(agent()),
            Some(Uuid::from_u128(0x5678)),
            Some(CircuitCode(42)),
            Some("http://seed.example/"),
        );
        assert_eq!(
            driver.context().resolve_placeholder("self"),
            Some(Uuid::from_u128(0x1234).to_string())
        );
        assert_eq!(
            driver.context().resolve_placeholder("circuit"),
            Some("42".to_owned())
        );
        assert_eq!(
            driver.context().resolve_placeholder("cap:Seed"),
            Some("http://seed.example/".to_owned())
        );
    }

    #[test]
    fn the_smoke_battery_fires_once_on_the_first_handshake() {
        let mut driver = ReplDriver::new(true);
        driver.set_identity(Some(agent()), None, None, None);
        let (flow, first) = event(&mut driver, &Event::RegionHandshakeComplete);
        assert_eq!(flow, Flow::Continue);
        assert_eq!(first.len(), smoke_battery(agent()).len());
        let (_flow, second) = event(&mut driver, &Event::RegionHandshakeComplete);
        assert!(second.is_empty(), "the battery fires only once a session");
    }

    #[test]
    fn without_smoke_a_handshake_sends_nothing() {
        let mut driver = ReplDriver::new(false);
        driver.set_identity(Some(agent()), None, None, None);
        let (_flow, commands) = event(&mut driver, &Event::RegionHandshakeComplete);
        assert!(commands.is_empty(), "no --smoke, no battery");
    }

    #[test]
    fn logging_out_or_disconnecting_ends_the_session() {
        let mut driver = ReplDriver::new(false);
        for ended in [
            Event::LoggedOut,
            Event::Disconnected(DisconnectReason::ProtocolError),
        ] {
            assert_eq!(event(&mut driver, &ended).0, Flow::SessionEnded);
        }
    }

    #[test]
    fn lines_run_in_order_and_the_end_of_input_logs_out_once() {
        let mut driver = ReplDriver::new(false);
        driver.push_line("set greeting hello".to_owned());
        driver.push_line("logout".to_owned());
        driver.push_line("not_a_command".to_owned());
        let commands = pump(&mut driver);
        assert!(
            is_one_logout(&commands),
            "only `logout` is a command: {commands:?}"
        );
        assert_eq!(
            driver.context().resolve_placeholder("greeting"),
            Some("hello".to_owned())
        );

        driver.end_input();
        let commands = pump(&mut driver);
        assert!(
            is_one_logout(&commands),
            "the end of input logs out: {commands:?}"
        );
        assert!(pump(&mut driver).is_empty(), "and only once");
    }

    #[test]
    fn open_input_never_logs_out() {
        let mut driver = ReplDriver::new(false);
        assert!(pump(&mut driver).is_empty(), "the input is still open");
    }
}
