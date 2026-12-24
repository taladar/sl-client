//! The command line against a scripted viewer at the far end of a channel
//! pair: what each verb asks the viewer, what it prints as text and as JSON,
//! how a failure reads, and how `attach` runs a script of lines.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::Parser as _;
use pretty_assertions::assert_eq;
use serde_json::json;
use sl_automation_proto::{
    AutomationError, Bounds, EnvironmentReadout, GroundPoint, Locator, NodeId, NodeState,
    NodeVisibility, PROTOCOL_VERSION, PointerButton, Probe, ProbeReadout, Request, RequestBody,
    Response, ResponseBody, Role, SkyReadout, UiNode, ViewerIdentity, ViewerMessage, WaitCondition,
    WaterReadout, WorldAction,
};
use sl_viewer_driver::{Viewer, ViewerOptions};
use tokio::sync::mpsc::unbounded_channel;

use crate::attach;
use crate::cli::{Cli, Command, Verb};
use crate::output::Printer;
use crate::verbs;

/// The boxed error every test here reports through.
type TestError = Box<dyn core::error::Error>;

/// A viewer's answer to a request body.
type Script = dyn Fn(&RequestBody) -> Result<ResponseBody, Box<AutomationError>> + Send + Sync;

/// The Build window's disabled Apply button, inside the window.
fn apply_button() -> UiNode {
    UiNode {
        id: NodeId(2),
        role: Role::Button,
        name: Some("Apply".to_owned()),
        name_key: Some("build-apply".to_owned()),
        test_id: Some("build.apply".to_owned()),
        states: BTreeSet::from([NodeState::Disabled]),
        value: None,
        color: None,
        level: None,
        accelerator: None,
        bounds: Bounds {
            x: 10.0,
            y: 20.0,
            width: 60.0,
            height: 24.0,
        },
        visibility: NodeVisibility::Visible,
        children: Vec::new(),
    }
}

/// The Build window, holding the Apply button.
fn build_window() -> UiNode {
    UiNode {
        id: NodeId(1),
        role: Role::Window,
        name: Some("Build".to_owned()),
        name_key: None,
        test_id: Some("floater:build".to_owned()),
        states: BTreeSet::new(),
        value: None,
        color: None,
        level: None,
        accelerator: None,
        bounds: Bounds {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 400.0,
        },
        visibility: NodeVisibility::Visible,
        children: vec![apply_button()],
    }
}

/// A scripted viewer answering each request by `script` (a hello by
/// itself), recording every request body in the list it answers with.
async fn scripted(
    script: Arc<Script>,
) -> Result<(Viewer, Arc<Mutex<Vec<RequestBody>>>), TestError> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (requests, mut incoming) = unbounded_channel::<Request>();
    let (outgoing, messages) = unbounded_channel();
    let record = Arc::clone(&seen);
    drop(tokio::spawn(async move {
        while let Some(Request { id, body }) = incoming.recv().await {
            if let Ok(mut seen) = record.lock() {
                seen.push(body.clone());
            }
            let result = match &body {
                RequestBody::Hello => Ok(ResponseBody::Hello {
                    protocol: PROTOCOL_VERSION,
                    viewer: ViewerIdentity {
                        viewer: "scripted".to_owned(),
                        version: "0.0.0".to_owned(),
                        pid: 7,
                        grid: Some("fake".to_owned()),
                        agent_name: Some("Stage a".to_owned()),
                        agent_id: None,
                    },
                }),
                other => script(other).map_err(|error| *error),
            };
            let _sent = outgoing.send(ViewerMessage::Response(Box::new(Response {
                id,
                result,
                report: None,
            })));
        }
    }));
    let options = ViewerOptions::new("a").with_timeout(Duration::from_secs(1));
    let viewer = Viewer::over_link(requests, messages, options).await?;
    Ok((viewer, seen))
}

