use std::{any::Any, collections::HashMap};

use concerto_ecs::{
    Entity, Res, ResMut, Resource, component::scene::SceneEntityRef, reflect::AppTypeRegistry,
};
use concerto_foundation::assets::{asset_server::AssetServer, handle::LiveLeaves};
use concerto_reflect::{LeafError, LeafHook, Reflect};

use crate::wire::{Reader, Writer};

#[derive(Resource, Default)]
pub(crate) struct Codec {
    pub(crate) live: Option<LiveLeaves>,
}

pub(crate) fn prepare_codec(
    mut codec: ResMut<Codec>,
    registry: Option<Res<AppTypeRegistry>>,
    server: Option<Res<AssetServer>>,
) {
    if codec.live.is_some() {
        return;
    }
    if let Some(registry) = registry {
        codec.live = Some(LiveLeaves::from_parts(&registry.read(), server.as_deref()));
    }
}

pub(crate) struct Encoding<F: Fn(Entity) -> Option<u64>> {
    pub(crate) id_of: F,
}

impl<F: Fn(Entity) -> Option<u64>> LeafHook for Encoding<F> {
    fn encode(&mut self, leaf: &dyn Reflect) -> Option<Result<Vec<u8>, LeafError>> {
        let reference = (leaf as &dyn Any).downcast_ref::<SceneEntityRef>()?;
        let mut out = Writer::new();
        out.option(reference.entity().and_then(&self.id_of));
        Some(Ok(out.finish()))
    }

    fn decode(&mut self, _: &mut dyn Reflect, _: &[u8]) -> Option<Result<(), LeafError>> {
        None
    }
}

pub(crate) struct Decoding<'a> {
    pub(crate) ids: &'a HashMap<u64, Entity>,
    pub(crate) live: Option<&'a mut LiveLeaves>,
}

impl LeafHook for Decoding<'_> {
    fn encode(&mut self, _: &dyn Reflect) -> Option<Result<Vec<u8>, LeafError>> {
        None
    }

    fn decode(&mut self, leaf: &mut dyn Reflect, bytes: &[u8]) -> Option<Result<(), LeafError>> {
        if let Some(reference) = (leaf as &mut dyn Any).downcast_mut::<SceneEntityRef>() {
            let Some(id) = Reader::new(bytes).option() else {
                return Some(Err(LeafError("not an entity reference".into())));
            };
            *reference = id
                .and_then(|id| self.ids.get(&id))
                .map_or_else(SceneEntityRef::default, |entity| {
                    SceneEntityRef::Entity(*entity)
                });
            return Some(Ok(()));
        }
        self.live.as_mut()?.decode(leaf, bytes)
    }
}
