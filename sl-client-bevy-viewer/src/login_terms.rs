//! The two things a grid can hold a login for until its user has read them
//! (`viewer-login-tos`): its **terms of service** and a **critical message**.
//!
//! A login is sent accepting neither (`LoginRequest::new` sends both
//! `agree_to_tos` and `read_critical` `false`, as the reference does). A grid
//! that wants either refuses with reason `tos` or `critical` and the text as
//! its message, which reaches the viewer as an [`SlLoginAgreement`] rather than
//! a disconnect. This module shows the text in the reference's window for it,
//! and sends the same login again with the flag set once the user accepts.
//!
//! - **The terms** (`floater_tos.xml`): the reference's heading, the terms,
//!   **I have read and consent to …**, and **Cancel** / **Continue**.
//!   Continue is greyed until the box is ticked, and the box until the terms
//!   are there to read: at once for a text, once the page has drawn for a
//!   page. Cancel ends the login with the reference's `MustAgreeToLogIn`
//!   words on the login screen, and a viewer started with credentials (with
//!   no screen to go back to) exits with an error.
//! - **A critical message** (`floater_critical.xml`): its heading, the message
//!   and **Continue**, which is the only way on, as in the reference.
//!
//! What the terms are ([`terms_body`]): a message that is a web address is
//! that page, and Second Life's are its terms page whatever the message says —
//! the reference ignores Second Life's message and loads its `real_url`. Any
//! other message is the terms as text. A page is drawn in an embedded browser
//! when the web engine runs; without it the window shows the address as text
//! with **Open in browser**, the reference's `EXTERNAL_TOS` road.
//!
//! The login sent again is the pending one prepared by
//! `LoginRequest::accepting`, which also drops a one-time code the reading has
//! likely let expire, so the grid challenges for a fresh one (the reference
//! prompts again: SL-18511).
//!
//! Deliberate differences: the terms page is `https`, not the reference's
//! `http` address; an OpenSim message that only *contains* an address is the
//! terms as text rather than navigated to whole; the windows are not modal,
//! but cannot be closed or minimized, so the login waits on them as it does on
//! a modal one.
//!
//! Reference (Firestorm, read-only): `llfloatertos.cpp`, `floater_tos.xml`,
//! `floater_critical.xml`, `lllogininstance.cpp` (`handleLoginFailure`,
//! `handleTOSResponse`).

use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui::{Checked, InteractionDisabled};
use bevy::ui_widgets::Activate;
use sl_client_bevy::{LoginRejectKind, SlLogin, SlLoginAgreement};
use sl_viewer_platform::system_browser::{ExternalUrl, open_in_system_browser};
use sl_viewer_ui_core::semantic::Busy;
use sl_viewer_ui_core::ui_text::set_editor_text;
use url::Url;

use crate::browser_widget::{
    BrowserView, BrowserViewSpec, SurfaceTrust, ValidatedMediaUrl, spawn_browser_view,
};
use crate::floater::{FloaterCaps, FloaterCommand, FloaterOp, FloaterSpec, spawn_floater};
use crate::i18n::Translated;
use crate::login_flow::PendingLogin;
use crate::media_engine::{MediaEngine, MediaSurfaces};
use crate::skin_palette::SkinPalette;
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_element::ElementCx;
use crate::ui_spawn::{ButtonKind, ButtonSpec, UiLabel, spawn_button, spawn_label};
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};

/// The terms window's stable id.
pub(crate) const TERMS_FLOATER_ID: &str = "login-terms";

/// The critical-message window's stable id.
pub(crate) const CRITICAL_FLOATER_ID: &str = "login-critical";

/// The windows' font size, in logical pixels.
const FONT: f32 = 14.0;

/// How many lines of text the windows' text fields open at; they grow with
/// the window.
const TEXT_LINES: f32 = 16.0;

/// Second Life's terms page: the reference's `real_url`, which it loads for
/// Second Life whatever the refusal's message says.
const SECOND_LIFE_TERMS_URL: &str = "https://secondlife.com/app/tos/";

/// What the terms window shows as the terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TermsBody {
    /// A page: drawn in the embedded browser, or named as an address to open.
    Page(Url),
    /// The terms themselves, as text.
    Text(String),
}