/// What `verb` prints on the scripted viewer, as text or JSON, and what it
/// asked.
async fn run_verb(
    script: Arc<Script>,
    arguments: &[&str],
    json: bool,
) -> Result<(String, Vec<RequestBody>), TestError> {
    let cli = Cli::try_parse_from(["sl-viewer-ctl"].iter().chain(arguments))?;
    let Command::Verb(verb) = cli.command else {
        return Err(format!("{arguments:?} is not a verb").into());
    };
    let (viewer, seen) = scripted(script).await?;
    let mut printer = Printer::new(Vec::new(), json);
    verbs::run(&viewer, &verb, &mut printer, core::future::pending()).await?;
    let printed = String::from_utf8(printer.into_inner())?;
    let asked = seen
        .lock()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|body| !matches!(body, RequestBody::Hello))
        .cloned()
        .collect();
    Ok((printed, asked))
}

/// The Apply button's locator, as the acceptance writes it.
const APPLY: &str = "window[test_id=floater:build] >> button[name_key=build-apply]";

/// The locator [`APPLY`] parses to.
fn apply_locator() -> Locator {
    Locator::role(Role::Button)
        .name_key("build-apply")
        .within(Locator {
            role: Some(Role::Window),
            ..Locator::test_id("floater:build")
        })
}

#[test]
fn a_selector_argument_parses_in_the_grammar_or_as_json() -> Result<(), TestError> {
    let grammar = Cli::try_parse_from(["sl-viewer-ctl", "click", APPLY])?;
    let json = serde_json::to_string(&apply_locator())?;
    let as_json = Cli::try_parse_from(["sl-viewer-ctl", "click", json.as_str()])?;
    for cli in [grammar, as_json] {
        match cli.command {
            Command::Verb(Verb::Click { selector, .. }) => assert_eq!(selector, apply_locator()),
            other => return Err(format!("parsed as {other:?}").into()),
        }
    }
    let refused = Cli::try_parse_from(["sl-viewer-ctl", "click", "knob[name=OK]"])
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(
        refused.contains("column 1: unknown role `knob`"),
        "the grammar's error reaches the user: {refused}"
    );
    Ok(())
}

#[tokio::test]
async fn click_asks_for_a_click_and_prints_the_node() -> Result<(), TestError> {
    let (printed, asked) = run_verb(
        Arc::new(|_body| {
            Ok(ResponseBody::Done {
                node: apply_button(),
            })
        }),
        &["click", "--right", APPLY],
        false,
    )
    .await?;
    assert_eq!(
        printed,
        "right-clicked button \"Apply\" key=build-apply #build.apply at 10,20 60x24 [disabled]\n"
    );
    match asked.as_slice() {
        [
            RequestBody::Click {
                locator,
                button: PointerButton::Right,
                double: false,
                ..
            },
        ] => assert_eq!(*locator, apply_locator()),
        other => return Err(format!("asked {other:?}").into()),
    }
    Ok(())
}

/// The Build window's title bar, by its test id.
const TITLE_BAR: &str = "window[test_id=floater:build] >> [test_id=floater-title-bar]";

#[tokio::test]
async fn drag_onto_asks_for_a_drop_and_prints_the_target() -> Result<(), TestError> {
    let (printed, asked) = run_verb(
        Arc::new(|_body| {
            Ok(ResponseBody::Done {
                node: build_window(),
            })
        }),
        &["drag", APPLY, "--onto", "window[test_id=floater:build]"],
        false,
    )
    .await?;
    assert_eq!(
        printed,
        "dropped onto window \"Build\" #floater:build at 0,0 300x400\n"
    );
    match asked.as_slice() {
        [RequestBody::DragTo { source, target, .. }] => {
            assert_eq!(*source, apply_locator());
            assert_eq!(
                *target,
                Locator {
                    role: Some(Role::Window),
                    ..Locator::test_id("floater:build")
                }
            );
        }
        other => return Err(format!("asked {other:?}").into()),
    }
    Ok(())
}

