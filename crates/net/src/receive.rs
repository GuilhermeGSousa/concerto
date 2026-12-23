use std::collections::HashMap;

use concerto_ecs::{
    CommandQueue, Component, Entity, Query, Res, ResMut, With, Without,
    component::Tick,
    entity::hierarchy::ChildOf,
    events::event_writer::EventWriter,
    signal::{On, lifecycle::Add},
};
use concerto_foundation::{assets::registry::AssetRegistry, mirror::Mirror, time::Time};
use concerto_reflect::{Reflect, compact};
use log::warn;

use crate::{
    codec::{Codec, Decoding},
    replicated::{HostId, Owned, Peer, Replicated},
    session::{LeaveSession, Role, Session, SessionEnd, SessionEnded, SessionState},
    state::{HostState, Ids, Incoming, JoinerState, Link, Op},
    transport::{Channel, PeerId, Transport, TransportEvent},
    types::{Fingerprint, Types},
    wire::{Message, Update},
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
                self.incoming.push(value.kind, entity, Op::Set(value.bytes));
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
            message => {
                self.joiner.applied_reliable += 1;
                self.joiner_structure(message, cmd);
            }
        }
    }

    fn joiner_structure(&mut self, message: Message, cmd: &mut CommandQueue) {
        match message {
            Message::Step(step) => self.joiner.floor = self.joiner.floor.max(step),
            Message::Spawn { id, parent, .. } => {
                let entity = cmd.spawn((Replicated, Mirror, HostId(id))).entity();
                if let Some(parent) = parent.and_then(|parent| self.ids.by_id.get(&parent)) {
                    cmd.insert(ChildOf::new(*parent), entity);
                }
                self.ids.by_id.insert(id, entity);
            }
            Message::Despawn { id } => {
                if let Some(entity) = self.ids.by_id.remove(&id) {
                    cmd.despawn(entity);
                }
            }
            Message::Insert { id, kind, value } => self.joiner_op(id, kind, Op::Set(value)),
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

    fn joiner_op(&mut self, id: u64, kind: u16, op: Op) {
        if let Some(entity) = self.ids.by_id.get(&id) {
            self.incoming.push(kind, *entity, op);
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
                self.joiner_op(value.id, value.kind, Op::Set(value.bytes));
            }
        }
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
    locals: Query<Entity, (With<Replicated>, Without<HostId>)>,
    unmarked: Query<Entity, (With<Replicated>, Without<Mirror>)>,
    mut cmd: CommandQueue,
) {
    let Some(role) = session.role() else {
        return;
    };
    let Some(mut transport) = session.transport.take() else {
        return;
    };
    let fingerprint = Fingerprint::new(&types, registry.as_deref());
    let was_live = session.state() == SessionState::Live;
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
    if role == Role::Joiner {
        net.joiner_updates();
        for entity in unmarked.iter() {
            cmd.insert(Mirror, entity);
        }
        if net.joiner.link.synced && !was_live {
            net.session.set_state(SessionState::Live);
            for entity in locals.iter() {
                cmd.despawn(entity);
            }
        }
    }
    transport.flush();
    net.session.transport = Some(transport);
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
        let Op::Set(bytes) = op else {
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
