//! What the user is offered when a grid refuses them a place for its maturity
//! rating.
//!
//! Second Life keeps an agent out of a region rated above its maturity
//! preference: at a border with an alert the region repeats every ten seconds,
//! for a teleport with the teleport's failure
//! (`book/src/gridspec/teleport.md`). It refuses a claim or a purchase of such
//! land the same way. The refusal names the rating
//! ([`MaturityRefusal`]), and what helps depends on the account, as in the
//! reference's `handle_special_notification` and
//! `handle_teleport_access_blocked`:
//!
//! - an account that may not see the rating at all is told so, and pointed at
//!   the page on maturity ratings;
//! - one that may, but prefers not to, is offered the change of preference —
//!   and, for a teleport whose target is known, the teleport after it;
//! - one that prefers it already is out of step with the grid. Acknowledging
//!   that sends the preference again.
//!
//! The change is made by the preference's own conversation with the grid
//! ([`SetMaturityPreference`]), so it is retried, rolled back and reported like
//! one made in the preferences; the teleport waits for the grid to confirm it.
//!
//! A user who asked not to be shown a question is told with a tip instead. A
//! question still open is not asked again.
//!
//! Two deliberate differences from the reference. Its small maturity dialog,
//! raised for the refusal Second Life sends today, asks what
//! `TeleportEntryAccessBlocked_ChangeAndReTeleport` asks, so that notification
//! is used. And it changes its preference to the rating of the refused place
//! even where the user's is higher; here it is never lowered.

use std::collections::HashMap;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{Maturity, SlCommand, SlEvent, SlSessionEvent};

use crate::i18n::Translator;
use crate::intents::{BeginTeleportFlow, OpenWebBrowser, TeleportTarget, issue_teleport};
use crate::notifications::{NotificationResponse, OkCancel, OkOnly, ShowNotification, TemplateRef};
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::{
    MaturityCeiling, MaturityPreferenceSettled, MaturityRefusal, RefusedForMaturity,
    SetMaturityPreference, highest_shown_maturity,
};
use sl_viewer_settings::ViewerSettings;

/// The page on maturity ratings that an account kept out by its age is pointed
/// at: the reference's.
const KNOWLEDGE_BASE: &str =
    "http://wiki.secondlife.com/wiki/Linden_Lab_Official:Maturity_ratings:_an_overview";

/// The notifications one kind of refusal is answered with.
#[derive(Debug, Clone, Copy)]
struct Family {
    /// The account may not see the rating.
    adults_only: TemplateRef<OkCancel>,
    /// The same as a tip.
    notify_adults_only: &'static str,
    /// The preference excludes the rating: shall it be changed?
    change: TemplateRef<OkCancel>,
    /// The same as a tip.
    notify: &'static str,
    /// The preference includes the rating, which the grid does not know.
    /// `None` for land, which the reference answers with the tip.
    out_of_sync: Option<TemplateRef<OkOnly>>,
}

/// A refused border.
const REGION_ENTRY: Family = Family {
    adults_only: TemplateRef::new("RegionEntryAccessBlocked_AdultsOnlyContent"),
    notify_adults_only: "RegionEntryAccessBlocked_NotifyAdultsOnly",
    change: TemplateRef::new("RegionEntryAccessBlocked_Change"),
    notify: "RegionEntryAccessBlocked_Notify",
    out_of_sync: Some(TemplateRef::new(
        "RegionEntryAccessBlocked_PreferencesOutOfSync",
    )),
};

/// A refused claim of land.
const LAND_CLAIM: Family = Family {
    adults_only: TemplateRef::new("LandClaimAccessBlocked_AdultsOnlyContent"),
    notify_adults_only: "LandClaimAccessBlocked_NotifyAdultsOnly",
    change: TemplateRef::new("LandClaimAccessBlocked_Change"),
    notify: "LandClaimAccessBlocked_Notify",
    out_of_sync: None,
};

