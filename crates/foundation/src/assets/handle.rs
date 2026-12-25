use std::{
    any::{Any, TypeId},
    collections::HashMap,
    fmt::Debug,
    marker::PhantomData,
    sync::Arc,
};

use super::{asset_server::AssetServer, Asset, AssetId, LoadableAsset};
use concerto_ecs::{
    component::scene::LiveEntityRefs,
    reflect::{AppTypeRegistry, ReflectSceneLeaf},
    Event, World,
};
use concerto_reflect::{
    decode_leaf, encode_leaf, FromType, GetTypeRegistration, JsonLeaf, Leaf, LeafError, LeafHook,
    Reflect, ReflectJson, ReflectMut, ReflectRef, TypeData, TypeRegistration, TypeRegistry,
};
use crossbeam_channel::Sender;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Sent when an asset stops being referenced.
#[derive(Clone, Event)]
pub enum AssetLifetimeEvent {
    /// The last strong handle to the asset with this id was dropped.
    Dropped(AssetId),
}

impl AssetLifetimeEvent {
    /// Returns the id of the asset the event is about.
    pub fn id(&self) -> AssetId {
        match self {
            AssetLifetimeEvent::Dropped(id) => *id,
        }
    }
}

/// Sent when an asset of type `A`, loaded or added, lands in its `AssetStore<A>`.
#[derive(Event)]
pub struct AssetLoaded<A: Asset> {
    /// The id of the asset that landed.
    pub id: AssetId,
    _asset: PhantomData<fn() -> A>,
}

impl<A: Asset> AssetLoaded<A> {
    pub(crate) fn new(id: AssetId) -> Self {
        Self {
            id,
            _asset: PhantomData,
        }
    }
}

/// Sent when a load fails, with the id that was asked for.
///
/// The reason is in the log.
#[derive(Event, Clone)]
pub struct AssetLoadFailed {
    /// The id that was asked for.
    pub id: AssetId,
}

/// The shared part of a strong [`AssetHandle`]; dropping the last one reports the asset
/// unreferenced.
pub struct StrongAssetHandle {
    pub(crate) id: AssetId,
    pub(crate) lifetime_sender: Sender<AssetLifetimeEvent>,
}

impl Drop for StrongAssetHandle {
    fn drop(&mut self) {
        let _ = self
            .lifetime_sender
            .send(AssetLifetimeEvent::Dropped(self.id));
    }
}

impl Debug for StrongAssetHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StrongAssetHandle")
            .field("id", &self.id)
            .finish()
    }
}

/// A handle to an asset of type `A`.
///
/// `Strong` keeps the asset alive: once the last strong handle to it drops,
/// the asset is reported as no longer referenced. `Weak` is a bare
/// [`AssetId`] reference that keeps nothing alive and does not resolve to a
/// loaded asset on its own.
///
/// `AssetHandle` serializes to and deserializes from its bare `AssetId`.
/// Deserializing always produces a `Weak` handle, since deserialization has no
/// [`AssetServer`] to resolve a `Strong` handle against.
pub enum AssetHandle<A: Asset> {
    /// Keeps the asset alive while any strong handle to it exists.
    Strong(Arc<StrongAssetHandle>, PhantomData<A>),
    /// Names the asset by id without keeping it alive.
    Weak(AssetId, PhantomData<A>),
}

impl<A: Asset> AssetHandle<A> {
    pub(crate) fn strong(handle: Arc<StrongAssetHandle>) -> Self {
        AssetHandle::Strong(handle, PhantomData)
    }

    /// Creates a weak handle to `id`.
    pub fn weak(id: AssetId) -> Self {
        AssetHandle::Weak(id, PhantomData)
    }

    /// Returns the id of the asset the handle refers to.
    pub fn id(&self) -> AssetId {
        match self {
            AssetHandle::Strong(handle, _) => handle.id,
            AssetHandle::Weak(id, _) => *id,
        }
    }
}

