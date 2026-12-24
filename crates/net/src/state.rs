use std::collections::{HashMap, HashSet};

use concerto_ecs::{
    Entity, ResMut, Resource,
    component::{CheckChangeTicks, Tick},
    signal::On,
};

use crate::{
    transport::PeerId,
    wire::{Message, Update, WireValue},
};

#[derive(Default)]
struct Parts {
    seen: u64,
    count: u8,
}

#[derive(Default)]
pub(crate) struct Heard {
    step: Option<u32>,
    parts: Parts,
    pub(crate) tick: Option<u32>,
}

impl Heard {
    pub(crate) const MAX_PARTS: usize = 64;

    pub(crate) fn step(&self) -> Option<u32> {
        self.step
    }

    pub(crate) fn accept(&mut self, update: &Update) -> bool {
        if usize::from(update.parts) > Self::MAX_PARTS || update.part >= update.parts {
            return false;
        }
        if self.step.is_some_and(|step| update.step < step) {
            return false;
        }
        if self.step != Some(update.step) {
            self.step = Some(update.step);
            self.parts = Parts {
                seen: 0,
                count: update.parts,
            };
        }
        let part = 1u64 << update.part;
        if self.parts.seen & part != 0 || self.parts.count != update.parts {
            return false;
        }
        self.parts.seen |= part;
        if self.parts.seen.count_ones() == u32::from(self.parts.count) {
            self.tick = Some(update.tick);
        }
        true
    }
}

#[derive(Default)]
pub(crate) struct Link {
    pub(crate) synced: bool,
    pub(crate) acked: Option<Tick>,
    pub(crate) sent_reliable: u32,
    pub(crate) heard: Heard,
}

impl Link {
    fn clamp(&mut self, check: CheckChangeTicks) {
        if let Some(acked) = &mut self.acked {
            acked.check_tick(check);
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct Ids {
    pub(crate) by_id: HashMap<u64, Entity>,
}

pub(crate) enum Gone {
    Component { entity: Entity, kind: u16 },
    Entity(Entity),
}

pub(crate) struct Announced {
    pub(crate) entity: Entity,
    pub(crate) message: Message,
    pub(crate) link: Option<Entity>,
    pub(crate) scene: bool,
}

pub(crate) struct Handover {
    pub(crate) entity: Entity,
    pub(crate) from: Option<Entity>,
    pub(crate) to: Option<Entity>,
}

#[derive(Resource, Default)]
pub(crate) struct HostState {
    pub(crate) peers: HashMap<PeerId, Entity>,
    pub(crate) links: HashMap<PeerId, Link>,
    pub(crate) announced: Vec<Announced>,
    pub(crate) fresh: HashSet<Entity>,
    pub(crate) gone: Vec<Gone>,
    pub(crate) owners: HashMap<Entity, Entity>,
    pub(crate) handovers: Vec<Handover>,
    pub(crate) unshared: HashSet<Entity>,
    pub(crate) bound: HashSet<Entity>,
}

pub(crate) struct PendingBind {
    pub(crate) id: u64,
    pub(crate) link: u64,
    pub(crate) path: Vec<u64>,
}

#[derive(Default)]
pub(crate) struct Waiting {
    pub(crate) messages: Vec<Message>,
    pub(crate) values: Vec<WireValue>,
}

#[derive(Resource, Default)]
pub(crate) struct JoinerState {
    pub(crate) link: Link,
    pub(crate) host: Option<Entity>,
    pub(crate) inbox: Vec<Message>,
    pub(crate) applied_reliable: u32,
    pub(crate) floor: u32,
    pub(crate) held: Vec<Update>,
    pub(crate) binds: Vec<PendingBind>,
    pub(crate) waiting: HashMap<u64, Waiting>,
    pub(crate) links: Vec<u64>,
    pub(crate) bound_links: HashSet<u64>,
    pub(crate) pruned: HashSet<u64>,
}

pub(crate) fn clamp_ticks(
    on: On<CheckChangeTicks>,
    mut host: ResMut<HostState>,
    mut joiner: ResMut<JoinerState>,
) {
    let check = *on.signal();
    for link in host.links.values_mut() {
        link.clamp(check);
    }
    joiner.link.clamp(check);
}

#[derive(Clone, Copy)]
pub(crate) enum Horizon {
    Nobody,
    Everything,
    Since(Tick),
}

impl Horizon {
    pub(crate) fn includes(self, stamp: Tick, now: Tick) -> bool {
        match self {
            Horizon::Nobody => false,
            Horizon::Everything => true,
            Horizon::Since(acked) => stamp.is_newer_than(acked, now),
        }
    }
}

pub(crate) struct Insert {
    pub(crate) wire: WireValue,
    pub(crate) broadcast: bool,
}

pub(crate) struct Value {
    pub(crate) entity: Entity,
    pub(crate) stamp: Tick,
    pub(crate) wire: WireValue,
}

#[derive(Resource)]
pub(crate) struct Outgoing {
    pub(crate) tick: Option<Tick>,
    pub(crate) horizon: Horizon,
    pub(crate) sync: bool,
    pub(crate) structure: Vec<Message>,
    pub(crate) inserts: Vec<Insert>,
    pub(crate) values: Vec<Value>,
    pub(crate) bound: Vec<Message>,
}

impl Default for Outgoing {
    fn default() -> Self {
        Self {
            tick: None,
            horizon: Horizon::Nobody,
            sync: false,
            structure: Vec::new(),
            inserts: Vec::new(),
            values: Vec::new(),
            bound: Vec::new(),
        }
    }
}

pub(crate) enum Op {
    Set { bytes: Vec<u8>, step: Option<u32> },
    Remove,
}

pub(crate) struct Item {
    pub(crate) entity: Entity,
    pub(crate) op: Op,
}

#[derive(Resource, Default)]
pub(crate) struct Incoming {
    items: HashMap<u16, Vec<Item>>,
}

impl Incoming {
    pub(crate) fn push(&mut self, kind: u16, entity: Entity, op: Op) {
        self.items
            .entry(kind)
            .or_default()
            .push(Item { entity, op });
    }

    pub(crate) fn take(&mut self, kind: u16) -> Vec<Item> {
        self.items.remove(&kind).unwrap_or_default()
    }

    pub(crate) fn clear(&mut self) {
        self.items.clear();
    }
}
