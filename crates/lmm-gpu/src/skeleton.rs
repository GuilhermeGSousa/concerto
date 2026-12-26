use concerto_ecs::{
    reflect::{ReflectComponent, ReflectSceneComponent},
    Component,
};
use concerto_foundation::{assets::handle::AssetHandle, transform::Transform};
use concerto_lmm::{LearnedMotionMatchingNode, LearnedMotionModel};
use concerto_mesh::Mesh;
use concerto_motion_matching::SearchSettings;
use concerto_reflect::{Reflect, ReflectDefault};
use concerto_render::{
    assets::material::StandardMaterial, components::render_entity::SyncWithRenderWorld,
};

use crate::{input::GpuSkeletonInput, status::GpuSkeletonStatus};

/// One skinned mesh a [`GpuSkeleton`] wears, and the material it is drawn with.
#[derive(Reflect, Clone, Debug, Default, PartialEq)]
#[reflect(Default)]
pub struct GpuMeshPart {
    /// The mesh, skinned to the skeleton of the character's model, bone for bone.
    pub mesh: AssetHandle<Mesh>,
    /// The material the mesh is drawn with, which must be opaque.
    pub material: AssetHandle<StandardMaterial>,
}

/// A character that plays a [`LearnedMotionModel`] on the GPU, with no animation graph and no
/// bone entities.
///
/// It is one entity. Its [`parts`](Self::parts) are the skinned meshes it wears, each skinned to
/// the skeleton of the model, bone for bone, and it is drawn where its [`Transform`] puts it. The
/// entity carries no mesh or material component of its own.
///
/// The fields after `parts` mean what they do on a [`LearnedMotionMatchingNode`] and start at
/// the same values. A search reads the entity's
/// [`PredictedTrajectory`](concerto_motion_matching::PredictedTrajectory) when it has one, and
/// the character's own features when it has none.
///
/// Whether the character can play, and why not, is in the [`GpuSkeletonStatus`] it comes with.
#[derive(Component, Reflect, Clone, Debug, PartialEq)]
#[reflect(Component, Default, SceneComponent)]
#[require(Transform, SyncWithRenderWorld, GpuSkeletonStatus, GpuSkeletonInput)]
pub struct GpuSkeleton {
    /// The model to play; the character waits until it is loaded.
    pub model: AssetHandle<LearnedMotionModel>,
    /// The skinned meshes the character wears.
    pub parts: Vec<GpuMeshPart>,
    /// The time between searches, in seconds; also the least time between two forced searches.
    pub search_period: f32,
    /// The change of the desired velocity, in metres per second squared, whose settling forces a
    /// search: one runs when it falls below this after being at or above it.
    pub velocity_change_threshold: f32,
    /// The angular speed of the desired facing, in radians per second, whose settling forces a
    /// search, as [`Self::velocity_change_threshold`] does.
    pub rotation_change_threshold: f32,
    /// The squared distance, in normalised feature space, that a projection must be from the
    /// character's features for the character to jump to it; one at or below it is ignored.
    pub same_state_tolerance: f32,
    /// The halflife, in seconds, of the inertialization that hides each jump.
    pub blend_halflife: f32,
    /// How many times faster than trained the model plays; a rate that is negative or not finite
    /// plays at 0.
    pub play_rate: f32,
}

impl Default for GpuSkeleton {
    fn default() -> Self {
        let node = LearnedMotionMatchingNode::default();
        Self {
            model: AssetHandle::default(),
            parts: Vec::new(),
            search_period: node.search_period,
            velocity_change_threshold: node.velocity_change_threshold,
            rotation_change_threshold: node.rotation_change_threshold,
            same_state_tolerance: node.same_state_tolerance,
            blend_halflife: node.blend_halflife,
            play_rate: node.play_rate,
        }
    }
}

impl GpuSkeleton {
    /// A character that plays `model` with the default search settings and wears nothing yet.
    pub fn new(model: AssetHandle<LearnedMotionModel>) -> Self {
        Self {
            model,
            ..Default::default()
        }
    }

    /// Adds a part: `mesh`, drawn with `material`.
    pub fn with_part(
        mut self,
        mesh: AssetHandle<Mesh>,
        material: AssetHandle<StandardMaterial>,
    ) -> Self {
        self.parts.push(GpuMeshPart { mesh, material });
        self
    }

    /// Sets the time between searches, in seconds.
    pub fn with_search_period(mut self, search_period: f32) -> Self {
        self.search_period = search_period;
        self
    }

    /// Sets the change of the desired velocity, in metres per second squared, whose settling
    /// forces a search.
    pub fn with_velocity_change_threshold(mut self, velocity_change_threshold: f32) -> Self {
        self.velocity_change_threshold = velocity_change_threshold;
        self
    }

    /// Sets the angular speed of the desired facing, in radians per second, whose settling forces
    /// a search.
    pub fn with_rotation_change_threshold(mut self, rotation_change_threshold: f32) -> Self {
        self.rotation_change_threshold = rotation_change_threshold;
        self
    }

    /// Sets the squared distance a projection must be from the character's features to jump to
    /// it.
    pub fn with_same_state_tolerance(mut self, same_state_tolerance: f32) -> Self {
        self.same_state_tolerance = same_state_tolerance;
        self
    }

    /// Sets the halflife, in seconds, of the inertialization that hides each jump.
    pub fn with_blend_halflife(mut self, blend_halflife: f32) -> Self {
        self.blend_halflife = blend_halflife;
        self
    }

    /// Sets how many times faster than trained the model plays.
    pub fn with_play_rate(mut self, play_rate: f32) -> Self {
        self.play_rate = play_rate;
        self
    }

    pub(crate) fn search_settings(&self) -> SearchSettings {
        SearchSettings {
            search_period: self.search_period,
            velocity_change_threshold: self.velocity_change_threshold,
            rotation_change_threshold: self.rotation_change_threshold,
        }
    }

    pub(crate) fn effective_play_rate(&self) -> f32 {
        if self.play_rate.is_finite() && self.play_rate > 0.0 {
            self.play_rate
        } else {
            0.0
        }
    }
}
