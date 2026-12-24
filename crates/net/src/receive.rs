use std::collections::{HashMap, HashSet};

use concerto_ecs::{
    CommandQueue, Component, Entity, Query, Res, ResMut, With,
    component::Tick,
    entity::hierarchy::ChildOf,
    events::event_writer::EventWriter,
    signal::{On, lifecycle::Add},
};
use concerto_foundation::{
    assets::{asset_server::AssetServer, registry::AssetRegistry},
    mirror::Mirror,
    time::Time,
};
use concerto_reflect::{Reflect, compact};
use concerto_scene::{
    link::{LinkedNode, OwnedPath, SceneLink, SceneLinkState},
    link_path::LinkPath,
    node_id::NodeId,
    scene::Scene,
};
use log::warn;

use crate::{
    codec::{Codec, Decoding},
    replicated::{HostId, Owned, Peer, Replicated},
    session::{LeaveSession, Role, Session, SessionEnd, SessionEnded, SessionState},
    state::{HostState, Ids, Incoming, JoinerState, Link, Op, PendingBind, Waiting},
    transport::{Channel, PeerId, Transport, TransportEvent},
    types::{Fingerprint, Types},
    wire::{Message, Update, WireValue},
};

const HELD_UPDATES: usize = 256;

pub(crate) struct Net<'a> {
    pub(crate) session: &'a mut Session,
    pub(crate) host: &'a mut HostState,
    pub(crate) joiner: &'a mut JoinerState,
    pub(crate) ids: &'a mut Ids,
    pub(crate) incoming: &'a mut Incoming,
}