#[tokio::test]
async fn a_ground_double_click_asks_for_the_point_and_prints_the_landing() -> Result<(), TestError>
{
    let (printed, asked) = run_verb(
        Arc::new(|_body| {
            Ok(ResponseBody::GroundDone {
                hit_point: [20.0, 128.0, 25.5],
            })
        }),
        &[
            "world",
            "ground-double-click",
            "Next Door",
            "20,128",
            "--no-reveal",
        ],
        false,
    )
    .await?;
    assert_eq!(
        printed,
        "double-clicked the ground at <20,128> in \"Next Door\", landing at <20,128,25.5>\n"
    );
    match asked.as_slice() {
        [
            RequestBody::GroundAction {
                ground,
                action,
                reveal,
                ..
            },
        ] => {
            assert_eq!(*ground, GroundPoint::new("Next Door", 20.0, 128.0));
            assert_eq!(*action, WorldAction::DoubleClick);
            assert!(!reveal, "--no-reveal");
        }
        other => return Err(format!("asked {other:?}").into()),
    }
    assert!(
        Cli::try_parse_from([
            "sl-viewer-ctl",
            "world",
            "ground-double-click",
            "Home",
            "256,1"
        ])
        .is_err(),
        "a point past the region's edge is refused"
    );
    Ok(())
}

#[tokio::test]
async fn drag_by_takes_a_negative_offset_and_prints_the_pressed_node() -> Result<(), TestError> {
    let script: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::Done {
            node: apply_button(),
        })
    });
    let (printed, asked) = run_verb(
        Arc::clone(&script),
        &["drag", TITLE_BAR, "--by", "-40.5,12"],
        false,
    )
    .await?;
    assert_eq!(
        printed,
        "dragged button \"Apply\" key=build-apply #build.apply at 10,20 60x24 [disabled]\n"
    );
    match asked.as_slice() {
        [RequestBody::DragBy { source, offset, .. }] => {
            assert_eq!(source.to_string(), TITLE_BAR);
            assert_eq!(format!("{offset:?}"), "[-40.5, 12.0]");
        }
        other => return Err(format!("asked {other:?}").into()),
    }
    let (json, _asked) =
        run_verb(script, &["--json", "drag", TITLE_BAR, "--by=0,-3"], true).await?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(parsed.pointer("/done"), Some(&json!("dragged")), "{json}");
    assert_eq!(
        parsed.pointer("/node/test_id"),
        Some(&json!("build.apply")),
        "{json}"
    );
    Ok(())
}

#[tokio::test]
async fn press_hold_asks_for_the_key_held_that_many_frames() -> Result<(), TestError> {
    let script: Arc<Script> = Arc::new(|_body| Ok(ResponseBody::Pressed));
    let (printed, asked) = run_verb(script, &["press", "w", "--hold", "90"], false).await?;
    assert_eq!(printed, "pressed w\n");
    match asked.as_slice() {
        [RequestBody::Press { keys, hold_frames }] => {
            assert_eq!(keys, "w");
            assert_eq!(*hold_frames, 90);
        }
        other => return Err(format!("asked {other:?}").into()),
    }
    Ok(())
}

#[test]
fn drag_refuses_both_destinations_neither_and_a_malformed_offset() {
    let refusal = |arguments: &[&str]| {
        Cli::try_parse_from(["sl-viewer-ctl", "drag", TITLE_BAR].iter().chain(arguments))
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default()
    };
    let both = refusal(&["--onto", APPLY, "--by", "1,2"]);
    assert!(both.contains("cannot be used with"), "{both}");
    let neither = refusal(&[]);
    assert!(
        neither.contains("the following required arguments were not provided"),
        "{neither}"
    );
    for malformed in ["12", "1,two", "1,inf", ","] {
        let refused = refusal(&["--by", malformed]);
        assert!(
            refused.contains("is not") && refused.contains(malformed),
            "{malformed}: {refused}"
        );
    }
}

