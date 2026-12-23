use std::collections::{HashMap, HashSet};

use concerto_ecs::{
    CommandQueue, Component, Entity, Query, Ref, Res, ResMut, With,
    component::Tick,
    entity::hierarchy::ChildOf,
    query::change_detection::DetectChanges,
    signal::{On, lifecycle::Remove},
    system::input::SystemChangeTick,
};
use concerto_reflect::{Reflect, compact};
use log::warn;

use crate::{
    codec::Encoding,
    replicated::{HostId, Owned, Owner, Peer, Replicated},
    session::{Role, Session, SessionState},
    state::{
        Announced, Gone, Handover, Heard, Horizon, HostState, Ids, Insert, JoinerState, Outgoing,
        Value,
    },
    transport::{Channel, PeerId, Transport},
    types::Types,
    wire::{Message, Update, WireValue},
};

struct Fresh {
    entity: Entity,
    parent: Option<Entity>,
}

impl HostState {
    fn horizon(&self, now: Tick) -> Horizon {
        self.links
            .values()
            .filter(|link| link.synced)
            .filter_map(|link| link.acked)
            .max_by_key(|acked| *now.relative_to(*acked))
            .map_or(Horizon::Nobody, Horizon::Since)
    }

    fn forget(
        &mut self,
        gone: Vec<Gone>,
        ids: &mut Ids,
        alive: impl Fn(Entity) -> bool,
    ) -> Vec<Message> {
        let mut messages = Vec::new();
        for gone in gone {
            match gone {
                Gone::Component { entity, kind } => {
                    let id = entity.to_bits();
                    if ids.by_id.contains_key(&id) && alive(entity) {
                        messages.push(Message::Remove { id, kind });
                    }
                }
                Gone::Entity(entity) => {
                    let id = entity.to_bits();
                    if ids.by_id.remove(&id).is_some() {
                        self.announced
                            .retain(|announced| announced.entity != entity);
                        self.owners.remove(&entity);
                        messages.push(Message::Despawn { id });
                    }
                }
            }
        }
        messages
    }

    fn announce(&mut self, mut fresh: Vec<Fresh>, ids: &mut Ids) -> Vec<Message> {
        let mut messages = Vec::new();
        let mut waiting: HashSet<Entity> = fresh.iter().map(|fresh| fresh.entity).collect();
        while !fresh.is_empty() {
            let ready: Vec<Fresh> = fresh
                .extract_if(.., |fresh| {
                    !fresh.parent.is_some_and(|parent| waiting.contains(&parent))
                })
                .collect();
            let ready = if ready.is_empty() {
                std::mem::take(&mut fresh)
            } else {
                ready
            };
            for Fresh { entity, parent } in ready {
                waiting.remove(&entity);
                let known = parent
                    .map(|parent| parent.to_bits())
                    .filter(|parent| ids.by_id.contains_key(parent));
                if parent.is_some() && known.is_none() {
                    warn!(
                        "Replicated entity {entity:?} has a parent that is not replicated: a joiner gets it without a parent"
                    );
                }
                let spawn = Message::Spawn {
                    id: entity.to_bits(),
                    parent: known,
                    link: None,
                };
                ids.by_id.insert(entity.to_bits(), entity);
                self.fresh.insert(entity);
                self.announced.push(Announced {
                    entity,
                    spawn: spawn.clone(),
                });
                messages.push(spawn);
            }
        }
        messages
    }

    fn hand_over(&mut self, wanted: HashMap<Entity, Entity>) {
        for (entity, to) in &wanted {
            let from = self.owners.get(entity).copied();
            if from != Some(*to) {
                self.handovers.push(Handover {
                    entity: *entity,
                    from,
                    to: Some(*to),
                });
            }
        }
        for (entity, from) in &self.owners {
            if !wanted.contains_key(entity) {
                self.handovers.push(Handover {
                    entity: *entity,
                    from: Some(*from),
                    to: None,
                });
            }
        }
        self.owners = wanted;
    }

    fn first_state(&self, peer: Entity, out: &Outgoing, step: u32) -> Vec<Message> {
        let mut messages = vec![Message::Step(step)];
        messages.extend(
            self.announced
                .iter()
                .map(|announced| announced.spawn.clone()),
        );
        messages.extend(out.inserts.iter().map(Insert::message));
        messages.extend(
            self.owners
                .iter()
                .filter(|owned| *owned.1 == peer)
                .map(|owned| Message::Own {
                    id: owned.0.to_bits(),
                }),
        );
        messages.push(Message::Synced);
        messages
    }