impl<A: Asset> Clone for AssetHandle<A> {
    fn clone(&self) -> Self {
        match self {
            AssetHandle::Strong(handle, _) => AssetHandle::Strong(handle.clone(), PhantomData),
            AssetHandle::Weak(id, _) => AssetHandle::Weak(*id, PhantomData),
        }
    }
}

impl<A: Asset> Debug for AssetHandle<A> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AssetHandle::Strong(_, _) => write!(f, "AssetHandle::Strong({:?})", self.id()),
            AssetHandle::Weak(id, _) => write!(f, "AssetHandle::Weak({id:?})"),
        }
    }
}

impl<A: Asset> Serialize for AssetHandle<A> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.id().serialize(serializer)
    }
}

impl<'de, A: Asset> Deserialize<'de> for AssetHandle<A> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = AssetId::deserialize(deserializer)?;
        Ok(AssetHandle::weak(id))
    }
}

impl<A: Asset> Default for AssetHandle<A> {
    /// The empty handle: weak, naming no asset.
    fn default() -> Self {
        Self::weak(AssetId::nil())
    }
}

impl<A: Asset> PartialEq for AssetHandle<A> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Strong(l0, l1), Self::Strong(r0, r1)) => l0.id == r0.id && l1 == r1,
            (Self::Weak(l0, l1), Self::Weak(r0, r1)) => l0 == r0 && l1 == r1,
            _ => false,
        }
    }
}

impl<A: Asset> Leaf for AssetHandle<A> {
    fn encode(&self) -> Result<Vec<u8>, LeafError> {
        encode_leaf(&self.id())
    }

    fn decode(&mut self, bytes: &[u8]) -> Result<(), LeafError> {
        let mut id = AssetId::nil();
        decode_leaf(&mut id, bytes)?;
        if !id.is_nil() {
            log::warn!(
                "{} was read without its scene type data, so it stays weak and loads nothing; \
                 register it with App::register_type",
                std::any::type_name::<Self>()
            );
        }
        *self = Self::weak(id);
        Ok(())
    }
}

impl<A: Asset> Reflect for AssetHandle<A> {
    fn reflect_ref(&self) -> ReflectRef<'_> {
        ReflectRef::Leaf(self)
    }

    fn reflect_mut(&mut self) -> ReflectMut<'_> {
        ReflectMut::Leaf(self)
    }
}

impl<A: LoadableAsset> GetTypeRegistration for AssetHandle<A> {
    fn get_type_registration() -> TypeRegistration {
        let mut registration = TypeRegistration::of::<Self>();
        registration.insert(<ReflectSceneLeaf as FromType<Self>>::from_type());
        registration.insert(<ReflectJson as FromType<Self>>::from_type());
        registration.insert(<ReflectAssetHandle as FromType<Self>>::from_type());
        registration
    }
}

impl<A: Asset> JsonLeaf for AssetHandle<A> {
    /// The asset's id as 32 hex digits; reading one back gives a weak handle.
    fn to_json(&self) -> serde_json::Value {
        serde_json::Value::String(self.id().simple_hex())
    }

    fn from_json(value: &serde_json::Value) -> Result<Self, String> {
        value
            .as_str()
            .and_then(|id| AssetId::from_simple_hex(id).ok())
            .map(Self::weak)
            .ok_or_else(|| "expected an asset id of 32 hex digits".to_owned())
    }
}

/// Why [`ReflectAssetHandle::set`] left a value unchanged.
#[derive(Debug, PartialEq, Eq)]
pub enum SetHandleError {
    /// The value is not an `AssetHandle` of this type.
    NotThisHandle,
    /// The server neither loads nor names the asset's kind.
    AssetNotRegistered,
}

/// An `AssetHandle<A>` described without naming `A`.
#[derive(Clone, Copy)]
pub struct ReflectAssetHandle {
    kind: &'static str,
    id: fn(&dyn Reflect) -> Option<AssetId>,
    set: fn(&mut dyn Reflect, &AssetServer, AssetId) -> Result<(), SetHandleError>,
    name_unregistered: fn(&AssetServer),
}

impl TypeData for ReflectAssetHandle {}