/// A refused purchase of land.
const LAND_BUY: Family = Family {
    adults_only: TemplateRef::new("LandBuyAccessBlocked_AdultsOnlyContent"),
    notify_adults_only: "LandBuyAccessBlocked_NotifyAdultsOnly",
    change: TemplateRef::new("LandBuyAccessBlocked_Change"),
    notify: "LandBuyAccessBlocked_Notify",
    out_of_sync: None,
};

/// A refused teleport that cannot be asked for again, such as a lure's.
const TELEPORT: Family = Family {
    adults_only: TemplateRef::new("TeleportEntryAccessBlocked_AdultsOnlyContent"),
    notify_adults_only: "TeleportEntryAccessBlocked_NotifyAdultsOnly",
    change: TemplateRef::new("TeleportEntryAccessBlocked_Change"),
    notify: "TeleportEntryAccessBlocked_Notify",
    out_of_sync: None,
};

/// A refused teleport whose target is known.
const TELEPORT_AGAIN: Family = Family {
    change: TemplateRef::new("TeleportEntryAccessBlocked_ChangeAndReTeleport"),
    ..TELEPORT
};

/// Every family, for the answers.
const FAMILIES: [Family; 5] = [REGION_ENTRY, LAND_CLAIM, LAND_BUY, TELEPORT, TELEPORT_AGAIN];

/// What helps against a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Remedy {
    /// Nothing: the account may not see the rating.
    None,
    /// Changing the preference.
    Change,
    /// Sending the preference again.
    Resync,
}

/// What helps an account against `refusal`, which prefers `preferred` and may
/// choose up to `ceiling` (`None` where no grid stated one, which holds nothing
/// back).
///
/// A teleport is offered the change even where the preference includes the
/// rating already, as the reference's dialog for it does: the change sends it
/// again.
fn remedy(refusal: MaturityRefusal, preferred: Maturity, ceiling: Option<Maturity>) -> Remedy {
    let may_choose = match ceiling {
        None | Some(Maturity::Unknown) => true,
        Some(ceiling) => refusal.rating.permitted_by(ceiling),
    };
    if !may_choose {
        Remedy::None
    } else if refusal.refused == RefusedForMaturity::Teleport
        || !refusal.rating.permitted_by(preferred)
    {
        Remedy::Change
    } else {
        Remedy::Resync
    }
}

/// The Fluent key of a rating's name.
const fn rating_key(rating: Maturity) -> &'static str {
    match rating {
        Maturity::Adult => "about-region-rating-adult",
        Maturity::Mature => "about-region-rating-mature",
        Maturity::Pg => "about-region-rating-pg",
        _ => "about-region-rating-unknown",
    }
}

/// A teleport to ask for again.
#[derive(Debug, Clone)]
pub(crate) struct RefusedTeleport {
    /// Where it went.
    pub(crate) target: TeleportTarget,
    /// What the progress display called that.
    pub(crate) destination: Option<String>,
}

/// A teleport was refused for its destination's rating, which the progress
/// display leaves to this module.
#[derive(Message, Debug, Clone)]
pub(crate) struct TeleportRefusedForMaturity {
    /// The refusal.
    pub(crate) refusal: MaturityRefusal,
    /// The teleport, where its target is known.
    pub(crate) teleport: Option<RefusedTeleport>,
}

/// A question that is open.
#[derive(Debug, Clone)]
struct Question {
    /// The rating it is about.
    rating: Maturity,
    /// The preference its OK sends.
    preference: Maturity,
    /// The teleport that follows.
    teleport: Option<RefusedTeleport>,
}

/// The questions the user has not answered, by their notification, and the
/// teleport waiting for the grid to confirm a changed preference.
#[derive(Resource, Debug, Default)]
struct MaturityQuestions {
    /// The open questions.
    open: HashMap<&'static str, Question>,
    /// The rating being asked for and the teleport that follows it.
    teleport: Option<(Maturity, RefusedTeleport)>,
}

/// What asking needs.
#[derive(SystemParam)]
struct Asker<'w> {
    /// Where the preference and the muted questions are kept.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The account's highest rating.
    ceiling: Option<Res<'w, MaturityCeiling>>,
    /// The questions already open.
    questions: ResMut<'w, MaturityQuestions>,
    /// Raises the notification.
    show: MessageWriter<'w, ShowNotification>,
    /// Names the rating.
    translator: Translator<'w>,
}

