use concerto_ecs::{Entity, Query, Res, system::input::SystemInputData};
use concerto_foundation::assets::asset_store::AssetStore;
use concerto_physics::ragdoll::{BodyPose, RagdollId};
use glam::Quat;

use crate::{
    asset::{Ragdoll, StrengthProfile},
    character::{CharacterRagdoll, RagdollBody},
    resolve::ResolvedRagdoll,
    sensing::BodySense,
    shot::Wounds,
};

/// What a node reads of a character's body: its ragdoll id, body and ragdoll asset, and its sense and wounds when it has them.
pub type BodyInput = (
    Query<
        'static,
        'static,
        (
            &'static RagdollId,
            &'static RagdollBody,
            &'static CharacterRagdoll,
            Option<&'static BodySense>,
            Option<&'static Wounds>,
        ),
    >,
    Res<'static, AssetStore<Ragdoll>>,
);

/// A character's body as the nodes of its animation graph see it: borrowed from the [`BodyInput`] they name.
#[derive(Clone, Copy)]
pub struct BodyView<'a> {
    entity: Entity,
    ragdoll_id: RagdollId,
    body: &'a RagdollBody,
    ragdoll: Option<&'a Ragdoll>,
    sense: Option<&'a BodySense>,
    wounds: &'a Wounds,
}

impl<'a> BodyView<'a> {
    /// The body of `entity`, or none when it lacks a `RagdollId` or a `RagdollBody`.
    pub fn read(
        entity: Entity,
        input: &'a SystemInputData<'_, '_, BodyInput>,
    ) -> Option<BodyView<'a>> {
        let (bodies, ragdolls) = input;
        let (id, body, character, sense, wounds) = bodies.get_entity(entity)?;
        Some(Self {
            entity,
            ragdoll_id: *id,
            body,
            ragdoll: ragdolls.get(&character.ragdoll),
            sense,
            wounds: wounds.unwrap_or(Wounds::none()),
        })
    }

    /// The character.
    pub fn entity(self) -> Entity {
        self.entity
    }

    /// The character's ragdoll in the physics world.
    pub fn ragdoll_id(self) -> RagdollId {
        self.ragdoll_id
    }

    /// The ragdoll asset fitted to the character's skeleton.
    pub fn resolved(self) -> &'a ResolvedRagdoll {
        self.body.resolved()
    }

    /// The strength profiles of the character's ragdoll asset, read from the asset store; none while it is not loaded.
    pub fn profiles(self) -> &'a [StrengthProfile] {
        self.ragdoll.map_or(&[], |ragdoll| &ragdoll.profiles)
    }

    /// The profile called `name`.
    pub fn profile(self, name: &str) -> Option<&'a StrengthProfile> {
        self.ragdoll?.profile(name)
    }

    /// The world pose of every part after the last physics step, in part order.
    pub fn pose(self) -> &'a [BodyPose] {
        self.body.simulated_pose()
    }

    /// The world pose the animation asked of every part on the last frame, in part order.
    pub fn animated(self) -> &'a [BodyPose] {
        self.body.animated_pose()
    }

    /// The rotation `part` has relative to its parent part in the animated pose, the target a motor holding it to the animation aims at; identity for the root part.
    pub fn animated_target(self, part: usize) -> Quat {
        let animated = self.body.animated_pose();
        let parent = self
            .resolved()
            .settings()
            .parts
            .get(part)
            .and_then(|settings| settings.parent);
        match (
            parent.and_then(|parent| animated.get(parent)),
            animated.get(part),
        ) {
            (Some(parent), Some(child)) => (parent.rotation.inverse() * child.rotation).normalize(),
            _ => Quat::IDENTITY,
        }
    }

    /// What the body knows about itself, when the character keeps a `BodySense`.
    pub fn sense(self) -> Option<&'a BodySense> {
        self.sense
    }

    /// The share of its strength each part keeps.
    pub fn wounds(self) -> &'a Wounds {
        self.wounds
    }
}