/// The terms a `tos` refusal with `message` holds a login to `login_uri` for:
/// the page `message` names when it is nothing but a web address, Second
/// Life's terms page on a Second Life grid, and otherwise `message` itself
/// (`LLFloaterTOS::postBuild`).
pub(crate) fn terms_body(message: &str, login_uri: &Url) -> TermsBody {
    let trimmed = message.trim();
    if let Ok(url) = Url::parse(trimmed)
        && matches!(url.scheme(), "http" | "https")
    {
        return TermsBody::Page(url);
    }
    if is_second_life(login_uri)
        && let Ok(url) = Url::parse(SECOND_LIFE_TERMS_URL)
    {
        return TermsBody::Page(url);
    }
    TermsBody::Text(message.to_owned())
}

/// Whether `login_uri` is one of Linden Lab's login servers (Second Life and
/// its beta grid).
fn is_second_life(login_uri: &Url) -> bool {
    login_uri
        .host_str()
        .is_some_and(|host| host == "lindenlab.com" || host.ends_with(".lindenlab.com"))
}

/// What a press in either window asks for.
#[derive(Message, Component, Debug, Clone, Copy, PartialEq, Eq)]
enum TermsRequest {
    /// Accept what the login was held for, and log in again.
    Continue,
    /// Decline the terms, which ends the login.
    Cancel,
    /// Open the terms page in the system browser.
    OpenInBrowser,
}

/// Sent when the user declines the terms of service: the login screen says
/// so, in the reference's `MustAgreeToLogIn` words.
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct LoginTermsDeclined;

/// The login being held, and for what.
#[derive(Resource, Debug, Default)]
struct HeldLogin(Option<Held>);

/// What a held login waits on.
#[derive(Debug, Clone)]
struct Held {
    /// The terms ([`LoginRejectKind::Tos`]) or a critical message
    /// ([`LoginRejectKind::CriticalMessage`]).
    kind: LoginRejectKind,
    /// The terms, for a login held for them.
    body: Option<TermsBody>,
}

/// The terms window's parts.
#[derive(Debug, Clone, Copy)]
struct TermsParts {
    /// The field the terms (or their address) are written to.
    text: Entity,
    /// The box the embedded page goes in.
    page: Entity,
    /// Open in browser.
    open: Entity,
    /// I have read and consent to ….
    agree: Entity,
    /// Continue.
    accept: Entity,
}

/// The critical-message window's parts.
#[derive(Debug, Clone, Copy)]
struct CriticalParts {
    /// The field the message is written to.
    text: Entity,
}

/// Both windows: their roots and their parts.
#[derive(Resource, Debug)]
struct TermsUi {
    /// The terms window.
    terms_root: Entity,
    /// Its parts.
    terms: TermsParts,
    /// The embedded page, once a page has been shown.
    view: Option<Entity>,
    /// The critical-message window.
    critical_root: Entity,
    /// Its parts.
    critical: CriticalParts,
}

/// The windows a grid can hold a login on, and the login sent again when the
/// user accepts.
pub(crate) struct LoginTermsPlugin;

impl Plugin for LoginTermsPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<TermsRequest>()
            .add_message::<LoginTermsDeclined>()
            .init_resource::<HeldLogin>()
            .add_systems(
                Startup,
                spawn_terms_floaters.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    show_the_held_login,
                    answer_the_held_login,
                    reflect_the_terms,
                )
                    .chain()
                    .run_if(resource_exists::<TermsUi>),
            );
    }
}

/// The terms window's [`FloaterSpec`]: the reference's 600 × 500, neither
/// closable nor minimizable (`floater_tos.xml`).
pub(crate) fn terms_floater_spec() -> FloaterSpec {
    held_floater_spec(TERMS_FLOATER_ID, "Terms of Service")
}

/// The critical-message window's [`FloaterSpec`], the same shape
/// (`floater_critical.xml`).
pub(crate) fn critical_floater_spec() -> FloaterSpec {
    held_floater_spec(CRITICAL_FLOATER_ID, "Message")
}

