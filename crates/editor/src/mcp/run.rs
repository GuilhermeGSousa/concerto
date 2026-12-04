use std::time::{Duration, Instant};

use concerto_app::{App, schedule_groups::LateUpdate};
use concerto_ecs::{
    Component, Entity, IntoSystemConfig, Query, Res, Resource, With, command::CommandQueue,
    events::event_reader::EventReader,
};
use concerto_foundation::{assets::asset_server::AssetServer, time::Time};
use concerto_mcp::{AppMcpExt, McpTool, Needs, PendingCall, ToolCalls, ToolError};
use concerto_scene::link::{SceneLink, SceneLinkState};
use schemars::JsonSchema;
use serde::Deserialize;

use super::act::{describe_document, unknown_document};
use crate::{
    asset_editor::{ActiveEditor, EditorDocument, SaveRequested, Unsaved},
    hosted::{
        EditTarget, EditWorld, PausePlay, PausedPlay, PlayFailed, PlayStarted, PlayState,
        PlayStopped, ResumePlay, StepPlay, StopPlay, ViewportTarget, input::InViewport,
    },
    scene::{self, SaveFailed, SceneSaved},
};

/// Saves a document's unsaved changes to its file, and waits until they are written.
#[derive(Deserialize, JsonSchema)]
pub struct Save {
    /// The document's id, such as 3v1, as status lists it; the active document when left out.
    pub document: Option<String>,
}

/// Starts the active scene's game in the viewport, saving the scene's unsaved changes first, and waits until it plays and has loaded.
#[derive(Deserialize, JsonSchema)]
pub struct Play {
    /// True pauses the game once it has loaded, so that step advances it from there; it runs without it.
    pub paused: Option<bool>,
}

/// Pauses the playing game: nothing in it runs until step or resume, while scene_tree, inspect and the other tools still read and edit it.
#[derive(Deserialize, JsonSchema)]
pub struct Pause {}

/// Lets the paused game run on the wall clock again.
#[derive(Deserialize, JsonSchema)]
pub struct Resume {}

/// Advances the playing game by whole frames of one fixed step (33 ms) each, pausing it first if it runs, and answers once the last frame is drawn.
#[derive(Deserialize, JsonSchema)]
pub struct Step {
    /// How many frames to advance, from 1 to 1000; 1 without it.
    pub steps: Option<u32>,
}

const MAX_STEPS: u32 = 1000;
const STEP_PATIENCE: Duration = Duration::from_secs(30);

/// Stops the running game and brings back the scene as it was before play.
#[derive(Deserialize, JsonSchema)]
pub struct Stop {}

#[doc(hidden)]
#[derive(Resource)]
pub struct PlayTimeout(pub Duration);

#[derive(Component)]
struct Saving(Entity);

#[derive(Component)]
struct Starting {
    document: Entity,
    saved: bool,
    paused: bool,
    playing: Option<(Instant, String)>,
}

#[derive(Component)]
struct Stepping {
    document: Entity,
    steps: u32,
    left: u32,
    paused: bool,
}

#[derive(Component)]
struct Stopping(Entity);

pub(super) fn build(app: &mut App) {
    app.add_tool::<Save, _>(McpTool::new("save").needs(Needs::Scene), save)
        .add_tool::<Play, _>(McpTool::new("play").needs(Needs::Scene), play)
        .add_tool::<Stop, _>(McpTool::new("stop").needs(Needs::Playing), stop)
        .add_tool::<Pause, _>(McpTool::new("pause").needs(Needs::Playing), pause)
        .add_tool::<Resume, _>(McpTool::new("resume").needs(Needs::Playing), resume)
        .add_tool::<Step, _>(McpTool::new("step").needs(Needs::Playing), step)
        .add_system(
            LateUpdate,
            (
                answer_saves,
                answer_plays,
                answer_loaded_plays.after(answer_plays),
                answer_stops,
                answer_steps,
            ),
        );
}