impl ReflectAssetHandle {
    /// The handled asset's kind, as [`Asset::name`] gives it.
    pub fn kind(&self) -> &'static str {
        self.kind
    }

    /// The id `value` holds, or `None` if it is not this handle type.
    pub fn id(&self, value: &dyn Reflect) -> Option<AssetId> {
        (self.id)(value)
    }

    /// Writes into `value` a handle to `id` loaded through `server`.
    ///
    /// The handle is a weak one when `server` only names the asset's kind.
    ///
    /// # Errors
    ///
    /// Returns [`SetHandleError::NotThisHandle`] when `value` is not this
    /// handle type, and [`SetHandleError::AssetNotRegistered`] when `server`
    /// neither loads nor names the asset's kind. `value` is left unchanged.
    pub fn set(
        &self,
        value: &mut dyn Reflect,
        server: &AssetServer,
        id: AssetId,
    ) -> Result<(), SetHandleError> {
        (self.set)(value, server, id)
    }

    /// Lets `server` [name](AssetServer::name_asset) the handled asset's kind, unless it loads it.
    ///
    /// For an editor that edits references of types a game registered, whose kinds it may not
    /// know. Afterwards [`set`](Self::set) through `server` never fails for want of the kind.
    ///
    /// # Panics
    ///
    /// Panics if a thread panicked while holding one of the server's locks.
    pub fn name_unregistered(&self, server: &AssetServer) {
        (self.name_unregistered)(server);
    }
}

impl<A: LoadableAsset> FromType<AssetHandle<A>> for ReflectAssetHandle {
    fn from_type() -> Self {
        Self {
            kind: A::name(),
            id: |value| {
                (value as &dyn std::any::Any)
                    .downcast_ref::<AssetHandle<A>>()
                    .map(AssetHandle::id)
            },
            set: |value, server, id| {
                let handle = (value as &mut dyn std::any::Any)
                    .downcast_mut::<AssetHandle<A>>()
                    .ok_or(SetHandleError::NotThisHandle)?;
                if server.names_asset::<A>() {
                    *handle = AssetHandle::weak(id);
                    return Ok(());
                }
                if !server.is_registered::<A>() {
                    return Err(SetHandleError::AssetNotRegistered);
                }
                *handle = server.load(id);
                Ok(())
            },
            name_unregistered: |server| {
                if !server.is_registered::<A>() {
                    server.name_asset::<A>();
                }
            },
        }
    }
}

impl<A: LoadableAsset> FromType<AssetHandle<A>> for ReflectSceneLeaf {
    fn from_type() -> Self {
        Self {
            spawn: |leaf, bytes, spawn| {
                let handle = (leaf as &mut dyn std::any::Any)
                    .downcast_mut::<AssetHandle<A>>()
                    .ok_or_else(|| LeafError("not this asset's handle".into()))?;
                let mut id = AssetId::nil();
                decode_leaf(&mut id, bytes)?;
                *handle = match spawn.world.get_resource::<AssetServer>() {
                    Some(server) if !id.is_nil() => server.load::<A>(id),
                    _ => AssetHandle::weak(id),
                };
                Ok(())
            },
            capture: |leaf, capture| {
                let handle = (leaf as &dyn std::any::Any)
                    .downcast_ref::<AssetHandle<A>>()
                    .ok_or_else(|| LeafError("not this asset's handle".into()))?;
                capture.reference(handle.id());
                encode_leaf(&handle.id())
            },
        }
    }
}

/// Writes values into a live world.
///
/// Entity references are written as [`LiveEntityRefs`] stores them, and asset
/// handles are loaded through the world's [`AssetServer`] as a scene spawns them.
pub struct LiveLeaves {
    server: Option<AssetServer>,
    handles: HashMap<TypeId, ReflectAssetHandle>,
}

impl LiveLeaves {
    /// Takes the handle types registered in `world` and its asset server, if it has one.
    pub fn new(world: &World) -> Self {
        let server = world.get_resource::<AssetServer>();
        match world.get_resource::<AppTypeRegistry>() {
            Some(registry) => Self::from_parts(&registry.read(), server),
            None => Self {
                server: server.cloned(),
                handles: HashMap::new(),
            },
        }
    }