impl Asker<'_> {
    /// Ask about `refusal`, or say it with a tip where the user asked not to
    /// be asked.
    fn ask(&mut self, refusal: MaturityRefusal, teleport: Option<RefusedTeleport>) {
        let family = match (refusal.refused, &teleport) {
            (RefusedForMaturity::RegionEntry, _) => REGION_ENTRY,
            (RefusedForMaturity::LandClaim, _) => LAND_CLAIM,
            (RefusedForMaturity::LandBuy, _) => LAND_BUY,
            (RefusedForMaturity::Teleport, None) => TELEPORT,
            (RefusedForMaturity::Teleport, Some(_)) => TELEPORT_AGAIN,
        };
        let preferred = highest_shown_maturity(self.settings.as_deref(), self.ceiling.as_deref());
        let ceiling = self.ceiling.as_deref().and_then(|ceiling| ceiling.0);
        let (question, tip) = match remedy(refusal, preferred, ceiling) {
            Remedy::None => (Some(family.adults_only.name()), family.notify_adults_only),
            Remedy::Change => (Some(family.change.name()), family.notify),
            Remedy::Resync => (family.out_of_sync.map(TemplateRef::name), family.notify),
        };
        let muted = |name: &str| {
            self.settings
                .as_deref()
                .and_then(|settings| settings.store().get_bool(name).ok())
                .is_some_and(|shown| !shown)
        };
        let template = match question.filter(|name| !muted(name)) {
            Some(name) => match self.questions.open.get_mut(name) {
                Some(open) if open.rating == refusal.rating => {
                    // Asked already. A later teleport is the one wanted now.
                    open.teleport = teleport;
                    return;
                }
                // Open about another rating: an OK to that is none to this.
                Some(_other) => tip,
                None => {
                    self.questions.open.insert(
                        name,
                        Question {
                            rating: refusal.rating,
                            preference: if refusal.rating.permitted_by(preferred) {
                                preferred
                            } else {
                                refusal.rating
                            },
                            teleport,
                        },
                    );
                    name
                }
            },
            None => tip,
        };
        let rating = self.translator.get(rating_key(refusal.rating));
        self.show
            .write(ShowNotification::new(template).arg("REGIONMATURITY", rating.to_lowercase()));
    }
}

/// Ask about each refusal the grid sends.
fn ask_about_refusals(
    mut events: MessageReader<SlEvent>,
    mut teleports: MessageReader<TeleportRefusedForMaturity>,
    mut asker: Asker,
) {
    for event in events.read() {
        match &event.0 {
            // A login starts over: no question of the last one is open.
            SlSessionEvent::Account(_) => *asker.questions = MaturityQuestions::default(),
            SlSessionEvent::AlertMessage { alert_info, .. } => {
                let refusal = alert_info
                    .iter()
                    .find_map(MaturityRefusal::from_alert)
                    .filter(|refusal| refusal.refused != RefusedForMaturity::Teleport);
                if let Some(refusal) = refusal {
                    asker.ask(refusal, None);
                }
            }
            _ => {}
        }
    }
    for refused in teleports.read() {
        asker.ask(refused.refusal, refused.teleport.clone());
    }
}

/// Carry out the user's answers.
fn carry_out_answers(
    mut responses: MessageReader<NotificationResponse>,
    mut questions: ResMut<MaturityQuestions>,
    mut preference: MessageWriter<SetMaturityPreference>,
    mut browser: MessageWriter<OpenWebBrowser>,
) {
    for response in responses.read() {
        let Some(question) = questions.open.remove(response.template) else {
            continue;
        };
        let agreed = FAMILIES.iter().any(|family| {
            response.answer(family.change) == Some(OkCancel::Ok)
                || family
                    .out_of_sync
                    .is_some_and(|resync| response.answer(resync) == Some(OkOnly::Ok))
        });
        if agreed {
            preference.write(SetMaturityPreference(question.preference));
            questions.teleport = question
                .teleport
                .map(|teleport| (question.preference, teleport));
        } else if FAMILIES
            .iter()
            .any(|family| response.answer(family.adults_only) == Some(OkCancel::Ok))
        {
            browser.write(OpenWebBrowser::new_window(Some(KNOWLEDGE_BASE.to_owned())));
        }
    }
}