#[tokio::test]
async fn a_tree_prints_indented_and_cut_to_its_depth() -> Result<(), TestError> {
    let script: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::Snapshot {
            roots: vec![build_window()],
        })
    });
    let (whole, _asked) = run_verb(Arc::clone(&script), &["tree"], false).await?;
    assert_eq!(
        whole,
        "window \"Build\" #floater:build at 0,0 300x400\n  button \"Apply\" key=build-apply \
         #build.apply at 10,20 60x24 [disabled]\n"
    );
    let (cut, _asked) = run_verb(Arc::clone(&script), &["tree", "--depth", "0"], false).await?;
    assert_eq!(
        cut,
        "window \"Build\" #floater:build at 0,0 300x400\n  … 1 more\n"
    );
    let (json, _asked) = run_verb(script, &["--json", "tree", "--depth", "0"], true).await?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(
        parsed.pointer("/0/children"),
        None,
        "the JSON is cut the same way: {json}"
    );
    Ok(())
}

#[tokio::test]
async fn environment_reads_the_probe_and_prints_the_sky() -> Result<(), TestError> {
    let day_asset = serde_json::from_value(json!("00000000-0000-0000-0000-000000000001"))?;
    let script: Arc<Script> = Arc::new(move |_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::Environment(EnvironmentReadout {
                sky: Some(SkyReadout {
                    name: "Midday".to_owned(),
                    ambient: [1.0, 0.0, 0.0],
                    haze_density: 0.7,
                    sun: [0.0, core::f32::consts::FRAC_PI_4],
                }),
                local_sky: true,
                transition: Some(0.5),
                water: Some(WaterReadout {
                    name: "Default".to_owned(),
                    fog_density: 4.0,
                }),
                previewing: vec!["settings-editor-sky".to_owned()],
                local: sl_automation_proto::LocalLayerReadout {
                    day: Some(sl_automation_proto::LocalTrackReadout {
                        name: "Sunrise".to_owned(),
                        asset: Some(day_asset),
                    }),
                    sky: None,
                    water: Some(sl_automation_proto::LocalTrackReadout {
                        name: "Edited".to_owned(),
                        asset: None,
                    }),
                },
                clouds_paused: true,
            }),
        })
    });
    let (printed, asked) = run_verb(Arc::clone(&script), &["environment"], false).await?;
    assert_eq!(
        printed,
        "sky      Midday\nambient  1.000000, 0.000000, 0.000000\nhaze     0.700000\nsun      \
         azimuth 0.0°, elevation 45.0°\nwater    Default, fog density 4.000000\nlayer    \
         local\nlocal    day Sunrise (00000000-0000-0000-0000-000000000001)\nlocal    water \
         Edited (no asset)\nfading   50%\npreview  settings-editor-sky\nclouds   paused\n"
    );
    match asked.as_slice() {
        [
            RequestBody::Read {
                probe: Probe::Environment,
            },
        ] => {}
        other => return Err(format!("asked {other:?}").into()),
    }
    let (json, _asked) = run_verb(script, &["--json", "environment"], true).await?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(parsed.pointer("/local_sky"), Some(&json!(true)), "{json}");
    Ok(())
}