    /// Takes the handle types registered in `registry` and the asset server to load them through.
    ///
    /// For a caller that reads a world's resources without holding the world.
    pub fn from_parts(registry: &TypeRegistry, server: Option<&AssetServer>) -> Self {
        let handles = registry
            .iter()
            .filter_map(|registration| {
                Some((
                    (*registration).type_id(),
                    *registration.data::<ReflectAssetHandle>()?,
                ))
            })
            .collect();
        Self {
            server: server.cloned(),
            handles,
        }
    }
}

impl LeafHook for LiveLeaves {
    fn encode(&mut self, leaf: &dyn Reflect) -> Option<Result<Vec<u8>, LeafError>> {
        LiveEntityRefs.encode(leaf)
    }

    fn decode(&mut self, leaf: &mut dyn Reflect, bytes: &[u8]) -> Option<Result<(), LeafError>> {
        if let Some(decoded) = LiveEntityRefs.decode(leaf, bytes) {
            return Some(decoded);
        }
        let handle = self.handles.get(&(&*leaf as &dyn Any).type_id())?;
        let server = self.server.as_ref()?;
        let mut id = AssetId::nil();
        if let Err(error) = decode_leaf(&mut id, bytes) {
            return Some(Err(error));
        }
        if id.is_nil() {
            return None;
        }
        Some(handle.set(leaf, server, id).map_err(|error| match error {
            SetHandleError::NotThisHandle => LeafError("not this asset's handle".into()),
            SetHandleError::AssetNotRegistered => LeafError(format!(
                "{} assets are not registered with the asset server",
                handle.kind()
            )),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Serialize, serde::Deserialize)]
    struct Note;

    impl Asset for Note {
        fn name() -> &'static str {
            "Note"
        }
    }

    impl LoadableAsset for Note {}

    fn json_codec() -> concerto_reflect::ReflectJson {
        let mut registry = concerto_reflect::TypeRegistry::default();
        registry.register::<AssetHandle<Note>>();
        *registry
            .get_type_data::<concerto_reflect::ReflectJson>(
                std::any::TypeId::of::<AssetHandle<Note>>(),
            )
            .unwrap()
    }

    fn handle_from_json(value: &serde_json::Value) -> Result<AssetId, String> {
        let decoded = (json_codec().from_json)(value)?;
        let handle = (decoded.as_ref() as &dyn std::any::Any)
            .downcast_ref::<AssetHandle<Note>>()
            .unwrap();
        assert!(matches!(handle, AssetHandle::Weak(..)));
        Ok(handle.id())
    }

    #[test]
    fn a_handle_is_its_asset_id_as_32_hex_digits_in_json_and_nothing_else_decodes() {
        let registry = handle_registry();
        let id = AssetId::new();
        let handle = AssetHandle::<Note>::weak(id);
        let json = serde_json::Value::String(id.simple_hex());

        assert_eq!((json_codec().to_json)(&handle), json);
        assert_eq!(concerto_reflect::to_json(&handle, &registry), json);
        assert_eq!(handle_from_json(&json), Ok(id));
        let stored = concerto_reflect::ReflectedValue::from_json(
            &json,
            std::any::TypeId::of::<AssetHandle<Note>>(),
            &registry,
        )
        .unwrap();
        let mut loaded = AssetHandle::<Note>::default();
        assert!(stored.apply(&mut loaded).is_empty());
        assert_eq!(loaded.id(), id);

        for value in [serde_json::json!("not an id"), serde_json::json!(7)] {
            assert!(handle_from_json(&value).is_err(), "{value} must not decode");
            assert!(
                concerto_reflect::ReflectedValue::from_json(
                    &value,
                    std::any::TypeId::of::<AssetHandle<Note>>(),
                    &registry,
                )
                .is_err(),
                "{value}"
            );
        }
    }

    fn handle_registry() -> concerto_reflect::TypeRegistry {
        let mut registry = concerto_reflect::TypeRegistry::default();
        registry.register::<AssetHandle<Note>>();
        registry
    }
}