/// A window a held login waits on, with id `id` and fallback title `title`.
fn held_floater_spec(id: &'static str, title: &str) -> FloaterSpec {
    FloaterSpec {
        id,
        title: title.to_owned(),
        position: Vec2::new(240.0, 80.0),
        default_size: Some(Vec2::new(600.0, 500.0)),
        min_size: Some(Vec2::new(420.0, 320.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: false,
            closable: false,
            dockable: false,
        },
    }
}

/// Startup: both windows, hidden, with their content.
fn spawn_terms_floaters(mut commands: Commands, root: Res<UiRoot>) {
    let palette = SkinPalette::default();
    let terms = spawn_floater(&mut commands, root.0, terms_floater_spec());
    commands
        .entity(terms.title_text)
        .insert(Translated::new("login-terms-title"));
    let terms_parts = spawn_terms_content(&mut commands, terms.content, FONT, "", &palette);
    let critical = spawn_floater(&mut commands, root.0, critical_floater_spec());
    commands
        .entity(critical.title_text)
        .insert(Translated::new("login-critical-title"));
    let critical_parts =
        spawn_critical_content(&mut commands, critical.content, FONT, "", &palette);
    commands.insert_resource(TermsUi {
        terms_root: terms.root,
        terms: terms_parts,
        view: None,
        critical_root: critical.root,
        critical: critical_parts,
    });
}

/// A heading over a window's text, wrapping to the window's width.
fn spawn_heading(
    commands: &mut Commands,
    parent: Entity,
    key: &str,
    font_size: f32,
    palette: &SkinPalette,
) {
    let heading = spawn_label(
        commands,
        parent,
        UiLabel::key(key),
        palette.text_primary,
        font_size,
    );
    commands
        .entity(heading)
        .insert(Name::new(format!("{key}:heading")));
}

/// The read-only text field a window shows its text in, holding `text`.
fn spawn_text_field(
    commands: &mut Commands,
    parent: Entity,
    element: &'static str,
    font_size: f32,
    text: &str,
) -> Entity {
    spawn_text_input(
        commands,
        parent,
        &TextInputSpec {
            initial: text.to_owned(),
            font_size,
            visible_lines: TEXT_LINES,
            read_only: true,
            fill: true,
            tab_index: 1,
            name_key: Some("login-held-text-name"),
            ..TextInputSpec::new(element, TextInputKind::Multiline)
        },
    )
}

/// One of the windows' buttons, labelled by `key`, asking for `request`.
fn spawn_request_button(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    request: TermsRequest,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    let mut spec = ButtonSpec::bordered(UiLabel::key(key), key)
        .kind(ButtonKind::Headless)
        .tab_index(tab_index)
        .font_size(font_size);
    if request == TermsRequest::Continue {
        spec = spec.primary();
    }
    let button = spawn_button(commands, parent, spec).button;
    commands
        .entity(button)
        .insert(request)
        .observe(on_request_button);
    button
}

/// A window's button was activated: ask for what it does. A host without the
/// plugin (the gallery's specimen) has nowhere to ask.
fn on_request_button(
    activate: On<Activate>,
    buttons: Query<&TermsRequest>,
    requests: Option<MessageWriter<TermsRequest>>,
) {
    if let (Ok(request), Some(mut requests)) = (buttons.get(activate.entity), requests) {
        requests.write(*request);
    }
}

/// Build the terms window's content into `parent` at `font_size`, its text
/// field holding `text`: the heading, the text and the page box (one shown at
/// a time), Open in browser, the consent box and the Cancel / Continue row.
/// Shared by the live window and its specimen.
fn spawn_terms_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    text: &str,
    palette: &SkinPalette,
) -> TermsParts {
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..column(Val::Px(8.0))
            },
            Name::new("login-terms-body"),
            ChildOf(parent),
        ))
        .id();
    spawn_heading(commands, body, "login-terms-heading", font_size, palette);
    let text = spawn_text_field(commands, body, "login-terms-text", font_size, text);
    let page = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..column(Val::Px(0.0))
            },
            UiPanelShown(false),
            Name::new("login-terms-page"),
            ChildOf(body),
        ))
        .id();
    let open = spawn_request_button(
        commands,
        body,
        "login-terms-open",
        TermsRequest::OpenInBrowser,
        2,
        font_size,
    );
    commands.entity(open).insert(UiPanelShown(false));
    let agree = spawn_checkbox(
        commands,
        body,
        &CheckboxSpec {
            element: "login-terms-agree",
            label: "login-terms-agree".to_owned(),
            tab_index: 3,
            font_size,
            translate_label: true,
        },
    )
    .checkbox;
    let buttons = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                ..row(Val::Px(8.0))
            },
            Name::new("login-terms-buttons"),
            ChildOf(body),
        ))
        .id();
    let _cancel = spawn_request_button(
        commands,
        buttons,
        "login-terms-cancel",
        TermsRequest::Cancel,
        4,
        font_size,
    );
    let accept = spawn_request_button(
        commands,
        buttons,
        "login-terms-continue",
        TermsRequest::Continue,
        5,
        font_size,
    );
    commands.entity(accept).insert(InteractionDisabled);
    TermsParts {
        text,
        page,
        open,
        agree,
        accept,
    }
}