fn save(
    mut calls: ToolCalls<Save>,
    active: Res<ActiveEditor>,
    documents: Query<&EditorDocument>,
    unsaved: Query<&Unsaved>,
    states: Query<&PlayState>,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        let document = match &arguments.document {
            Some(id) => {
                match Entity::parse_id(id).filter(|&entity| documents.get_entity(entity).is_some())
                {
                    Some(document) => document,
                    None => {
                        reply.err(unknown_document(id));
                        continue;
                    }
                }
            }
            None => match active.0 {
                Some(document) => document,
                None => continue,
            },
        };
        let Some(open) = documents.get_entity(document) else {
            continue;
        };
        let playing = states
            .get_entity(document)
            .is_some_and(|state| state.is_on());
        if !playing && unsaved.get_entity(document).is_none() {
            reply.ok(format!(
                "Nothing to save in document {}.",
                describe_document(document, &documents)
            ));
            continue;
        }
        if open.pending.is_some() {
            reply.err(ToolError::new(
                "busy",
                "The scene is still loading; call status until it says busy: no, then save.",
            ));
            continue;
        }
        cmd.insert(SaveRequested, document);
        cmd.spawn((
            PendingCall::new(reply, "the document to save"),
            Saving(document),
        ));
    }
}

fn answer_saves(
    mut saved: EventReader<SceneSaved>,
    mut failed: EventReader<SaveFailed>,
    waiting: Query<(Entity, &PendingCall, &Saving)>,
    mut cmd: CommandQueue,
) {
    for event in saved.read() {
        for (entity, pending, saving) in waiting.iter() {
            if saving.0 == event.document {
                let written: Vec<&str> = event
                    .written
                    .iter()
                    .map(|asset| asset.address.as_str())
                    .collect();
                pending.reply.ok(format!("Saved {}.", written.join(", ")));
                cmd.despawn(entity);
            }
        }
    }
    for event in failed.read() {
        for (entity, pending, saving) in waiting.iter() {
            if saving.0 == event.document {
                pending
                    .reply
                    .err(ToolError::new("save_failed", event.message.clone()));
                cmd.despawn(entity);
            }
        }
    }
}

fn play(
    mut calls: ToolCalls<Play>,
    active: Res<ActiveEditor>,
    timeout: Option<Res<PlayTimeout>>,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        let Some(document) = active.0 else {
            continue;
        };
        let pending = PendingCall::new(reply, "the game to start");
        cmd.spawn((
            match &timeout {
                Some(timeout) => pending.timeout(timeout.0),
                None => pending,
            },
            Starting {
                document,
                saved: false,
                paused: arguments.paused == Some(true),
                playing: None,
            },
        ));
        cmd.trigger(scene::Play(document));
    }
}

fn answer_plays(
    mut saved: EventReader<SceneSaved>,
    mut started: EventReader<PlayStarted>,
    mut failed: EventReader<PlayFailed>,
    documents: Query<&EditorDocument>,
    mut waiting: Query<(Entity, &mut PendingCall, &mut Starting)>,
    mut cmd: CommandQueue,
) {
    for event in saved.read() {
        for (_, _, mut starting) in waiting.iter_mut() {
            if starting.document == event.document {
                starting.saved = true;
            }
        }
    }
    for event in started.read() {
        for (_, mut pending, mut starting) in waiting.iter_mut() {
            if starting.document != event.document {
                continue;
            }
            let shown = documents
                .get_entity(event.document)
                .and_then(|document| document.current.as_ref())
                .map_or("the game", |asset| asset.address.as_str());
            let saved = if starting.saved {
                "; its unsaved changes were saved first"
            } else {
                ""
            };
            let playing = format!(
                "Playing {shown} in document {}{saved}",
                event.document.to_id_string()
            );
            pending.at_deadline = Some(if starting.paused {
                format!(
                    "{playing}; it is still loading, so it was not paused, and scene_tree and screenshot show it as it arrives. Call pause once status says busy: no."
                )
            } else {
                format!(
                    "{playing}; it is still loading, so scene_tree and screenshot show it as it arrives."
                )
            });
            starting.playing = Some((Instant::now(), playing));
        }
    }
    for event in failed.read() {
        for (entity, pending, starting) in waiting.iter_mut() {
            if starting.document == event.document {
                pending
                    .reply
                    .err(ToolError::new("play_failed", event.message.clone()));
                cmd.despawn(entity);
            }
        }
    }
}