#[tokio::test]
async fn particles_reads_the_probe_and_prints_a_cloud_a_line() -> Result<(), TestError> {
    let source = serde_json::from_value(json!("00000000-0000-0000-0000-00000000009a"))?;
    let script: Arc<Script> = Arc::new(move |_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::Particles(sl_automation_proto::ParticlesReadout {
                clouds: vec![sl_automation_proto::ParticleCloudReadout {
                    full_id: source,
                    cloud: 77,
                    live: 25,
                    shown: true,
                    shown_frames: 300,
                    emptied: 0,
                    restarts: 1,
                }],
            }),
        })
    });
    let (printed, asked) = run_verb(Arc::clone(&script), &["particles"], false).await?;
    assert_eq!(
        printed,
        "source   00000000-0000-0000-0000-00000000009a cloud 77: 25 live, drawn, shown 300 \
         frame(s), emptied 0 time(s), restarted 1 time(s)\n"
    );
    match asked.as_slice() {
        [
            RequestBody::Read {
                probe: Probe::Particles,
            },
        ] => {}
        other => return Err(format!("asked {other:?}").into()),
    }
    let (json, _asked) = run_verb(script, &["--json", "particles"], true).await?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(parsed.pointer("/clouds/0/live"), Some(&json!(25)), "{json}");

    let none: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::Particles(sl_automation_proto::ParticlesReadout::default()),
        })
    });
    let (printed, _asked) = run_verb(none, &["particles"], false).await?;
    assert_eq!(printed, "particles none\n");
    Ok(())
}

#[tokio::test]
async fn materials_reads_the_probe_and_prints_a_face_a_line() -> Result<(), TestError> {
    use sl_automation_proto::{
        DrawnMaterial, MaterialFaceReadout, MaterialLoad, MaterialsReadout, PbrFactors,
    };
    let object = serde_json::from_value(json!("00000000-0000-0000-0000-00000000009a"))?;
    let material = serde_json::from_value(json!("00000000-0000-0000-0000-00000000003a"))?;
    let factors = PbrFactors {
        base_color: [1.0; 4],
        metallic: 1.0,
        roughness: 0.25,
    };
    let script: Arc<Script> = Arc::new(move |_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::Materials(MaterialsReadout {
                faces: vec![
                    MaterialFaceReadout {
                        full_id: object,
                        face: 0,
                        material,
                        load: MaterialLoad::Loaded,
                        overridden: true,
                        hidden: false,
                        decoded: Some(factors),
                        drawn: Some(DrawnMaterial { pbr: true, factors }),
                    },
                    MaterialFaceReadout {
                        full_id: object,
                        face: 1,
                        material,
                        load: MaterialLoad::Loading,
                        overridden: false,
                        hidden: true,
                        decoded: None,
                        drawn: None,
                    },
                ],
            }),
        })
    });
    let (printed, asked) = run_verb(Arc::clone(&script), &["materials"], false).await?;
    assert_eq!(
        printed,
        "object   00000000-0000-0000-0000-00000000009a face 0: material \
         00000000-0000-0000-0000-00000000003a loaded, overridden, draws pbr metallic 1 \
         roughness 0.25\n\
         object   00000000-0000-0000-0000-00000000009a face 1: material \
         00000000-0000-0000-0000-00000000003a loading, hidden, draws nothing\n"
    );
    match asked.as_slice() {
        [
            RequestBody::Read {
                probe: Probe::Materials,
            },
        ] => {}
        other => return Err(format!("asked {other:?}").into()),
    }
    let (json, _asked) = run_verb(script, &["--json", "materials"], true).await?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(
        parsed.pointer("/faces/0/drawn/factors/roughness"),
        Some(&json!(0.25)),
        "{json}"
    );

    let none: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::Materials(MaterialsReadout::default()),
        })
    });
    let (printed, _asked) = run_verb(none, &["materials"], false).await?;
    assert_eq!(printed, "materials none\n");
    Ok(())
}