/// Build the critical-message window's content into `parent` at `font_size`,
/// its field holding `text`: the heading, the message and Continue. Shared by
/// the live window and its specimen.
fn spawn_critical_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    text: &str,
    palette: &SkinPalette,
) -> CriticalParts {
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..column(Val::Px(8.0))
            },
            Name::new("login-critical-body"),
            ChildOf(parent),
        ))
        .id();
    spawn_heading(commands, body, "login-critical-heading", font_size, palette);
    let text = spawn_text_field(commands, body, "login-critical-text", font_size, text);
    let buttons = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::FlexEnd,
                ..row(Val::Px(8.0))
            },
            Name::new("login-critical-buttons"),
            ChildOf(body),
        ))
        .id();
    let _accept = spawn_request_button(
        commands,
        buttons,
        "login-critical-continue",
        TermsRequest::Continue,
        2,
        font_size,
    );
    CriticalParts { text }
}

/// The terms window's gallery / `ui_test` specimen: terms given as text.
pub(crate) fn spawn_terms_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let _parts = spawn_terms_content(
        commands,
        parent,
        cx.font_size,
        &cx.text(
            "These are the terms of service of this grid. Read them before you go on: by \
             logging in you agree to them, and to the rules of the regions you visit.",
        ),
        &SkinPalette::default(),
    );
    parent
}

/// The critical-message window's gallery / `ui_test` specimen.
pub(crate) fn spawn_critical_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let _parts = spawn_critical_content(
        commands,
        parent,
        cx.font_size,
        &cx.text("The grid will be down for maintenance tonight from 22:00 for about two hours."),
        &SkinPalette::default(),
    );
    parent
}

/// The text contexts a field's text is replaced with.
#[derive(bevy::ecs::system::SystemParam)]
struct FieldWriter<'w, 's> {
    /// The fields' editors.
    fields: Query<'w, 's, &'static mut EditableText>,
    /// The font context.
    font_cx: ResMut<'w, FontCx>,
    /// The layout context.
    layout_cx: ResMut<'w, LayoutCx>,
}

impl FieldWriter<'_, '_> {
    /// Replace the text of the field `field` with `text`.
    fn write(&mut self, field: Entity, text: &str) {
        if let Ok(mut editable) = self.fields.get_mut(field) {
            set_editor_text(&mut editable, text, &mut self.font_cx, &mut self.layout_cx);
        }
    }
}