fn answer_loaded_plays(
    assets: EditWorld<Option<Res<AssetServer>>>,
    links: EditWorld<Query<(&SceneLink, &SceneLinkState)>>,
    targets: Query<Entity, With<EditTarget>>,
    waiting: Query<(Entity, &PendingCall, &Starting)>,
    mut cmd: CommandQueue,
) {
    let spawning = assets.as_deref().is_some_and(|server| {
        links.iter().any(|(link, state)| {
            *state == SceneLinkState::Waiting && server.is_loading_or_loaded(link.scene().id())
        })
    });
    if spawning || assets.as_deref().is_some_and(AssetServer::is_loading) {
        return;
    }
    for (entity, pending, starting) in waiting.iter() {
        let Some((started, playing)) = &starting.playing else {
            continue;
        };
        if targets.get_entity(starting.document).is_none() {
            continue;
        }
        let loaded = started.elapsed().as_secs_f64();
        if starting.paused {
            cmd.trigger(PausePlay(starting.document));
            pending.reply.ok(format!(
                "{playing}; it loaded in {loaded:.2} s and is paused. Call step to advance it."
            ));
        } else {
            pending
                .reply
                .ok(format!("{playing}; it loaded in {loaded:.2} s."));
        }
        cmd.despawn(entity);
    }
}

fn stop(
    mut calls: ToolCalls<Stop>,
    active: Res<ActiveEditor>,
    states: Query<(Entity, &PlayState)>,
    mut cmd: CommandQueue,
) {
    let playing: Vec<Entity> = states
        .iter()
        .filter(|(_, state)| state.is_on())
        .map(|(document, _)| document)
        .collect();
    let document = playing
        .iter()
        .copied()
        .find(|&document| active.0 == Some(document))
        .or(playing.first().copied());
    for (_, reply) in calls.read() {
        let Some(document) = document else {
            continue;
        };
        cmd.spawn((
            PendingCall::new(reply, "the game to stop"),
            Stopping(document),
        ));
        cmd.trigger(StopPlay(document));
    }
}

fn answer_stops(
    mut stopped: EventReader<PlayStopped>,
    waiting: Query<(Entity, &PendingCall, &Stopping)>,
    mut cmd: CommandQueue,
) {
    for event in stopped.read() {
        for (entity, pending, stopping) in waiting.iter() {
            if stopping.0 == event.document {
                pending.reply.ok(format!(
                    "Stopped the game in document {}; the scene is back as it was before play.",
                    event.document.to_id_string()
                ));
                cmd.despawn(entity);
            }
        }
    }
}

fn game_document(active: &ActiveEditor, states: &Query<(Entity, &PlayState)>) -> Option<Entity> {
    let on = |document: &Entity| {
        states
            .get_entity(*document)
            .is_some_and(|(_, state)| state.is_on())
    };
    active.0.filter(on).or_else(|| {
        states
            .iter()
            .find(|(_, state)| state.is_on())
            .map(|(document, _)| document)
    })
}

fn still_starting(document: Entity) -> ToolError {
    ToolError::new(
        "refused",
        format!(
            "The game in document {} is still starting; call status until the document shows playing, then call again.",
            document.to_id_string()
        ),
    )
}

fn is_starting(states: &Query<(Entity, &PlayState)>, document: Entity) -> bool {
    states
        .get_entity(document)
        .is_some_and(|(_, state)| *state == PlayState::Starting)
}

fn pause(
    mut calls: ToolCalls<Pause>,
    active: Res<ActiveEditor>,
    states: Query<(Entity, &PlayState)>,
    paused: Query<&PausedPlay>,
    mut cmd: CommandQueue,
) {
    for (_, reply) in calls.read() {
        let Some(document) = game_document(&active, &states) else {
            continue;
        };
        if is_starting(&states, document) {
            reply.err(still_starting(document));
            continue;
        }
        let id = document.to_id_string();
        if paused.get_entity(document).is_some() {
            reply.ok(format!(
                "The game in document {id} is already paused. Call step to advance it, resume to let it run."
            ));
            continue;
        }
        cmd.trigger(PausePlay(document));
        reply.ok(format!(
            "Paused the game in document {id}. Call step to advance it, resume to let it run."
        ));
    }
}

