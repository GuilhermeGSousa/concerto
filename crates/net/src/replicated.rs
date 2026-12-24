use concerto_ecs::{
    Component, Entity,
    reflect::{ReflectComponent, ReflectSceneComponent},
};
use concerto_reflect::{Reflect, ReflectDefault};

use crate::transport::PeerId;

/// Marks an entity the session keeps equal on every machine.
///
/// The host sends the entity and each of its components whose type was registered with
/// [`ReplicateApp`](crate::plugin::ReplicateApp), and every later change to them. On a joiner
/// the entity is a [`Mirror`](concerto_foundation::mirror::Mirror) of the host's.
#[derive(Component, Reflect, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[reflect(Component, Default, SceneComponent)]
pub struct Replicated;

/// On the host, the [`Peer`] that writes this entity's owner-written components.
///
/// The host takes the values of the types registered with
/// [`replicate_from_owner`](crate::plugin::ReplicateApp::replicate_from_owner) from that
/// joiner, and sends them on to the others. An entity without it is the host's own.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner(pub Entity);

/// On a joiner, marks a mirror whose owner-written components this machine writes and sends to
/// the host.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Owned;

/// One connected machine: on the host one entity per joiner, on a joiner one for the host.
///
/// It appears when the connection is welcomed and is despawned when it ends, so a game follows
/// both with `On<Add<Peer>>` and `On<Remove<Peer>>`.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer {
    id: PeerId,
}

impl Peer {
    pub(crate) fn new(id: PeerId) -> Self {
        Self { id }
    }

    /// The transport's name for this connection.
    pub fn id(&self) -> PeerId {
        self.id
    }
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HostId(pub(crate) u64);