/// A login was held: put what it was held for in its window and show that
/// window in front, the consent box cleared. The terms of a page are drawn in
/// the embedded browser when the web engine runs, and named as an address to
/// open when it does not.
fn show_the_held_login(
    (mut held_logins, mut floaters): (
        MessageReader<SlLoginAgreement>,
        MessageWriter<FloaterCommand>,
    ),
    (mut commands, mut ui): (Commands, ResMut<TermsUi>),
    (pending, mut held): (Option<Res<PendingLogin>>, ResMut<HeldLogin>),
    (engine, surfaces): (Option<NonSend<MediaEngine>>, Option<NonSend<MediaSurfaces>>),
    mut fields: FieldWriter,
    (mut shown, mut views): (Query<&mut UiPanelShown>, Query<&mut BrowserView>),
) {
    for hold in held_logins.read() {
        let kind = hold.kind();
        let message = hold.0.message.as_str();
        info!("the grid holds the login for {}: {message}", hold.0.reason);
        let (show, hide) = if kind == LoginRejectKind::Tos {
            (ui.terms_root, ui.critical_root)
        } else {
            (ui.critical_root, ui.terms_root)
        };
        let body = (kind == LoginRejectKind::Tos).then(|| match &pending {
            Some(pending) => terms_body(message, &pending.params.login_uri),
            None => TermsBody::Text(message.to_owned()),
        });
        if kind == LoginRejectKind::Tos {
            let page = match &body {
                Some(TermsBody::Page(url)) => Some(url.clone()),
                Some(TermsBody::Text(_)) | None => None,
            };
            let drawn = page
                .as_ref()
                .filter(|_url| engine.as_ref().is_some_and(|engine| engine.has_web()));
            if let Some(url) = drawn {
                show_page(&mut commands, &mut ui, &mut views, surfaces.as_deref(), url);
            } else {
                let text = page.as_ref().map_or(message, Url::as_str);
                fields.write(ui.terms.text, text);
            }
            for (entity, visible) in [
                (ui.terms.page, drawn.is_some()),
                (ui.terms.text, drawn.is_none()),
                (ui.terms.open, page.is_some()),
            ] {
                set_shown(&mut shown, entity, visible);
            }
            commands.entity(ui.terms.agree).remove::<Checked>();
        } else {
            fields.write(ui.critical.text, message);
        }
        set_shown(&mut shown, hide, false);
        set_shown(&mut shown, show, true);
        floaters.write(FloaterCommand {
            floater: show,
            op: FloaterOp::BringToFront,
        });
        held.0 = Some(Held { kind, body });
    }
}

/// Point the terms window's embedded page at `url`, spawning it the first
/// time and navigating it after.
fn show_page(
    commands: &mut Commands,
    ui: &mut TermsUi,
    views: &mut Query<&mut BrowserView>,
    surfaces: Option<&MediaSurfaces>,
    url: &Url,
) {
    let validated = match ValidatedMediaUrl::from_url(url) {
        Ok(validated) => validated,
        Err(error) => {
            warn!("the terms page {url} cannot be shown ({error}); showing a blank page");
            ValidatedMediaUrl::blank()
        }
    };
    if let Some(view) = ui.view
        && let Ok(mut view) = views.get_mut(view)
    {
        match view.surface {
            Some(id) => {
                if let Some(slot) = surfaces.and_then(|surfaces| surfaces.get(id)) {
                    slot.surface.navigate(&validated);
                }
            }
            None => view.initial_url = validated,
        }
        return;
    }
    ui.view = Some(spawn_browser_view(
        commands,
        ui.terms.page,
        &BrowserViewSpec {
            initial_url: validated,
            trust: SurfaceTrust::Viewer,
            tab_index: 1,
            fixed_height: None,
        },
    ));
}

/// Show or hide `entity`, writing only a change.
fn set_shown(shown: &mut Query<&mut UiPanelShown>, entity: Entity, visible: bool) {
    if let Ok(mut panel) = shown.get_mut(entity)
        && panel.0 != visible
    {
        panel.0 = visible;
    }
}

/// Carry out the windows' requests. **Continue** sends the pending login again
/// accepting what it was held for (`LoginRequest::accepting`), once the terms
/// are consented to; **Cancel** declines the terms, which the login screen
/// says, and which ends a viewer started with credentials; **Open in browser**
/// opens the terms page in the system browser.
fn answer_the_held_login(
    mut requests: MessageReader<TermsRequest>,
    ui: Res<TermsUi>,
    (mut held, pending): (ResMut<HeldLogin>, Option<ResMut<PendingLogin>>),
    (consented, mut shown): (Query<Has<Checked>>, Query<&mut UiPanelShown>),
    login_screen: Option<Res<sl_viewer_world_view::session::LoginScreen>>,
    (mut logins, mut declined, mut exit): (
        MessageWriter<SlLogin>,
        MessageWriter<LoginTermsDeclined>,
        MessageWriter<AppExit>,
    ),
) {
    for request in requests.read() {
        let Some(waiting) = held.0.clone() else {
            continue;
        };
        let root = if waiting.kind == LoginRejectKind::Tos {
            ui.terms_root
        } else {
            ui.critical_root
        };
        match request {
            TermsRequest::Continue => {
                let terms = waiting.kind == LoginRejectKind::Tos;
                if terms && !consented.get(ui.terms.agree).unwrap_or(false) {
                    continue;
                }
                let Some(mut pending) = pending else {
                    warn!("a held login was accepted, but there is no login to send again");
                    return;
                };
                info!("accepted what the login was held for; logging in again");
                pending.params.request = pending.params.request.clone().accepting(waiting.kind);
                logins.write(pending.message());
                held.0 = None;
                set_shown(&mut shown, root, false);
                return;
            }
            TermsRequest::Cancel => {
                held.0 = None;
                set_shown(&mut shown, root, false);
                if login_screen.is_some() {
                    declined.write(LoginTermsDeclined);
                } else {
                    error!("the terms of service were declined; the login cannot go on");
                    exit.write(AppExit::error());
                }
            }
            TermsRequest::OpenInBrowser => {
                let Some(TermsBody::Page(url)) = &waiting.body else {
                    continue;
                };
                match ExternalUrl::parse(url.as_str()) {
                    Ok(external) => open_in_system_browser(&external),
                    Err(error) => warn!("the terms page {url} cannot be opened: {error}"),
                }
            }
        }
    }
}