impl Net<'_> {
    pub(crate) fn end(
        &mut self,
        reason: SessionEnd,
        ended: &mut EventWriter<SessionEnded>,
        cmd: &mut CommandQueue,
    ) {
        if self.session.state() == SessionState::Offline {
            return;
        }
        let peers = self.host.peers.values().chain(self.joiner.host.iter());
        let mirrors = self.ids.by_id.values().filter(|_| self.session.is_joiner());
        for entity in peers.chain(mirrors) {
            cmd.despawn(*entity);
        }
        *self.host = HostState::default();
        *self.joiner = JoinerState::default();
        self.ids.by_id.clear();
        self.incoming.clear();
        self.session.stop();
        ended.write(SessionEnded { reason });
    }

    fn host_event(
        &mut self,
        event: TransportEvent,
        transport: &mut dyn Transport,
        fingerprint: &Fingerprint,
        types: &Types,
        cmd: &mut CommandQueue,
    ) {
        match event {
            TransportEvent::Connected(_) => {}
            TransportEvent::Disconnected { peer, .. } => {
                self.host.links.remove(&peer);
                if let Some(entity) = self.host.peers.remove(&peer) {
                    cmd.despawn(entity);
                }
            }
            TransportEvent::Received {
                peer,
                channel: Channel::Reliable,
                bytes,
            } => {
                if let Some(Message::Join(theirs)) = Message::decode(&bytes) {
                    self.answer_join(peer, &theirs, transport, fingerprint, cmd);
                }
            }
            TransportEvent::Received {
                peer,
                channel: Channel::Unreliable,
                bytes,
            } => {
                if let Some(update) = Update::decode(&bytes) {
                    self.host_update(peer, update, types);
                }
            }
        }
    }

    fn answer_join(
        &mut self,
        peer: PeerId,
        theirs: &Fingerprint,
        transport: &mut dyn Transport,
        fingerprint: &Fingerprint,
        cmd: &mut CommandQueue,
    ) {
        if self.host.links.contains_key(&peer) {
            return;
        }
        let full = self.host.links.len() >= self.session.max_joiners;
        let refusal = fingerprint
            .refusal(theirs)
            .or(full.then_some(crate::session::Refusal::Full));
        match refusal {
            Some(refusal) => {
                transport.send(peer, Channel::Reliable, Message::Refused(refusal).encode());
                transport.disconnect(peer, &refusal.to_string());
            }
            None => {
                transport.send(peer, Channel::Reliable, Message::Welcome.encode());
                let entity = cmd.spawn(Peer::new(peer)).entity();
                self.host.peers.insert(peer, entity);
                self.host.links.insert(peer, Link::default());
            }
        }
    }

    fn host_update(&mut self, peer: PeerId, update: Update, types: &Types) {
        let (Some(link), Some(owner)) = (
            self.host.links.get_mut(&peer),
            self.host.peers.get(&peer).copied(),
        ) else {
            return;
        };
        if let Some(ack) = update.ack {
            link.acked = Some(Tick::new(ack));
        }
        if !link.heard.accept(&update) {
            return;
        }
        for value in update.values {
            let Some(&entity) = self.ids.by_id.get(&value.id) else {
                continue;
            };
            if types.is_owner_written(value.kind) && self.host.owners.get(&entity) == Some(&owner) {
                self.incoming.push(
                    value.kind,
                    entity,
                    Op::Set {
                        bytes: value.bytes,
                        step: None,
                    },
                );
            }
        }
    }

    fn joiner_event(
        &mut self,
        event: TransportEvent,
        transport: &mut dyn Transport,
        fingerprint: &Fingerprint,
        ended: &mut EventWriter<SessionEnded>,
        cmd: &mut CommandQueue,
    ) {
        match event {
            TransportEvent::Connected(_) => {
                transport.send(
                    PeerId::HOST,
                    Channel::Reliable,
                    Message::Join(*fingerprint).encode(),
                );
            }
            TransportEvent::Disconnected { reason, .. } => {
                self.end(SessionEnd::Lost(reason), ended, cmd);
            }
            TransportEvent::Received {
                channel: Channel::Reliable,
                bytes,
                ..
            } => {
                if let Some(message) = Message::decode(&bytes) {
                    self.joiner_message(message, ended, cmd);
                }
            }
            TransportEvent::Received {
                channel: Channel::Unreliable,
                bytes,
                ..
            } => {
                if let Some(update) = Update::decode(&bytes) {
                    if self.joiner.held.len() == HELD_UPDATES {
                        self.joiner.held.remove(0);
                    }
                    self.joiner.held.push(update);
                }
            }
        }
    }

    fn joiner_message(
        &mut self,
        message: Message,
        ended: &mut EventWriter<SessionEnded>,
        cmd: &mut CommandQueue,
    ) {
        match message {
            Message::Join(_) => {}
            Message::Welcome => {
                self.session.set_state(SessionState::Syncing);
                self.joiner.host = Some(cmd.spawn(Peer::new(PeerId::HOST)).entity());
            }
            Message::Refused(refusal) => self.end(SessionEnd::Refused(refusal), ended, cmd),
            message => self.joiner.inbox.push(message),
        }
    }

    fn joiner_op(&mut self, id: u64, kind: u16, op: Op) {
        if let Some(entity) = self.ids.by_id.get(&id) {
            self.incoming.push(kind, *entity, op);
        }
    }

    fn joiner_value(&mut self, value: WireValue, step: Option<u32>) {
        match self.joiner.waiting.get_mut(&value.id) {
            Some(waiting) => {
                waiting.values.retain(|held| held.kind != value.kind);
                waiting.values.push(value);
            }
            None => self.joiner_op(
                value.id,
                value.kind,
                Op::Set {
                    bytes: value.bytes,
                    step,
                },
            ),
        }
    }

    fn joiner_updates(&mut self) {
        let mut held = std::mem::take(&mut self.joiner.held);
        held.sort_by_key(|update| update.step);
        for update in held {
            if update.after > self.joiner.applied_reliable {
                self.joiner.held.push(update);
                continue;
            }
            if update.step < self.joiner.floor || !self.joiner.link.heard.accept(&update) {
                continue;
            }
            if let Some(ack) = update.ack {
                self.joiner.link.acked = Some(Tick::new(ack));
            }
            for value in update.values {
                self.joiner_value(value, Some(update.step));
            }
        }
    }

    fn joiner_structure(&mut self, message: Message, scenes: &Scenes, cmd: &mut CommandQueue) {
        if let Some(waiting) = message
            .target()
            .and_then(|id| self.joiner.waiting.get_mut(&id))
        {
            waiting.messages.push(message);
            return;
        }
        match message {
            Message::Step(step) => self.joiner.floor = self.joiner.floor.max(step),
            Message::Spawn { id, parent, link } => {
                let entity = cmd.spawn((Replicated, Mirror, HostId(id))).entity();
                if let Some(parent) = parent.and_then(|parent| self.ids.by_id.get(&parent)) {
                    cmd.insert(ChildOf::new(*parent), entity);
                }
                if let Some(scene) = link {
                    self.joiner.links.push(id);
                    match scenes.server {
                        Some(server) => {
                            cmd.insert(SceneLink::new(server.load::<Scene>(scene)), entity);
                        }
                        None => warn!("A shared scene needs the asset server to load it"),
                    }
                }
                self.ids.by_id.insert(id, entity);
            }
            Message::Bind { id, link, path } => {
                self.joiner.waiting.insert(id, Waiting::default());
                self.joiner.binds.push(PendingBind { id, link, path });
            }
            Message::LinkBound { link } => {
                self.joiner.bound_links.insert(link);
            }
            Message::Despawn { id } => {
                self.joiner.links.retain(|link| *link != id);
                if let Some(entity) = self.ids.by_id.remove(&id) {
                    cmd.despawn(entity);
                }
            }
            Message::Insert { id, kind, value } => self.joiner_op(
                id,
                kind,
                Op::Set {
                    bytes: value,
                    step: None,
                },
            ),
            Message::Remove { id, kind } => self.joiner_op(id, kind, Op::Remove),
            Message::Own { id } => {
                if let Some(entity) = self.ids.by_id.get(&id) {
                    cmd.insert(Owned, *entity);
                }
            }
            Message::Disown { id } => {
                if let Some(entity) = self.ids.by_id.get(&id) {
                    cmd.remove::<Owned>(*entity);
                }
            }
            Message::Synced => self.joiner.link.synced = true,
            Message::Join(_) | Message::Welcome | Message::Refused(_) => {}
        }
    }

    fn resolve_binds(&mut self, scenes: &Scenes, cmd: &mut CommandQueue) {
        for bind in std::mem::take(&mut self.joiner.binds) {
            match scenes.find(&bind, &self.ids.by_id) {
                Found::NotYet => self.joiner.binds.push(bind),
                Found::Nothing => {
                    warn!(
                        "The host shares a scene node this game's copy of the scene does not have: it is skipped"
                    );
                    self.joiner.waiting.remove(&bind.id);
                }
                Found::Node(entity) => {
                    self.ids.by_id.insert(bind.id, entity);
                    cmd.insert(HostId(bind.id), entity);
                    let waiting = self.joiner.waiting.remove(&bind.id).unwrap_or_default();
                    for message in waiting.messages {
                        self.joiner_structure(message, scenes, cmd);
                    }
                    for value in waiting.values {
                        self.joiner_value(value, None);
                    }
                }
            }
        }
    }

    fn prune_links(&mut self, scenes: &Scenes, cmd: &mut CommandQueue) -> Result<(), String> {
        let bound: HashSet<Entity> = self.ids.by_id.values().copied().collect();
        for id in self.joiner.links.clone() {
            let Some(&link) = self.ids.by_id.get(&id) else {
                continue;
            };
            if let Some(reason) = scenes.refused(link) {
                return Err(reason);
            }
            let ready = self.joiner.bound_links.contains(&id)
                && !self.joiner.pruned.contains(&id)
                && !self.joiner.binds.iter().any(|bind| bind.link == id)
                && scenes.settled(link);
            if ready {
                for stray in scenes.nodes_under(link) {
                    if !bound.contains(&stray) {
                        cmd.despawn(stray);
                    }
                }
                self.joiner.pruned.insert(id);
            }
        }
        Ok(())
    }

    fn all_pruned(&self) -> bool {
        self.joiner
            .links
            .iter()
            .all(|link| self.joiner.pruned.contains(link))
    }
}