    fn step_state(&self, peer: Entity, out: &Outgoing, step: u32) -> Vec<Message> {
        let mut messages = out.structure.clone();
        messages.extend(
            out.inserts
                .iter()
                .filter(|insert| insert.broadcast)
                .map(Insert::message),
        );
        for handover in &self.handovers {
            let id = handover.entity.to_bits();
            if handover.from == Some(peer) {
                messages.push(Message::Disown { id });
            }
            if handover.to == Some(peer) {
                messages.push(Message::Own { id });
            }
        }
        if !messages.is_empty() {
            messages.insert(0, Message::Step(step));
        }
        messages
    }
}

impl Insert {
    fn message(&self) -> Message {
        Message::Insert {
            id: self.wire.id,
            kind: self.wire.kind,
            value: self.wire.bytes.clone(),
        }
    }
}

struct Header {
    step: u32,
    tick: u32,
    ack: Option<u32>,
    after: u32,
}

impl Header {
    fn send(self, values: Vec<WireValue>, peer: PeerId, transport: &mut dyn Transport) {
        let limit = transport.unreliable_limit().max(Update::HEADER + 1);
        let mut parts: Vec<Vec<WireValue>> = vec![Vec::new()];
        let mut size = Update::HEADER;
        for value in values {
            if size + value.size() > limit && size > Update::HEADER {
                parts.push(Vec::new());
                size = Update::HEADER;
            }
            size += value.size();
            parts
                .last_mut()
                .expect("there is always a part")
                .push(value);
        }
        if parts.len() > Heard::MAX_PARTS {
            warn!(
                "An update of {} parts is cut to {}: too many values changed in one step",
                parts.len(),
                Heard::MAX_PARTS
            );
            parts.truncate(Heard::MAX_PARTS);
        }
        let count = parts.len() as u8;
        for (part, values) in parts.into_iter().enumerate() {
            let update = Update {
                step: self.step,
                tick: self.tick,
                ack: self.ack,
                after: self.after,
                part: part as u8,
                parts: count,
                values,
            };
            transport.send(peer, Channel::Unreliable, update.encode());
        }
    }
}

pub(crate) fn begin_send(
    mut session: ResMut<Session>,
    tick: SystemChangeTick,
    mut host: ResMut<HostState>,
    joiner: Res<JoinerState>,
    mut ids: ResMut<Ids>,
    mut out: ResMut<Outgoing>,
    replicated: Query<(Entity, Option<&ChildOf>), With<Replicated>>,
    owners: Query<(Entity, &Owner)>,
    peers: Query<(), With<Peer>>,
    mut cmd: CommandQueue,
) {
    *out = Outgoing::default();
    if session.state() != SessionState::Live {
        return;
    }
    let now = tick.this_run();
    session.step += 1;
    out.tick = Some(now);
    if session.role() == Some(Role::Joiner) {
        out.horizon = joiner
            .link
            .acked
            .map_or(Horizon::Everything, Horizon::Since);
        return;
    }
    out.sync = host.links.values().any(|link| !link.synced);
    out.horizon = host.horizon(now);
    host.fresh.clear();
    host.handovers.clear();
    let gone = std::mem::take(&mut host.gone);
    out.structure = host.forget(gone, &mut ids, |entity| replicated.contains_entity(entity));
    let fresh = replicated
        .iter()
        .filter(|found| !ids.by_id.contains_key(&found.0.to_bits()))
        .map(|found| Fresh {
            entity: found.0,
            parent: found.1.map(ChildOf::parent),
        })
        .collect();
    let spawned = host.announce(fresh, &mut ids);
    out.structure.extend(spawned);
    let mut wanted = HashMap::new();
    for (entity, owner) in owners.iter() {
        if !peers.contains_entity(owner.0) {
            cmd.remove::<Owner>(entity);
        } else if ids.by_id.contains_key(&entity.to_bits()) {
            wanted.insert(entity, owner.0);
        }
    }
    host.hand_over(wanted);
}

