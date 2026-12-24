use std::any::TypeId;

use concerto_ecs::Resource;
use concerto_foundation::{assets::registry::AssetRegistry, hash::Fnv1a};
use concerto_reflect::{Reflect, compact};

use crate::session::Refusal;

const PROTOCOL: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    pub(crate) protocol: u32,
    pub(crate) types: u64,
    pub(crate) content: u64,
}

impl Fingerprint {
    pub(crate) fn new(types: &Types, registry: Option<&AssetRegistry>) -> Self {
        Self {
            protocol: PROTOCOL,
            types: types.hash(),
            content: registry.map_or(0, Self::content),
        }
    }

    fn content(registry: &AssetRegistry) -> u64 {
        let mut entries: Vec<_> = registry.iter().collect();
        entries.sort_by_key(|entry| entry.id);
        let mut hash = Fnv1a::new();
        for entry in entries {
            hash.raw(&entry.id.to_bytes());
            hash.bytes(entry.address.as_bytes());
            hash.bytes(entry.kind.as_bytes());
        }
        hash.finish()
    }

    pub(crate) fn refusal(&self, joiner: &Fingerprint) -> Option<Refusal> {
        if self.protocol != joiner.protocol {
            Some(Refusal::Protocol)
        } else if self.types != joiner.types {
            Some(Refusal::Types)
        } else if self.content != joiner.content {
            Some(Refusal::Content)
        } else {
            None
        }
    }
}

struct Entry {
    path: &'static str,
    type_id: TypeId,
    owner_written: bool,
    interpolated: bool,
    layout: String,
}

#[derive(Resource, Default)]
pub(crate) struct Types {
    entries: Vec<Entry>,
}

impl Types {
    pub(crate) fn add<T: Reflect + Default + 'static>(
        &mut self,
        owner_written: bool,
        interpolated: bool,
    ) -> bool {
        let type_id = TypeId::of::<T>();
        if self.entries.iter().any(|entry| entry.type_id == type_id) {
            return false;
        }
        let mut scratch = T::default();
        let path = std::any::type_name::<T>();
        let at = self.entries.partition_point(|entry| entry.path < path);
        self.entries.insert(
            at,
            Entry {
                path,
                type_id,
                owner_written,
                interpolated,
                layout: compact::layout(&mut scratch),
            },
        );
        true
    }

    pub(crate) fn id_of<T: 'static>(&self) -> Option<u16> {
        let type_id = TypeId::of::<T>();
        self.entries
            .iter()
            .position(|entry| entry.type_id == type_id)
            .and_then(|index| u16::try_from(index).ok())
    }

    pub(crate) fn is_owner_written(&self, kind: u16) -> bool {
        self.entries
            .get(usize::from(kind))
            .is_some_and(|entry| entry.owner_written)
    }

    fn hash(&self) -> u64 {
        let mut hash = Fnv1a::new();
        for entry in &self.entries {
            hash.bytes(entry.path.as_bytes());
            hash.count(usize::from(entry.owner_written));
            hash.count(usize::from(entry.interpolated));
            hash.bytes(entry.layout.as_bytes());
        }
        hash.finish()
    }
}