enum Found {
    NotYet,
    Nothing,
    Node(Entity),
}

pub(crate) struct Scenes<'a, 'w, 's> {
    server: Option<&'a AssetServer>,
    links: &'a Query<'w, 's, (&'static SceneLink, &'static SceneLinkState)>,
    nodes: &'a Query<'w, 's, (Entity, &'static LinkedNode, Option<&'static Replicated>)>,
}

impl Scenes<'_, '_, '_> {
    fn spawned(&self, link: Entity) -> Option<bool> {
        self.links
            .get_entity(link)
            .map(|found| matches!(found.1, SceneLinkState::Spawned))
    }

    fn refused(&self, link: Entity) -> Option<String> {
        match self.links.get_entity(link)?.1 {
            SceneLinkState::Refused(reason) => Some(reason.clone()),
            _ => None,
        }
    }

    fn find(&self, bind: &PendingBind, ids: &HashMap<u64, Entity>) -> Found {
        let Some(&link) = ids.get(&bind.link) else {
            return Found::Nothing;
        };
        let mut entity = link;
        for node in &bind.path {
            let step = LinkPath::node(NodeId(*node)).find_linked_by(entity, |link| {
                self.links.get_entity(link).map(|found| found.0)
            });
            match (step, self.spawned(entity)) {
                (Some(next), _) => entity = next,
                (None, Some(true)) => return Found::Nothing,
                (None, _) => return Found::NotYet,
            }
        }
        Found::Node(entity)
    }

    fn outermost(&self, entity: Entity) -> Option<Entity> {
        OwnedPath::of_by(entity, |entity| {
            self.nodes.get_entity(entity).map(|found| found.1)
        })
        .map(|path| path.link)
    }

    fn settled(&self, link: Entity) -> bool {
        self.spawned(link) == Some(true)
            && self
                .nodes
                .iter()
                .filter(|found| self.links.contains_entity(found.0))
                .filter(|found| self.outermost(found.0) == Some(link))
                .all(|found| self.spawned(found.0) != Some(false))
    }

    fn nodes_under(&self, link: Entity) -> Vec<Entity> {
        self.nodes
            .iter()
            .filter(|found| found.2.is_some() && self.outermost(found.0) == Some(link))
            .map(|found| found.0)
            .collect()
    }
}