/// Grey the consent box until the terms are there to read — at once for a
/// text, once the embedded page has drawn — and Continue until the box is
/// ticked.
fn reflect_the_terms(
    ui: Res<TermsUi>,
    held: Res<HeldLogin>,
    state: Query<(Has<Checked>, Has<InteractionDisabled>)>,
    busy: Query<Has<Busy>>,
    shown: Query<&UiPanelShown>,
    mut commands: Commands,
) {
    let holding_terms = held
        .0
        .as_ref()
        .is_some_and(|waiting| waiting.kind == LoginRejectKind::Tos);
    let page_shown = shown.get(ui.terms.page).is_ok_and(|panel| panel.0);
    let loading = page_shown && ui.view.is_some_and(|view| busy.get(view).unwrap_or(true));
    let readable = holding_terms && !loading;
    let Ok((ticked, _)) = state.get(ui.terms.agree) else {
        return;
    };
    for (entity, refuse) in [
        (ui.terms.agree, !readable),
        (ui.terms.accept, !(readable && ticked)),
    ] {
        if state
            .get(entity)
            .is_ok_and(|(_, disabled)| disabled != refuse)
        {
            if refuse {
                commands.entity(entity).insert(InteractionDisabled);
            } else {
                commands.entity(entity).remove::<InteractionDisabled>();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use url::Url;

    use super::{TermsBody, terms_body};

    /// A boxed error so tests can use `?`.
    type TestError = Box<dyn core::error::Error>;

    /// A message that is a web address is that page, on any grid.
    #[test]
    fn an_address_is_the_page_it_names() -> Result<(), TestError> {
        let opensim = Url::parse("http://127.0.0.1:9000/")?;
        assert_eq!(
            terms_body(" https://grid.example/tos.html\n", &opensim),
            TermsBody::Page(Url::parse("https://grid.example/tos.html")?)
        );
        Ok(())
    }

    /// Second Life's terms are its terms page, whatever the message says, as
    /// the reference loads its `real_url`.
    #[test]
    fn second_life_shows_its_terms_page() -> Result<(), TestError> {
        let page = TermsBody::Page(Url::parse("https://secondlife.com/app/tos/")?);
        for login in [
            "https://login.agni.lindenlab.com/cgi-bin/login.cgi",
            "https://login.aditi.lindenlab.com/cgi-bin/login.cgi",
        ] {
            assert_eq!(
                terms_body("You must agree to the terms.", &Url::parse(login)?),
                page,
                "{login}"
            );
        }
        Ok(())
    }

    /// Any other message is the terms as text — one that only contains an
    /// address included, and a host merely ending in the same letters.
    #[test]
    fn anything_else_is_the_terms_as_text() -> Result<(), TestError> {
        let message = "Read https://grid.example/tos.html and agree.";
        for login in [
            "http://127.0.0.1:9000/",
            "https://login.notlindenlab.com/cgi-bin/login.cgi",
        ] {
            assert_eq!(
                terms_body(message, &Url::parse(login)?),
                TermsBody::Text(message.to_owned()),
                "{login}"
            );
        }
        let file = "file:///etc/passwd";
        assert_eq!(
            terms_body(file, &Url::parse("http://127.0.0.1:9000/")?),
            TermsBody::Text(file.to_owned())
        );
        Ok(())
    }
}