/// Ask for a refused teleport again once the grid has the preference that
/// admits it. A change the grid would not take is reported by the preference's
/// own conversation, and ends the matter.
fn teleport_again(
    mut settled: MessageReader<MaturityPreferenceSettled>,
    mut questions: ResMut<MaturityQuestions>,
    mut commands: MessageWriter<SlCommand>,
    mut begin: MessageWriter<BeginTeleportFlow>,
    rlv: RlvGate,
    mut world: Commands,
) {
    for outcome in settled.read() {
        let Some((_asked, teleport)) = questions
            .teleport
            .take_if(|(asked, _teleport)| *asked == outcome.asked)
        else {
            continue;
        };
        // A restriction that arrived since the first attempt holds this one
        // too.
        if outcome.asked.permitted_by(outcome.stored)
            && rlv.check_teleport_to(
                teleport.target.region_handle,
                &teleport.target.position,
                &mut world,
            )
        {
            issue_teleport(
                &mut commands,
                &mut begin,
                teleport.target,
                teleport.destination,
            );
        }
    }
}

/// Asks the user what to do about a refusal for a maturity rating, and does
/// it. Added by [`TeleportProgressPlugin`](crate::teleport_progress::TeleportProgressPlugin),
/// which hands the refused teleports over.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MaturityRefusalPlugin;