pub(crate) fn receive(
    mut session: ResMut<Session>,
    mut host: ResMut<HostState>,
    mut joiner: ResMut<JoinerState>,
    mut ids: ResMut<Ids>,
    mut incoming: ResMut<Incoming>,
    types: Res<Types>,
    registry: Option<Res<AssetRegistry>>,
    time: Res<Time>,
    mut ended: EventWriter<SessionEnded>,
    mut cmd: CommandQueue,
) {
    let Some(role) = session.role() else {
        return;
    };
    let Some(mut transport) = session.transport.take() else {
        return;
    };
    let fingerprint = Fingerprint::new(&types, registry.as_deref());
    let mut net = Net {
        session: &mut session,
        host: &mut host,
        joiner: &mut joiner,
        ids: &mut ids,
        incoming: &mut incoming,
    };
    for event in transport.poll(time.real_delta()) {
        match role {
            Role::Host => {
                net.host_event(event, transport.as_mut(), &fingerprint, &types, &mut cmd);
            }
            Role::Joiner => {
                net.joiner_event(
                    event,
                    transport.as_mut(),
                    &fingerprint,
                    &mut ended,
                    &mut cmd,
                );
            }
        }
    }
    if net.session.state() == SessionState::Offline {
        transport.close();
        return;
    }
    transport.flush();
    net.session.transport = Some(transport);
}

