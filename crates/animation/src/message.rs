use std::any::{Any, TypeId};

use concerto_ecs::{
    Entity, Query, Res,
    reflect::AppTypeRegistry,
    signal::{EntitySignal, On, Signal},
};
use concerto_foundation::assets::handle::AssetHandle;
use concerto_name::Name;
use concerto_reflect::{
    PropertyVisitorMut, Reflect, ReflectDefault, ReflectedValue, TypeData, TypeRegistration,
    TypeRegistry, ValueWarning,
};

use crate::{clip::AnimationClip, player::AnimationPlayer};

/// A value an animation graph can receive, queued with `AnimationPlayer::send`; register it with `register_animation_message`.
pub trait AnimationMessage: Reflect + Clone {}

/// Raised inside the graph by a clip node on each frame its clip wraps, or, played once, stops.
///
/// A state machine above the clip node moves on it with
/// [`on_message`](crate::node::state_machine::AnimationFSMTrigger::on_message), which any
/// clip below the state ends, or with
/// [`on_message_value`](crate::node::state_machine::AnimationFSMTrigger::on_message_value) of a
/// `ClipEnded` naming one clip, which only that clip ends: a state that plays a one-shot beside
/// a looping clip then leaves when the one-shot ends, not when the loop wraps.
///
/// It never leaves the player's graph and is not a signal, so nothing on the character hears
/// it; game code follows the machine's states instead.
#[derive(Clone, Default, Reflect)]
#[reflect(Default)]
pub struct ClipEnded {
    /// The clip that ended, as the clip node plays it.
    pub clip: AssetHandle<AnimationClip>,
}

impl AnimationMessage for ClipEnded {}

/// Raised by a [`StandingNode`](crate::node::StandingNode) once the pose it passes through stands, once per entry into its state, and triggered on the character.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub struct Stood;

impl Signal for Stood {}

impl EntitySignal for Stood {}

impl AnimationMessage for Stood {}

#[derive(Clone, Copy)]
pub(crate) struct ReflectAnimationMessage;

impl TypeData for ReflectAnimationMessage {}

/// The type paths of the message types registered with `register_animation_message`, in order.
pub fn animation_message_types(registry: &TypeRegistry) -> Vec<String> {
    let mut paths: Vec<String> = registry
        .iter()
        .filter(|registration| registration.data::<ReflectAnimationMessage>().is_some())
        .map(|registration| registration.type_path().to_owned())
        .collect();
    paths.sort();
    paths
}

/// Whether `message` is of a type registered with `register_animation_message`.
pub fn is_animation_message(registry: &TypeRegistry, message: &dyn Reflect) -> bool {
    registry
        .get((message as &dyn Any).type_id())
        .is_some_and(|registration| registration.data::<ReflectAnimationMessage>().is_some())
}

/// Reads JSON shaped as the inspector shows it as a message of the registered type `type_path`.
///
/// # Errors
///
/// Returns a message saying why when `type_path` is not registered with
/// `register_animation_message`, has no `Default`, or `json` does not fit it.
pub fn decode_animation_message(
    registry: &TypeRegistry,
    type_path: &str,
    json: &serde_json::Value,
) -> Result<ReflectedValue, String> {
    let registration = registry
        .get_by_name(type_path)
        .filter(|registration| registration.type_path() == type_path)
        .filter(|registration| registration.data::<ReflectAnimationMessage>().is_some())
        .ok_or_else(|| format!("{type_path} is not a registered animation message type"))?;
    if registration.data::<ReflectDefault>().is_none() {
        return Err(format!(
            "{type_path} has no Default, so a message cannot be built from JSON"
        ));
    }
    ReflectedValue::from_json(json, TypeRegistration::type_id(&registration), registry)
}

/// Builds the message of the registered type `type_path` from `stored`, as `decode_animation_message` read it; none when the type is not a registered message or the value does not fit.
pub fn build_animation_message(
    registry: &TypeRegistry,
    type_path: &str,
    stored: &ReflectedValue,
) -> Option<Box<dyn Reflect>> {
    let registration = registry
        .get_by_name(type_path)
        .filter(|registration| registration.type_path() == type_path)
        .filter(|registration| registration.data::<ReflectAnimationMessage>().is_some())?;
    let mut message = registration.data::<ReflectDefault>()?.default();
    stored.apply(message.as_mut()).is_empty().then_some(message)
}