#[tokio::test]
async fn wind_reads_the_probe_and_prints_what_the_noise_is_made_of() -> Result<(), TestError> {
    use sl_automation_proto::WindReadout;
    let script: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::Wind(WindReadout {
                heard: true,
                fade: 1.0,
                region_wind: Some([2.0, -1.5]),
                apparent: [-12.0, 0.5, 0.0],
                gain: 0.375,
                frequency: 160.5,
                pan_right: 0.5,
                playing: false,
            }),
        })
    });
    let (printed, asked) = run_verb(Arc::clone(&script), &["wind"], false).await?;
    assert_eq!(
        printed,
        "wind     heard, faded in 1.00, no device\n\
         region   east 2.00 north -1.50 m/s\n\
         apparent forward -12.00 left 0.50 up 0.00 m/s\n\
         noise    gain 0.375 frequency 160.5 Hz right 0.50\n"
    );
    match asked.as_slice() {
        [RequestBody::Read { probe: Probe::Wind }] => {}
        other => return Err(format!("asked {other:?}").into()),
    }
    let (json, _asked) = run_verb(script, &["--json", "wind"], true).await?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(parsed.pointer("/gain"), Some(&json!(0.375)), "{json}");

    let still: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::Wind(WindReadout::default()),
        })
    });
    let (printed, _asked) = run_verb(still, &["wind"], false).await?;
    assert_eq!(
        printed,
        "wind     not heard, faded in 0.00, no device\n\
         region   no wind field\n\
         apparent forward 0.00 left 0.00 up 0.00 m/s\n\
         noise    gain 0.000 frequency 0.0 Hz right 0.00\n"
    );
    Ok(())
}

#[tokio::test]
async fn animations_reads_the_probe_and_prints_each_animation_under_its_player()
-> Result<(), TestError> {
    use sl_automation_proto::{AnimatedReadout, AnimationsReadout, PlayingAnimationReadout};
    use uuid::Uuid;
    let script: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::Animations(AnimationsReadout {
                avatars: vec![AnimatedReadout {
                    id: Uuid::from_u128(0xA1),
                    animations: vec![
                        PlayingAnimationReadout {
                            id: Uuid::from_u128(0xDA),
                            sequence: 3,
                            time: 1.5,
                            duration: Some(4.0),
                            looping: Some(true),
                            stopping: false,
                        },
                        PlayingAnimationReadout {
                            id: Uuid::from_u128(0xF0),
                            sequence: 4,
                            time: 0.25,
                            duration: None,
                            looping: None,
                            stopping: true,
                        },
                    ],
                }],
                animesh: vec![AnimatedReadout {
                    id: Uuid::from_u128(0x0B),
                    animations: vec![PlayingAnimationReadout {
                        id: Uuid::from_u128(0xDA),
                        sequence: 1,
                        time: 2.0,
                        duration: Some(1.0),
                        looping: Some(false),
                        stopping: false,
                    }],
                }],
            }),
        })
    });
    let (printed, asked) = run_verb(Arc::clone(&script), &["animations"], false).await?;
    assert_eq!(
        printed,
        "avatar   00000000-0000-0000-0000-0000000000a1\n  \
         00000000-0000-0000-0000-0000000000da #3 at 1.50 s of 4.00 s, looping\n  \
         00000000-0000-0000-0000-0000000000f0 #4 at 0.25 s, easing out\n\
         animesh  00000000-0000-0000-0000-00000000000b\n  \
         00000000-0000-0000-0000-0000000000da #1 at 2.00 s of 1.00 s\n"
    );
    match asked.as_slice() {
        [
            RequestBody::Read {
                probe: Probe::Animations,
            },
        ] => {}
        other => return Err(format!("asked {other:?}").into()),
    }
    let (json, _asked) = run_verb(script, &["--json", "animations"], true).await?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(
        parsed.pointer("/avatars/0/animations/0/time"),
        Some(&json!(1.5)),
        "{json}"
    );

    let still: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::Animations(AnimationsReadout::default()),
        })
    });
    let (printed, _asked) = run_verb(still, &["animations"], false).await?;
    assert_eq!(printed, "nothing in view plays an animation\n");
    Ok(())
}