fn resume(
    mut calls: ToolCalls<Resume>,
    active: Res<ActiveEditor>,
    states: Query<(Entity, &PlayState)>,
    paused: Query<&PausedPlay>,
    mut cmd: CommandQueue,
) {
    for (_, reply) in calls.read() {
        let Some(document) = game_document(&active, &states) else {
            continue;
        };
        if is_starting(&states, document) {
            reply.err(still_starting(document));
            continue;
        }
        let id = document.to_id_string();
        if paused.get_entity(document).is_none() {
            reply.ok(format!("The game in document {id} is not paused."));
            continue;
        }
        cmd.trigger(ResumePlay(document));
        reply.ok(format!("The game in document {id} runs again."));
    }
}

fn advanced(steps: u32) -> String {
    format!(
        "Advanced {steps} {}, {:.3} s of game time at time scale 1",
        if steps == 1 { "step" } else { "steps" },
        Time::fixed_delta_time().as_secs_f64() * f64::from(steps)
    )
}

fn stalled(ran: u32, steps: u32) -> String {
    format!(
        "{} of the {steps} asked; the game ran no step for {} s. Bring its document to the front, then call step for the rest.",
        advanced(ran),
        STEP_PATIENCE.as_secs()
    )
}

fn step(
    mut calls: ToolCalls<Step>,
    active: Res<ActiveEditor>,
    states: Query<(Entity, &PlayState)>,
    shown: Query<(), (With<ViewportTarget>, With<InViewport>)>,
    mut cmd: CommandQueue,
) {
    for (arguments, reply) in calls.read() {
        let Some(document) = game_document(&active, &states) else {
            continue;
        };
        if is_starting(&states, document) {
            reply.err(still_starting(document));
            continue;
        }
        let steps = arguments.steps.unwrap_or(1);
        if !(1..=MAX_STEPS).contains(&steps) {
            reply.err(ToolError::new(
                "invalid_arguments",
                format!("steps is {steps}; give 1 to {MAX_STEPS}, and call step again for more."),
            ));
            continue;
        }
        if shown.get_entity(document).is_none() {
            reply.err(ToolError::new(
                "refused",
                format!(
                    "The viewport does not show the game in document {}, and only the game it shows is advanced; bring that document to the front, then call step.",
                    document.to_id_string()
                ),
            ));
            continue;
        }
        let mut pending = PendingCall::new(reply, "the game to step").timeout(STEP_PATIENCE);
        pending.at_deadline = Some(stalled(0, steps));
        cmd.spawn((
            pending,
            Stepping {
                document,
                steps,
                left: steps,
                paused: false,
            },
        ));
        cmd.trigger(StepPlay { document, steps });
    }
}

fn answer_steps(
    mut waiting: Query<(Entity, &mut PendingCall, &mut Stepping)>,
    paused: Query<&PausedPlay>,
    mut cmd: CommandQueue,
) {
    for (entity, mut pending, mut stepping) in waiting.iter_mut() {
        let Some(left) = paused
            .get_entity(stepping.document)
            .map(PausedPlay::steps_left)
        else {
            if stepping.paused {
                pending.reply.ok(format!(
                    "{} of the {} asked; the game is no longer paused, so the rest did not run.",
                    advanced(stepping.steps - stepping.left),
                    stepping.steps
                ));
                cmd.despawn(entity);
            }
            continue;
        };
        stepping.paused = true;
        if left == 0 {
            pending
                .reply
                .ok(format!("{}; the game is paused.", advanced(stepping.steps)));
            cmd.despawn(entity);
        } else if left < stepping.left {
            stepping.left = left;
            pending.deadline = Instant::now() + STEP_PATIENCE;
            pending.at_deadline = Some(stalled(stepping.steps - left, stepping.steps));
        }
    }
}