/// Queues `message` on the `AnimationPlayer` of `character`, which does nothing without one; the message type must be registered with `register_animation_message`.
pub struct SendAnimationMessage<M: AnimationMessage> {
    /// The entity that carries the `AnimationPlayer`.
    pub character: Entity,
    /// The message to queue.
    pub message: M,
}

impl<M: AnimationMessage> Signal for SendAnimationMessage<M> {}

/// Queues the message of the registered type `type_path` built from the stored `value` on the `AnimationPlayer` of `character`; nothing happens without a player or when the type is not registered with `register_animation_message`. `decode_animation_message` reads the value.
pub struct SendReflectedMessage {
    /// The entity that carries the `AnimationPlayer`.
    pub character: Entity,
    /// The full type path of the message type.
    pub type_path: String,
    /// The message's fields, as `decode_animation_message` reads them.
    pub value: ReflectedValue,
}

impl Signal for SendReflectedMessage {}

pub(crate) fn queue_reflected_message(
    on: On<SendReflectedMessage>,
    types: Res<AppTypeRegistry>,
    mut players: Query<&mut AnimationPlayer>,
) {
    let sent = on.signal();
    let types = types.read();
    if let Some(mut player) = players.get_entity_mut(sent.character)
        && let Some(message) = build_animation_message(&types, &sent.type_path, &sent.value)
    {
        player.send_reflected(message, &types);
    }
}

pub(crate) fn queue_message<M: AnimationMessage>(
    on: On<SendAnimationMessage<M>>,
    mut players: Query<&mut AnimationPlayer>,
) {
    let sent = on.signal();
    if let Some(mut player) = players.get_entity_mut(sent.character) {
        player.send(sent.message.clone());
    }
}

/// The type of a message a graph reacts to, stored by its type path and matched by its type once the graph is made live.
#[derive(Clone, Debug, Default, Reflect, serde::Serialize, serde::Deserialize)]
#[reflect(Default)]
pub struct MessageType {
    path: Name,
    #[reflect(skip)]
    #[serde(skip)]
    id: Option<TypeId>,
}

impl MessageType {
    /// The type of `M`.
    pub fn of<M: AnimationMessage>() -> Self {
        Self {
            path: Name::new(std::any::type_name::<M>()),
            id: Some(TypeId::of::<M>()),
        }
    }

    /// The type stored by the full type path `path`, which matches no message until the graph that holds it is made live.
    pub fn named(path: Name) -> Self {
        Self { path, id: None }
    }

    /// The type path it is stored by.
    pub fn path(&self) -> Name {
        self.path
    }

    /// Whether `message` is of this type; never before the type is resolved.
    pub fn matches(&self, message: &dyn Reflect) -> bool {
        self.id == Some((message as &dyn Any).type_id())
    }
}

pub(crate) fn resolve_message_types(
    value: &mut dyn Reflect,
    registry: &TypeRegistry,
) -> Vec<ValueWarning> {
    let mut resolver = Resolver {
        registry,
        path: Vec::new(),
        warnings: Vec::new(),
    };
    resolver.visit(value);
    resolver.warnings
}

struct Resolver<'a> {
    registry: &'a TypeRegistry,
    path: Vec<String>,
    warnings: Vec<ValueWarning>,
}

impl Resolver<'_> {
    fn visit(&mut self, value: &mut dyn Reflect) {
        let Some(message) = value.downcast_mut::<MessageType>() else {
            value.visit_mut(self);
            return;
        };
        let registration = self
            .registry
            .get_by_name(&message.path)
            .filter(|registration| message.path == *registration.type_path());
        message.id = registration
            .filter(|registration| registration.data::<ReflectAnimationMessage>().is_some())
            .map(|registration| TypeRegistration::type_id(&registration));
        if message.id.is_none() {
            self.warnings.push(ValueWarning {
                path: self.path.join("."),
                reason: format!(
                    "message type {} is not registered with register_animation_message, so its trigger never fires",
                    message.path
                ),
            });
        }
    }
}

impl PropertyVisitorMut for Resolver<'_> {
    fn field(&mut self, name: &'static str, value: &mut dyn Reflect) {
        self.path.push(name.to_owned());
        self.visit(value);
        self.path.pop();
    }

    fn element(&mut self, index: usize, value: &mut dyn Reflect) {
        self.path.push(index.to_string());
        self.visit(value);
        self.path.pop();
    }
}