impl Plugin for MaturityRefusalPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MaturityQuestions>()
            .add_message::<TeleportRefusedForMaturity>()
            .add_message::<SetMaturityPreference>()
            .add_message::<MaturityPreferenceSettled>()
            .add_message::<OpenWebBrowser>()
            .add_systems(
                Update,
                (ask_about_refusals, carry_out_answers, teleport_again).chain(),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FAMILIES, KNOWLEDGE_BASE, MaturityQuestions, RefusedTeleport, Remedy,
        TeleportRefusedForMaturity, ask_about_refusals, carry_out_answers, remedy, teleport_again,
    };
    use crate::intents::{BeginTeleportFlow, OpenWebBrowser, TeleportTarget};
    use crate::notifications::{
        ButtonName, NotificationManager, NotificationResponse, ShowNotification, template,
    };
    use crate::world_api::{
        MaturityCeiling, MaturityPreferenceSettled, MaturityRefusal, RefusedForMaturity,
        SETTING_PREFERRED_MATURITY, SetMaturityPreference,
    };
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AlertInfo, Command, Maturity, RegionCoordinates, RegionHandle, SlCommand, SlEvent,
        SlSessionEvent, Vector,
    };
    use sl_settings::{SettingValue, SettingsStore};
    use sl_viewer_settings::ViewerSettings;

    /// The refusal of a region rated `rating`.
    const fn refused(refused: RefusedForMaturity, rating: Maturity) -> MaturityRefusal {
        MaturityRefusal { refused, rating }
    }

    /// What helps is chosen by the rating, the preference and the ceiling.
    #[test]
    fn the_remedy_follows_the_account() {
        use Maturity::{Adult, Mature, Pg};
        let border = |rating| refused(RefusedForMaturity::RegionEntry, rating);
        for (rating, preferred, ceiling, expected) in [
            (Mature, Pg, Some(Pg), Remedy::None),
            (Adult, Mature, Some(Mature), Remedy::None),
            (Mature, Pg, Some(Mature), Remedy::Change),
            (Mature, Pg, Some(Adult), Remedy::Change),
            (Adult, Pg, Some(Adult), Remedy::Change),
            (Adult, Mature, Some(Adult), Remedy::Change),
            (Adult, Mature, None, Remedy::Change),
            (Mature, Mature, Some(Adult), Remedy::Resync),
            (Mature, Adult, Some(Adult), Remedy::Resync),
            (Adult, Adult, Some(Adult), Remedy::Resync),
        ] {
            assert_eq!(
                remedy(border(rating), preferred, ceiling),
                expected,
                "{rating:?} refused to one that prefers {preferred:?} of {ceiling:?}"
            );
        }
        assert_eq!(
            remedy(
                refused(RefusedForMaturity::Teleport, Mature),
                Adult,
                Some(Adult)
            ),
            Remedy::Change,
            "a teleport is offered again whatever the viewer believes"
        );
    }

    /// Every tip is in the catalogue, which the questions' handles check as
    /// they are compiled.
    #[test]
    fn every_tip_is_catalogued() {
        for family in FAMILIES {
            assert!(template(family.notify).is_some(), "{}", family.notify);
            assert!(
                template(family.notify_adults_only).is_some(),
                "{}",
                family.notify_adults_only
            );
        }
    }

    /// An app asking and answering for an account that prefers `preferred` of
    /// `ceiling`.
    fn app(preferred: &str, ceiling: Maturity) -> App {
        let mut store = SettingsStore::new();
        for (name, value) in [
            (
                SETTING_PREFERRED_MATURITY,
                SettingValue::String(preferred.to_owned()),
            ),
            ("RegionEntryAccessBlocked_Change", SettingValue::Bool(true)),
        ] {
            store.register(name, value, "test").ok();
        }
        let mut app = App::new();
        crate::i18n::install_untranslated(&mut app);
        app.insert_resource(ViewerSettings::from_store_for_test(store))
            .insert_resource(MaturityCeiling(Some(ceiling)))
            .init_resource::<MaturityQuestions>()
            .add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .add_message::<BeginTeleportFlow>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<OpenWebBrowser>()
            .add_message::<TeleportRefusedForMaturity>()
            .add_message::<SetMaturityPreference>()
            .add_message::<MaturityPreferenceSettled>()
            .add_systems(
                Update,
                (ask_about_refusals, carry_out_answers, teleport_again).chain(),
            );
        app
    }

    /// Take the messages of one kind written so far.
    fn drain<M: Message>(app: &mut App) -> Vec<M> {
        app.world_mut()
            .resource_mut::<Messages<M>>()
            .drain()
            .collect()
    }

    /// The notifications raised so far, by name.
    fn raised(app: &mut App) -> Vec<&'static str> {
        drain::<ShowNotification>(app)
            .into_iter()
            .map(|show| show.template)
            .collect()
    }

    /// The region says that its border with one of `access` is shut.
    fn refuse_entry(app: &mut App, access: u8) {
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::AlertMessage {
                message: "no".to_owned(),
                alert_info: vec![AlertInfo {
                    message: "RegionEntryAccessBlocked".to_owned(),
                    extra_params: format!(
                        "<? LLSD/XML ?>\n<llsd><map><key>_region_access</key>\
                         <integer>{access}</integer></map></llsd>\n"
                    ),
                }],
                agents: Vec::new(),
            }));
        app.update();
    }

    /// The user presses `button` on `template`.
    fn answer(app: &mut App, template: &'static str, button: &'static str) {
        app.world_mut().write_message(NotificationResponse {
            id: NotificationManager::default().allocate_id(),
            template,
            button: Some(ButtonName::Borrowed(button)),
            ignored: false,
            input: None,
        });
        app.update();
    }

    /// A border is asked about once however often the region repeats itself,
    /// and the answer sends the preference.
    #[test]
    fn a_refused_border_offers_the_change_once() {
        let mut app = app("PG", Maturity::Adult);
        refuse_entry(&mut app, 21);
        refuse_entry(&mut app, 21);
        let shown = drain::<ShowNotification>(&mut app);
        assert_eq!(
            shown.iter().map(|show| show.template).collect::<Vec<_>>(),
            ["RegionEntryAccessBlocked_Change"]
        );
        answer(&mut app, "RegionEntryAccessBlocked_Change", "OK");
        assert_eq!(
            drain::<SetMaturityPreference>(&mut app),
            [SetMaturityPreference(Maturity::Mature)]
        );
        refuse_entry(&mut app, 21);
        assert_eq!(
            raised(&mut app),
            ["RegionEntryAccessBlocked_Change"],
            "answered, so asked anew"
        );
        answer(&mut app, "RegionEntryAccessBlocked_Change", "Cancel");
        assert_eq!(drain::<SetMaturityPreference>(&mut app), []);
    }

    /// A preference the grid does not know of is sent as it stands, not
    /// lowered to the rating of the region.
    #[test]
    fn an_out_of_step_preference_is_sent_again() {
        let mut app = app("A", Maturity::Adult);
        refuse_entry(&mut app, 21);
        assert_eq!(
            raised(&mut app),
            ["RegionEntryAccessBlocked_PreferencesOutOfSync"]
        );
        answer(
            &mut app,
            "RegionEntryAccessBlocked_PreferencesOutOfSync",
            "OK",
        );
        assert_eq!(
            drain::<SetMaturityPreference>(&mut app),
            [SetMaturityPreference(Maturity::Adult)]
        );
    }

    /// An account that may not see the rating is pointed at the page about it
    /// and offered no change.
    #[test]
    fn an_account_below_the_rating_is_pointed_at_the_page() {
        let mut app = app("M", Maturity::Mature);
        refuse_entry(&mut app, 42);
        assert_eq!(
            raised(&mut app),
            ["RegionEntryAccessBlocked_AdultsOnlyContent"]
        );
        answer(&mut app, "RegionEntryAccessBlocked_AdultsOnlyContent", "OK");
        assert_eq!(drain::<SetMaturityPreference>(&mut app), []);
        assert_eq!(
            drain::<OpenWebBrowser>(&mut app)
                .into_iter()
                .map(|open| open.url)
                .collect::<Vec<_>>(),
            [Some(KNOWLEDGE_BASE.to_owned())]
        );
    }

    /// A question the user asked not to see is a tip.
    #[test]
    fn a_muted_question_is_a_tip() {
        let mut app = app("PG", Maturity::Adult);
        app.world_mut()
            .resource_mut::<ViewerSettings>()
            .set_account("RegionEntryAccessBlocked_Change", SettingValue::Bool(false));
        refuse_entry(&mut app, 21);
        assert_eq!(raised(&mut app), ["RegionEntryAccessBlocked_Notify"]);
    }

    /// A refused teleport is asked for again once the grid has the preference,
    /// and not when it would not take it.
    #[test]
    fn a_refused_teleport_follows_the_confirmed_preference() {
        for (stored, teleports) in [(Maturity::Mature, 1), (Maturity::Pg, 0)] {
            let mut app = app("PG", Maturity::Adult);
            let target = TeleportTarget {
                region_handle: RegionHandle::from_grid(1000, 1000),
                position: RegionCoordinates::new(128.0, 128.0, 25.0),
                look_at: Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            };
            app.world_mut().write_message(TeleportRefusedForMaturity {
                refusal: refused(RefusedForMaturity::Teleport, Maturity::Mature),
                teleport: Some(RefusedTeleport {
                    target,
                    destination: Some("Rated".to_owned()),
                }),
            });
            app.update();
            let asked = "TeleportEntryAccessBlocked_ChangeAndReTeleport";
            assert_eq!(raised(&mut app), [asked]);
            answer(&mut app, asked, "OK");
            assert_eq!(
                drain::<SetMaturityPreference>(&mut app),
                [SetMaturityPreference(Maturity::Mature)]
            );
            assert_eq!(
                drain::<SlCommand>(&mut app).len(),
                0,
                "the grid has not confirmed it"
            );
            app.world_mut().write_message(MaturityPreferenceSettled {
                asked: Maturity::Mature,
                stored,
            });
            app.update();
            let sent = drain::<SlCommand>(&mut app);
            assert_eq!(
                sent.iter()
                    .filter(|command| matches!(command.0, Command::Teleport { .. }))
                    .count(),
                teleports,
                "stored {stored:?}"
            );
        }
    }
}