#[tokio::test]
async fn world_map_reads_the_probe_and_prints_what_the_map_knows() -> Result<(), TestError> {
    let script: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::Readout {
            readout: ProbeReadout::WorldMap(sl_automation_proto::WorldMapReadout {
                regions: vec![sl_automation_proto::MapRegionReadout {
                    name: "Home".to_owned(),
                    grid: [1000, 1000],
                }],
                items: vec![sl_automation_proto::MapItemLayerReadout {
                    grid: [1000, 1000],
                    kind: 6,
                    items: vec![
                        sl_automation_proto::MapItemReadout {
                            at: [128.0, 128.0],
                            extra: 1,
                            extra2: 0,
                            drawn: true,
                        },
                        sl_automation_proto::MapItemReadout {
                            at: [1.0, 1.0],
                            extra: 0,
                            extra2: 0,
                            drawn: false,
                        },
                    ],
                }],
                tile_server: Some("http://127.0.0.1:9000/".to_owned()),
                tiles_ready: 4,
                tiles_pending: 1,
                tiles_absent: 2,
            }),
        })
    });
    let (printed, asked) = run_verb(Arc::clone(&script), &["world-map"], false).await?;
    assert_eq!(
        printed,
        "tiles    4 ready, 1 pending, 2 absent, from http://127.0.0.1:9000/
region   (1000, \
         1000) Home
items    (1000, 1000) type 6: 2 items, 1 drawn
"
    );
    match asked.as_slice() {
        [
            RequestBody::Read {
                probe: Probe::WorldMap,
            },
        ] => {}
        other => return Err(format!("asked {other:?}").into()),
    }
    let (json, _asked) = run_verb(script, &["--json", "world-map"], true).await?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(parsed.pointer("/tiles_ready"), Some(&json!(4)), "{json}");
    Ok(())
}

#[tokio::test]
async fn setting_reads_a_setting_and_writes_one_given_a_value() -> Result<(), TestError> {
    let script: Arc<Script> = Arc::new(|body| match body {
        RequestBody::ReadSetting { key } => Ok(ResponseBody::Setting {
            key: key.clone(),
            value_kind: "f32".to_owned(),
            value: json!(256.0),
        }),
        RequestBody::WriteSetting { key, value } => Ok(ResponseBody::Setting {
            key: key.clone(),
            value_kind: "f32".to_owned(),
            value: value.clone(),
        }),
        other => Err(Box::new(AutomationError::InvalidRequest {
            reason: format!("unexpected {other:?}"),
        })),
    });
    let (text, asked) = run_verb(Arc::clone(&script), &["setting", "RenderFarClip"], false).await?;
    assert_eq!(text, "RenderFarClip = 256.0\n");
    assert!(
        matches!(asked.as_slice(), [RequestBody::ReadSetting { key }] if key == "RenderFarClip"),
        "asked {asked:?}"
    );
    let (text, asked) = run_verb(script, &["setting", "RenderFarClip", "32"], false).await?;
    assert_eq!(text, "RenderFarClip = 32\n");
    assert!(
        matches!(
            asked.as_slice(),
            [RequestBody::WriteSetting { key, value }] if key == "RenderFarClip" && *value == json!(32)
        ),
        "asked {asked:?}"
    );
    Ok(())
}

#[tokio::test]
async fn wait_asks_the_viewer_to_wait_for_the_state() -> Result<(), TestError> {
    let (printed, asked) = run_verb(
        Arc::new(|_body| {
            Ok(ResponseBody::Satisfied {
                nodes: vec![apply_button()],
            })
        }),
        &["wait", APPLY, "--for", "disabled"],
        true,
    )
    .await?;
    let parsed: serde_json::Value = serde_json::from_str(&printed)?;
    assert_eq!(
        parsed.pointer("/0/states"),
        Some(&json!(["disabled"])),
        "{printed}"
    );
    match asked.as_slice() {
        [
            RequestBody::WaitFor {
                locator,
                condition: WaitCondition::Disabled,
                ..
            },
        ] => assert_eq!(*locator, apply_locator()),
        other => return Err(format!("asked {other:?}").into()),
    }
    Ok(())
}