pub(crate) fn collect<T: Component + Reflect>(
    session: Res<Session>,
    types: Res<Types>,
    host: Res<HostState>,
    ids: Res<Ids>,
    mut out: ResMut<Outgoing>,
    values: Query<(Entity, Ref<T>), With<Replicated>>,
    owned: Query<(), With<Owned>>,
    host_ids: Query<&HostId>,
) {
    let (Some(now), Some(kind), Some(role)) = (out.tick, types.id_of::<T>(), session.role()) else {
        return;
    };
    if role == Role::Joiner && !types.is_owner_written(kind) {
        return;
    }
    let id_of = |entity: Entity| match role {
        Role::Host => Some(entity.to_bits()).filter(|id| ids.by_id.contains_key(id)),
        Role::Joiner => host_ids.get_entity(entity).map(|id| id.0),
    };
    for (entity, value) in values.iter() {
        let Some(id) = id_of(entity) else {
            continue;
        };
        let fresh = role == Role::Host && (host.fresh.contains(&entity) || value.is_added());
        let changed = out.horizon.includes(value.last_changed(), now);
        let wanted = match role {
            Role::Host => fresh || out.sync || changed,
            Role::Joiner => changed && owned.contains_entity(entity),
        };
        if !wanted {
            continue;
        }
        let mut bytes = Vec::new();
        if let Err(error) = compact::encode(&*value, &mut Encoding { id_of: &id_of }, &mut bytes) {
            warn!("A {} is not sent: {error}", std::any::type_name::<T>());
            continue;
        }
        let wire = WireValue { id, kind, bytes };
        if fresh || (role == Role::Host && out.sync) {
            out.inserts.push(Insert {
                wire: wire.clone(),
                broadcast: fresh,
            });
        }
        if changed && !fresh {
            out.values.push(Value {
                entity,
                stamp: value.last_changed(),
                wire,
            });
        }
    }
}

pub(crate) fn finish_send(
    mut session: ResMut<Session>,
    mut host: ResMut<HostState>,
    joiner: Res<JoinerState>,
    mut out: ResMut<Outgoing>,
    types: Res<Types>,
) {
    let Some(now) = out.tick.take() else {
        return;
    };
    let Some(mut transport) = session.transport.take() else {
        return;
    };
    let step = session.step;
    if session.is_joiner() {
        Header {
            step,
            tick: *now,
            ack: joiner.link.heard.tick,
            after: 0,
        }
        .send(
            std::mem::take(&mut out.values)
                .into_iter()
                .map(|value| value.wire)
                .collect(),
            PeerId::HOST,
            transport.as_mut(),
        );
    } else {
        host.send(&out, &types, step, now, transport.as_mut());
    }
    transport.flush();
    session.transport = Some(transport);
}

impl HostState {
    fn send(
        &mut self,
        out: &Outgoing,
        types: &Types,
        step: u32,
        now: Tick,
        transport: &mut dyn Transport,
    ) {
        let peers: Vec<PeerId> = self.links.keys().copied().collect();
        for id in peers {
            let Some(peer) = self.peers.get(&id).copied() else {
                continue;
            };
            let synced = self.links.get(&id).is_some_and(|link| link.synced);
            let messages = if synced {
                self.step_state(peer, out, step)
            } else {
                self.first_state(peer, out, step)
            };
            let acked = self.links.get(&id).and_then(|link| link.acked);
            let values: Vec<WireValue> = out
                .values
                .iter()
                .filter(|value| {
                    synced
                        && acked.is_none_or(|acked| value.stamp.is_newer_than(acked, now))
                        && !(types.is_owner_written(value.wire.kind)
                            && self.owners.get(&value.entity) == Some(&peer))
                })
                .map(|value| value.wire.clone())
                .collect();
            let Some(link) = self.links.get_mut(&id) else {
                continue;
            };
            link.sent_reliable += messages.len() as u32;
            for message in messages {
                transport.send(id, Channel::Reliable, message.encode());
            }
            if !synced {
                link.synced = true;
                link.acked = Some(now);
            }
            Header {
                step,
                tick: *now,
                ack: link.heard.tick,
                after: link.sent_reliable,
            }
            .send(values, id, transport);
        }
    }
}

pub(crate) fn record_removed<T: Component>(
    on: On<Remove<T>>,
    session: Res<Session>,
    types: Res<Types>,
    mut host: ResMut<HostState>,
) {
    if let (true, Some(kind)) = (session.is_host(), types.id_of::<T>()) {
        host.gone.push(Gone::Component {
            entity: on.signal().entity,
            kind,
        });
    }
}

pub(crate) fn record_unreplicated(
    on: On<Remove<Replicated>>,
    session: Res<Session>,
    mut host: ResMut<HostState>,
) {
    if session.is_host() {
        host.gone.push(Gone::Entity(on.signal().entity));
    }
}