pub(crate) fn apply_structure(
    mut session: ResMut<Session>,
    mut host: ResMut<HostState>,
    mut joiner: ResMut<JoinerState>,
    mut ids: ResMut<Ids>,
    mut incoming: ResMut<Incoming>,
    server: Option<Res<AssetServer>>,
    links: Query<(&'static SceneLink, &'static SceneLinkState)>,
    nodes: Query<(Entity, &'static LinkedNode, Option<&'static Replicated>)>,
    replicated: Query<(Entity, Option<&Mirror>), With<Replicated>>,
    mut ended: EventWriter<SessionEnded>,
    mut cmd: CommandQueue,
) {
    if !session.is_joiner() {
        return;
    }
    let was_live = session.state() == SessionState::Live;
    let scenes = Scenes {
        server: server.as_deref(),
        links: &links,
        nodes: &nodes,
    };
    let mut net = Net {
        session: &mut session,
        host: &mut host,
        joiner: &mut joiner,
        ids: &mut ids,
        incoming: &mut incoming,
    };
    for message in std::mem::take(&mut net.joiner.inbox) {
        net.joiner.applied_reliable += 1;
        net.joiner_structure(message, &scenes, &mut cmd);
    }
    net.resolve_binds(&scenes, &mut cmd);
    net.joiner_updates();
    if let Err(reason) = net.prune_links(&scenes, &mut cmd) {
        net.end(SessionEnd::Content(reason), &mut ended, &mut cmd);
        return;
    }
    for (entity, mirror) in replicated.iter() {
        if mirror.is_none() {
            cmd.insert(Mirror, entity);
        }
    }
    if net.joiner.link.synced && !was_live && net.all_pruned() {
        net.session.set_state(SessionState::Live);
        let known: HashSet<Entity> = net.ids.by_id.values().copied().collect();
        for (entity, _) in replicated.iter() {
            let shared = scenes
                .outermost(entity)
                .is_some_and(|link| known.contains(&link));
            if !known.contains(&entity) && !shared {
                cmd.despawn(entity);
            }
        }
    }
}

pub(crate) fn leave(
    _on: On<LeaveSession>,
    mut session: ResMut<Session>,
    mut host: ResMut<HostState>,
    mut joiner: ResMut<JoinerState>,
    mut ids: ResMut<Ids>,
    mut incoming: ResMut<Incoming>,
    mut ended: EventWriter<SessionEnded>,
    mut cmd: CommandQueue,
) {
    Net {
        session: &mut session,
        host: &mut host,
        joiner: &mut joiner,
        ids: &mut ids,
        incoming: &mut incoming,
    }
    .end(SessionEnd::Left, &mut ended, &mut cmd);
}

pub(crate) fn mirror_replicated(
    on: On<Add<Replicated>>,
    session: Res<Session>,
    mut cmd: CommandQueue,
) {
    if session.is_joiner() {
        cmd.insert(Mirror, on.signal().entity);
    }
}

pub(crate) fn apply<T: Component + Reflect + Default>(
    mut incoming: ResMut<Incoming>,
    types: Res<Types>,
    ids: Res<Ids>,
    mut codec: ResMut<Codec>,
    mut values: Query<&mut T>,
    mut cmd: CommandQueue,
) {
    let Some(kind) = types.id_of::<T>() else {
        return;
    };
    let mut last: HashMap<Entity, Op> = HashMap::new();
    for item in incoming.take(kind) {
        last.insert(item.entity, item.op);
    }
    for (entity, op) in last {
        let Op::Set { bytes, .. } = op else {
            cmd.remove::<T>(entity);
            continue;
        };
        let mut hook = Decoding {
            ids: &ids.by_id,
            live: codec.live.as_mut(),
        };
        let mut rest = bytes.as_slice();
        let decoded = match values.get_entity_mut(entity) {
            Some(mut value) => compact::decode(&mut **value, &mut hook, &mut rest),
            None => {
                let mut value = T::default();
                compact::decode(&mut value, &mut hook, &mut rest)
                    .map(|()| cmd.insert(value, entity))
            }
        };
        if let Err(error) = decoded {
            warn!(
                "A received {} was refused: {error}",
                std::any::type_name::<T>()
            );
        }
    }
}