#[tokio::test]
async fn a_failure_names_the_action_in_the_grammar() -> Result<(), TestError> {
    let cli = Cli::try_parse_from(["sl-viewer-ctl", "click", APPLY])?;
    let Command::Verb(verb) = cli.command else {
        return Err("not a verb".into());
    };
    let (viewer, _seen) = scripted(Arc::new(|body| match body {
        RequestBody::Click { locator, .. } => Err(Box::new(AutomationError::NotFound {
            locator: locator.clone(),
        })),
        other => Err(Box::new(AutomationError::InvalidRequest {
            reason: format!("{other:?}"),
        })),
    }))
    .await?;
    let mut printer = Printer::new(Vec::new(), false);
    let error = verbs::run(&viewer, &verb, &mut printer, core::future::pending())
        .await
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(
        error.starts_with(&format!("viewer a: click {APPLY} failed: ")),
        "{error}"
    );
    Ok(())
}

#[tokio::test]
async fn attach_runs_each_line_and_counts_the_failures() -> Result<(), TestError> {
    let (viewer, seen) = scripted(Arc::new(|body| match body {
        RequestBody::Find { .. } => Ok(ResponseBody::Found {
            nodes: vec![apply_button()],
        }),
        RequestBody::Press { .. } => Ok(ResponseBody::Pressed),
        other => Err(Box::new(AutomationError::InvalidRequest {
            reason: format!("{other:?}"),
        })),
    }))
    .await?;
    let script = format!(
        "# a comment, then a blank line\n\nfind '{APPLY}'\nbogus\npress \"Ctrl+A\"\nquit\nfind \
         never\n"
    );
    let mut printer = Printer::new(Vec::new(), false);
    let failures = attach::session(&viewer, script.as_bytes(), &mut printer).await?;
    let printed = String::from_utf8(printer.into_inner())?;
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(failures, 1, "only `bogus` fails: {printed}");
    assert_eq!(
        lines.first().copied(),
        Some("scripted 0.0.0 (pid 7) as Stage a on fake")
    );
    assert_eq!(
        lines.get(1).copied(),
        Some("button \"Apply\" key=build-apply #build.apply at 10,20 60x24 [disabled]")
    );
    assert!(
        lines
            .get(2)
            .is_some_and(|line| line.starts_with("error: error: unrecognized subcommand 'bogus'")),
        "{printed}"
    );
    assert_eq!(lines.last().copied(), Some("pressed Ctrl+A"), "{printed}");
    let asked = seen.lock().map_err(|error| error.to_string())?.len();
    assert_eq!(asked, 3, "hello, find and press — nothing after quit");
    Ok(())
}

#[tokio::test]
async fn file_dialog_answers_with_a_path_or_cancels() -> Result<(), TestError> {
    let script: Arc<Script> = Arc::new(|_body| {
        Ok(ResponseBody::FileDialogAnswered {
            purpose: "bulk-import-skies".to_owned(),
            title: "Import skies".to_owned(),
            folder: true,
        })
    });
    let (printed, asked) = run_verb(
        Arc::clone(&script),
        &["file-dialog", "/presets/skies"],
        false,
    )
    .await?;
    assert_eq!(
        printed,
        "answered bulk-import-skies (\"Import skies\") with /presets/skies\n"
    );
    match asked.as_slice() {
        [
            RequestBody::AnswerFileDialog {
                path: Some(path), ..
            },
        ] if path == "/presets/skies" => {}
        other => return Err(format!("asked {other:?}").into()),
    }
    let (json, asked) = run_verb(script, &["--json", "file-dialog", "--cancel"], true).await?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(parsed.pointer("/done"), Some(&json!("cancelled")), "{json}");
    assert_eq!(parsed.pointer("/folder"), Some(&json!(true)), "{json}");
    match asked.as_slice() {
        [RequestBody::AnswerFileDialog { path: None, .. }] => {}
        other => return Err(format!("asked {other:?}").into()),
    }
    Ok(())
}
