use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    thread::JoinHandle,
};

use concerto_app::{App, AppDescription, plugins::PluginsState};
use concerto_ecs::{Component, Entity, Query, Res, command::CommandQueue, system::NonSendMarker};
use concerto_render::draw_target::SharedTexture;

use super::{FinishBuildsOffThread, HostRequest, PICTURE_FORMAT, panic_message};
use crate::asset_editor::BackgroundWork;

type Describing = Result<AppDescription, String>;

enum Step {
    Building(Box<App>),
    Describing(JoinHandle<Describing>),
    Failed(String),
    Done,
}

/// An `App` built from a game's recipe to describe its schedules, waiting for its plugins to be ready.
///
/// [`describe`] makes it. It brings [`BackgroundWork`], so MCP `status` reads busy and frames
/// keep running while it waits; `First` replaces both with [`Described`] or
/// [`DescriptionFailed`].
#[derive(Component)]
#[require(BackgroundWork)]
pub struct PendingDescription {
    step: Step,
}

/// The schedules of both worlds of the `App` a [`PendingDescription`] built.
#[derive(Component, Debug)]
pub struct Described(pub AppDescription);

/// The panic message of the recipe, plugin step, or describing that stopped a [`PendingDescription`].
#[derive(Component, Debug)]
pub struct DescriptionFailed(pub String);

/// Starts building the `App` `request` asks for, from its recipe alone, to describe its schedules.
///
/// The returned component goes on a document. Each `First` polls the `App`'s plugins'
/// `ready`; once all are ready, [`App::describe_schedules`] finishes them and compiles both
/// worlds, on another thread when the editor finishes its builds off its own thread, and the
/// component is replaced with [`Described`] or [`DescriptionFailed`]. The `App` is built as
/// [`begin`](super::begin) builds one, with the request's GPU and window, but without the
/// editor's tools; it is not served the project, never stepped, never made the edit target,
/// and runs no `Startup` system. The editor describes its game with
/// [`HostRole::Edit`](super::HostRole::Edit), so no audio device is opened.
pub fn describe(request: HostRequest<'_>) -> PendingDescription {
    let picture = SharedTexture::new(PICTURE_FORMAT);
    let step = match request.build_app(&picture, |_| {}) {
        Ok(app) => Step::Building(Box::new(app)),
        Err(failure) => Step::Failed(failure),
    };
    PendingDescription { step }
}

impl PendingDescription {
    fn poll(&mut self, off_thread: bool) -> Option<Describing> {
        match std::mem::replace(&mut self.step, Step::Done) {
            Step::Building(mut app) => {
                match catch_unwind(AssertUnwindSafe(|| app.plugin_state())) {
                    Ok(PluginsState::Ready) if off_thread => {
                        self.step = Step::Describing(spawn_describing(*app));
                        None
                    }
                    Ok(PluginsState::Ready) => Some(describe_schedules(*app)),
                    Ok(_) => {
                        self.step = Step::Building(app);
                        None
                    }
                    Err(payload) => Some(Err(panic_message(payload, "a plugin's ready"))),
                }
            }
            Step::Describing(worker) if !worker.is_finished() => {
                self.step = Step::Describing(worker);
                None
            }
            Step::Describing(worker) => {
                Some(worker.join().unwrap_or_else(|payload| {
                    Err(panic_message(payload, "describing the schedules"))
                }))
            }
            Step::Failed(failure) => Some(Err(failure)),
            Step::Done => None,
        }
    }
}

fn describe_schedules(app: App) -> Describing {
    catch_unwind(AssertUnwindSafe(move || app.describe_schedules()))
        .map_err(|payload| panic_message(payload, "describing the schedules"))
}

fn spawn_describing(app: App) -> JoinHandle<Describing> {
    std::thread::Builder::new()
        .name("self-build".into())
        .spawn(move || {
            profiling::register_thread!("self-build");
            describe_schedules(app)
        })
        .expect("the thread that describes a game's schedules could not be started")
}

pub(crate) fn finish_descriptions(
    _: NonSendMarker,
    mut pending: Query<(Entity, &mut PendingDescription)>,
    off_thread: Option<Res<FinishBuildsOffThread>>,
    mut cmd: CommandQueue,
) {
    for (document, mut pending) in pending.iter_mut() {
        let Some(described) = pending.poll(off_thread.is_some()) else {
            continue;
        };
        cmd.remove::<PendingDescription>(document);
        cmd.remove::<BackgroundWork>(document);
        match described {
            Ok(description) => cmd.insert(Described(description), document),
            Err(failure) => cmd.insert(DescriptionFailed(failure), document),
        };
    }
}
