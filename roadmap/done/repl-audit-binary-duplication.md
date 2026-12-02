---
id: repl-audit-binary-duplication
title: The two REPL binaries share ~400 near-verbatim lines and have already drifted
topic: repl
status: done
origin: static code audit (2026-08-26)
points: 5
---

Context: [context/repl.md](../context/repl.md).

`sl-repl-tokio/src/bin/sl-repl-tokio.rs` (775 lines) and
`sl-repl-bevy/src/bin/sl-repl-bevy.rs` (885) share roughly **400 lines** with a
twin, about 256 of them near-verbatim (at most two differing lines per block):

- **fully identical** (61 lines, zero differences): `grid_login_uri`,
  `resolve_login_uri`, `input_mode`, `replay_lines`;
- near-identical: the `PrinterWriter` / `MakeWriter` / `TerminalSink` stack
  (76 lines, 1 difference), `Subcommand` + `Options` + `InputMode` (48/2),
  `build_filters` + `init_logging` (56/2).

The only real divergence is `tokio::sync::mpsc` vs `crossbeam_channel` and
`mpsc::Sender<Command>` vs `MessageWriter<SlCommand>` — one trait's worth.

It has already cost something: `--http-proxy` / `SL_REPL_HTTP_PROXY` exists in
the tokio REPL and in `sl-survey` (`sl-survey.rs:143`) but **not** in
`sl-repl-bevy`, even though `sl_client_bevy::http_proxy::set_proxy` is public —
so the bevy REPL cannot be proxied.

Scope: a small runtime trait (send a command, receive events, receive
diagnostics) plus one shared binary skeleton. `ReplContext`
(`sl-repl/src/context.rs:35`) abstracts placeholder resolution, not the runtime,
so nothing covers this today.

All three binaries (`sl-repl-tokio`, `sl-repl-bevy`, `sl-survey`) have **zero
tests**, which is why the verbatim-duplicated `resolve_login_uri` ladder and
`sl-survey`'s `merge_bitmap` bit-walk (`sl-survey.rs:351`) are uncovered.

Two `sl-survey` defects to fold in (line numbers as of 2026-10-15): `:581`,
`:598`, `:979` — a `MapBlock` with
no name stores `""` via `unwrap_or_default()`, which `:598` then treats as a
valid re-login target (`warn!("... re-logging in at ")` and
`StartLocation::region("")`); and `:1098` —
`let (diag_tx, _diag_rx) = mpsc::channel(16);` drops the diagnostics receiver at
construction, so every protocol `Diagnostic` is discarded.

## Resolution (2026-12-02)

A new crate, `sl-repl-cli`, holds everything the two binaries shared:

- the command line (`Options`, `RunArgs`, `Subcommand`). `Binary` gives it each
  binary's own name, so help, man page, completion, the default `--channel` and
  the default `--log-file` still read `sl-repl-tokio` / `sl-repl-bevy`;
- `resolve_login_uri` / `grid_login_uri`, the `--http-proxy` option and the
  `check-script` / packaging sub-commands;
- the prompt-safe logging (`PrinterWriter`, `init_logging`), the line editor and
  replay threads (`start_input`), and the transcript recorder;
- `ReplDriver`, the loop body. It folds identity, capabilities, events and
  diagnostics into the context, fires the smoke battery, holds lines back while
  a `script` verb runs, and logs out at the end of input.

The runtime trait turned out to be a closure. The driver is synchronous and
takes a `FnMut(Command)`. The tokio loop collects the commands and awaits each
send; the Bevy system writes them as `SlCommand`s. Input lines arrive through a
`FnMut(String) -> bool` the same way. That avoids an orphan-rule trait over
tokio and crossbeam senders. The binaries went from 857 and 997 lines to 275
and 352. What is left in them is runtime wiring: the tokio `select!` loop and
inline MFA retry, and the Bevy app, its restart per MFA challenge and its plugin
configuration.

Drift fixed:

- `sl-repl-bevy` takes `--http-proxy` / `SL_REPL_HTTP_PROXY`.
- `sl-repl-bevy` exited 0 when the grid refused a login as "already logged in"
  and the login was not retried (a replay, or the user said no). It now fails
  the run (`Error::AlreadyLoggedIn`), as the tokio REPL always did.
- The transcript header's write errors were ignored with `.ok()`. They now
  fail opening the recorder.

`sl-survey`:

- A nameless `MapBlock` (`name: None`) is no longer stored as `""` and later
  used as a re-login target. A failed teleport to that region advances to the
  next one instead.
- The diagnostics receiver is kept and drained into `warn!` rather than dropped
  at construction. `sl-survey` never turns diagnostics on, so in practice none
  were being lost, but the channel now works if they are turned on.

Tests: 16 for `sl-repl-cli` (the login-URI ladder, binary-named defaults, proxy
application, replay pacing, yes/no answers, and the driver's identity, smoke,
end-of-session, line order and logout-once behaviour) and three for
`sl-survey` (`merge_bitmap`'s bit order and coverage count, and a nameless map
block that is no re-login target). Live check against the local OpenSim: both
binaries, with `--smoke --script`, logged in, fired the battery, ran the
replayed lines and logged out when the input ended.

The binaries themselves still have no tests of their own: their logic moved
into `sl-repl-cli`, where it is tested, and what is left in them needs a live
session.
