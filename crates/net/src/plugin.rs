use concerto_app::{
    App,
    plugins::Plugin,
    schedule_groups::{First, LateFixedUpdate},
};
use concerto_ecs::{Component, IntoSystemConfig, SystemSet};
use concerto_reflect::Reflect;

use crate::{
    codec::{Codec, prepare_codec},
    receive::{apply, apply_structure, leave, mirror_replicated, receive},
    replicated::Replicated,
    send::{begin_send, collect, finish_send, record_removed, record_unreplicated},
    session::{Session, SessionEnded},
    state::{HostState, Ids, Incoming, JoinerState, Outgoing, clamp_ticks},
    types::Types,
};

/// Where a session's systems run, for other crates to order against.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub enum NetSet {
    /// In `First`: the transport is polled and what arrived is applied to the world.
    Receive,
    /// In `LateFixedUpdate`: what changed this fixed step is gathered and sent. Order it after
    /// the systems whose results a step should carry, such as the physics step.
    Send,
}

/// Adds sessions: the [`Session`] resource, its events, and the systems that replicate
/// [`Replicated`] entities while one runs. Outside a session none of them does anything.
///
/// It needs `TimePlugin`. A session is started by a transport crate, or by handing a
/// [`Transport`](crate::transport::Transport) to [`Session::host`] or [`Session::join`].
pub struct NetPlugin;

impl Plugin for NetPlugin {
    fn build(&self, app: &mut App) {
        Types::ensure(app);
        app.insert_resource(Session::default())
            .insert_resource(HostState::default())
            .insert_resource(JoinerState::default())
            .insert_resource(Ids::default())
            .insert_resource(Incoming::default())
            .insert_resource(Outgoing::default())
            .insert_resource(Codec::default())
            .register_event::<SessionEnded>()
            .register_type::<Replicated>()
            .add_system(First, prepare_codec.in_set(NetSet::Receive))
            .add_system(First, receive.in_set(NetSet::Receive))
            .add_system(
                First,
                apply_structure.in_set(NetSet::Receive).after(receive),
            )
            .add_system(LateFixedUpdate, begin_send.in_set(NetSet::Send))
            .add_system(
                LateFixedUpdate,
                finish_send.in_set(NetSet::Send).after(begin_send),
            )
            .add_listener(leave)
            .add_listener(mirror_replicated)
            .add_listener(record_unreplicated)
            .add_listener(clamp_ticks);
    }
}

impl Types {
    fn ensure(app: &mut App) {
        if app.get_resource::<Types>().is_none() {
            app.insert_resource(Types::default());
        }
    }
}

/// Registers the component types a session carries.
///
/// Every machine of a session must register the same types, laid out the same way: a joiner
/// whose set differs is refused. A type is registered once, by the plugin that defines it, or
/// by the game for a type from a crate that does not know this one.
pub trait ReplicateApp {
    /// Sends `T` from the host to every joiner, for each [`Replicated`] entity that has it.
    fn replicate<T: Component + Reflect + Default>(&mut self) -> &mut Self;

    /// Like [`replicate`](Self::replicate), but on an entity with an
    /// [`Owner`](crate::replicated::Owner) the value is written by that joiner: the host takes
    /// it from the owner, and sends it to everyone else.
    fn replicate_from_owner<T: Component + Reflect + Default>(&mut self) -> &mut Self;
}

impl ReplicateApp for App {
    fn replicate<T: Component + Reflect + Default>(&mut self) -> &mut Self {
        register::<T>(self, false)
    }

    fn replicate_from_owner<T: Component + Reflect + Default>(&mut self) -> &mut Self {
        register::<T>(self, true)
    }
}

fn register<T: Component + Reflect + Default>(app: &mut App, owner_written: bool) -> &mut App {
    Types::ensure(app);
    let added = app
        .get_resource_mut::<Types>()
        .is_some_and(|types| types.add::<T>(owner_written));
    if added {
        app.add_system(
            First,
            apply::<T>
                .in_set(NetSet::Receive)
                .after(apply_structure)
                .after(prepare_codec),
        )
        .add_system(
            LateFixedUpdate,
            collect::<T>
                .in_set(NetSet::Send)
                .after(begin_send)
                .before(finish_send),
        )
        .add_listener(record_removed::<T>);
    }
    app
}
