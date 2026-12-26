use concerto_ecs::{
    reflect::{ReflectComponent, ReflectSceneComponent},
    Component,
};
use concerto_foundation::{
    math::{spring_damper::halflife_to_damping, Spring},
    transform::Transform,
};
use concerto_reflect::{Reflect, ReflectDefault};
use glam::{Quat, Vec3};

use crate::node::MotionMatchingTrajectory;

const DEFAULT_HALFLIFE: f32 = 0.27;
const DEFAULT_SAMPLE_DT: f32 = 1.0 / 3.0;
const DEFAULT_SAMPLE_COUNT: usize = 3;

/// The world velocity and facing a character should reach, set by other systems.
#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq)]
#[reflect(Component, Default)]
pub struct DesiredMotion {
    /// The world-space velocity to reach, in metres per second.
    pub velocity: Vec3,
    /// The world-space facing to reach.
    pub rotation: Quat,
}

impl Default for DesiredMotion {
    fn default() -> Self {
        Self {
            velocity: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }
}

/// A predicted position, velocity and facing at a fixed time ahead.
#[derive(Reflect, Clone, Copy, Debug, PartialEq)]
#[reflect(Default)]
pub struct TrajectorySample {
    /// The predicted position, in world space.
    pub position: Vec3,
    /// The predicted velocity, in metres per second.
    pub velocity: Vec3,
    /// The predicted facing.
    pub rotation: Quat,
}

impl Default for TrajectorySample {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            velocity: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }
}

fn frequency(halflife: f32) -> f32 {
    halflife_to_damping(halflife) / 2.0
}

#[derive(Clone, Copy)]
struct Halflives {
    velocity: f32,
    rotation: f32,
}

#[derive(Clone, Copy)]
struct Sampling {
    dt: f32,
    count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MotionSprings {
    pub(crate) velocity: Spring<Vec3>,
    pub(crate) facing: Spring<Quat>,
}

impl Default for MotionSprings {
    fn default() -> Self {
        let angular_frequency = frequency(DEFAULT_HALFLIFE);
        Self {
            velocity: Spring::critically_damped(Vec3::ZERO, angular_frequency),
            facing: Spring::critically_damped(Quat::IDENTITY, angular_frequency),
        }
    }
}

impl MotionSprings {
    fn restart(&mut self, velocity: Vec3, facing: Quat) {
        self.velocity.reset_to(velocity);
        self.facing.reset_to(facing);
    }

    fn advance(&mut self, halflives: Halflives, desired: &DesiredMotion, dt: f32) -> Vec3 {
        self.velocity.angular_frequency = frequency(halflives.velocity);
        self.facing.angular_frequency = frequency(halflives.rotation);
        let target = desired.velocity.with_y(0.0);
        let travelled = self.velocity.integral(target, dt);
        self.velocity.update(target, dt);
        self.facing.update(desired.rotation, dt);
        travelled
    }

    fn predict(
        &self,
        halflives: Halflives,
        sampling: Sampling,
        mut position: Vec3,
        desired: &DesiredMotion,
        samples: &mut Vec<TrajectorySample>,
    ) {
        let mut springs = *self;
        samples.clear();
        for _ in 0..sampling.count {
            position += springs.advance(halflives, desired, sampling.dt);
            samples.push(TrajectorySample {
                position,
                velocity: springs.velocity.value,
                rotation: springs.facing.value,
            });
        }
    }
}

/// The spring simulation of a character, stepped on the fixed timestep and sampled ahead for motion matching.
///
/// Its tuning is public and its state is private, read through
/// [`interpolated_facing`](Self::interpolated_facing).
#[derive(Component, Reflect, Clone, Debug, PartialEq)]
#[reflect(Component, Default)]
#[require(DesiredMotion)]
pub struct CharacterSimulation {
    /// The halflife, in seconds, the velocity springs toward the desired one with.
    pub velocity_halflife: f32,
    /// The halflife, in seconds, the facing springs toward the desired one with.
    pub rotation_halflife: f32,
    /// The time between trajectory samples, in seconds.
    pub sample_dt: f32,
    /// The number of trajectory samples predicted ahead.
    pub sample_count: usize,
    /// The speed, in metres per second, the capsule's pull toward the character is capped at
    /// unless the spring already moves faster.
    pub max_pull_speed: f32,
    #[reflect(skip)]
    pub(crate) springs: MotionSprings,
    #[reflect(skip)]
    pub(crate) pull: Vec3,
    #[reflect(skip)]
    pub(crate) previous_facing: Quat,
}

impl Default for CharacterSimulation {
    fn default() -> Self {
        Self {
            velocity_halflife: DEFAULT_HALFLIFE,
            rotation_halflife: DEFAULT_HALFLIFE,
            sample_dt: DEFAULT_SAMPLE_DT,
            sample_count: DEFAULT_SAMPLE_COUNT,
            max_pull_speed: 8.0,
            springs: MotionSprings::default(),
            pull: Vec3::ZERO,
            previous_facing: Quat::IDENTITY,
        }
    }
}

impl CharacterSimulation {
    /// Restarts the springs moving at `velocity` and facing `facing`, with nothing left to pull.
    pub fn restart(&mut self, velocity: Vec3, facing: Quat) {
        self.springs.restart(velocity, facing);
        self.previous_facing = facing;
        self.pull = Vec3::ZERO;
    }

    pub(crate) fn hold_facing(&mut self, facing: Quat) {
        self.springs.facing.reset_to(facing);
        self.previous_facing = facing;
    }

    fn halflives(&self) -> Halflives {
        Halflives {
            velocity: self.velocity_halflife,
            rotation: self.rotation_halflife,
        }
    }

    /// The facing `alpha` of the way from the last fixed step to the current one.
    pub fn interpolated_facing(&self, alpha: f32) -> Quat {
        self.previous_facing.slerp(self.springs.facing.value, alpha)
    }

    /// Advances the springs `dt` towards `desired` and returns the horizontal velocity the body should move at.
    pub(crate) fn advance(&mut self, desired: &DesiredMotion, dt: f32) -> Vec3 {
        self.springs.advance(self.halflives(), desired, dt);
        self.springs.velocity.value
    }

    /// The samples `sample_dt * (i + 1)` ahead of a body at `position` while `desired` is held constant.
    pub(crate) fn predict(&self, position: Vec3, desired: &DesiredMotion) -> Vec<TrajectorySample> {
        let sampling = Sampling {
            dt: self.sample_dt,
            count: self.sample_count,
        };
        let mut samples = Vec::with_capacity(self.sample_count);
        self.springs
            .predict(self.halflives(), sampling, position, desired, &mut samples);
        samples
    }
}

/// A character's predicted trajectory, held on the character itself.
///
/// A character with an animation graph has its trajectory published on its player's blackboard;
/// this is where one with no graph holds it.
/// [`move_kinematic_characters`](crate::systems::move_kinematic_characters) rewrites it each
/// `Update` for an entity with a [`KinematicSimulation`]. A game that steers its characters itself
/// leaves that component out and writes the trajectory from its own code.
#[derive(Component, Reflect, Clone, Debug, Default, PartialEq)]
#[reflect(Component, Default)]
pub struct PredictedTrajectory {
    /// The character's position and facing, and the samples predicted ahead of them, in world
    /// space.
    pub trajectory: MotionMatchingTrajectory,
}

/// The spring simulation of a character with no physics body, such as one of a crowd.
///
/// Each `Update`, [`move_kinematic_characters`](crate::systems::move_kinematic_characters) moves
/// the entity's [`Transform`] along the ground by the velocity spring, turns it to the facing
/// spring, and writes the path it predicts to the entity's [`PredictedTrajectory`]. There is no
/// body, no collision and no fixed step: collisions and navigation are the game's, and the height
/// is whatever the [`Transform`] holds. The [`Transform`] is read as a world placement, so the
/// entity is expected to have no parent.
///
/// Its tuning is public and its state is private. It starts at rest facing [`Quat::IDENTITY`],
/// whatever rotation the [`Transform`] holds; [`restart`](Self::restart) starts it otherwise.
/// `sample_dt` and `sample_count` must match whatever reads the trajectory.
#[derive(Component, Reflect, Clone, Debug, PartialEq)]
#[reflect(Component, Default, SceneComponent)]
#[require(DesiredMotion, Transform, PredictedTrajectory)]
pub struct KinematicSimulation {
    /// The halflife, in seconds, the velocity springs toward the desired one with.
    pub velocity_halflife: f32,
    /// The halflife, in seconds, the facing springs toward the desired one with.
    pub rotation_halflife: f32,
    /// The time between trajectory samples, in seconds.
    pub sample_dt: f32,
    /// The number of trajectory samples predicted ahead.
    pub sample_count: usize,
    #[reflect(skip)]
    springs: MotionSprings,
}

impl Default for KinematicSimulation {
    fn default() -> Self {
        Self::new()
    }
}

impl KinematicSimulation {
    /// A simulation at rest facing [`Quat::IDENTITY`], with halflives of 0.27 s and three samples
    /// a third of a second apart.
    pub fn new() -> Self {
        Self {
            velocity_halflife: DEFAULT_HALFLIFE,
            rotation_halflife: DEFAULT_HALFLIFE,
            sample_dt: DEFAULT_SAMPLE_DT,
            sample_count: DEFAULT_SAMPLE_COUNT,
            springs: MotionSprings::default(),
        }
    }

    /// Sets the halflife, in seconds, the velocity springs toward the desired one with.
    pub fn with_velocity_halflife(mut self, velocity_halflife: f32) -> Self {
        self.velocity_halflife = velocity_halflife;
        self
    }

    /// Sets the halflife, in seconds, the facing springs toward the desired one with.
    pub fn with_rotation_halflife(mut self, rotation_halflife: f32) -> Self {
        self.rotation_halflife = rotation_halflife;
        self
    }

    /// Sets the time between trajectory samples, in seconds.
    pub fn with_sample_dt(mut self, sample_dt: f32) -> Self {
        self.sample_dt = sample_dt;
        self
    }

    /// Sets the number of trajectory samples predicted ahead.
    pub fn with_sample_count(mut self, sample_count: usize) -> Self {
        self.sample_count = sample_count;
        self
    }

    /// Restarts the springs moving at `velocity` along the ground and facing `facing`.
    ///
    /// The vertical part of `velocity` is dropped. The entity turns to `facing` on the next
    /// `Update`.
    pub fn restart(&mut self, velocity: Vec3, facing: Quat) {
        self.springs.restart(velocity.with_y(0.0), facing);
    }

    pub(crate) fn step(
        &mut self,
        desired: &DesiredMotion,
        dt: f32,
        transform: &mut Transform,
        trajectory: &mut MotionMatchingTrajectory,
    ) {
        let halflives = Halflives {
            velocity: self.velocity_halflife,
            rotation: self.rotation_halflife,
        };
        let sampling = Sampling {
            dt: self.sample_dt,
            count: self.sample_count,
        };
        transform.translation += self.springs.advance(halflives, desired, dt);
        transform.rotation = self.springs.facing.value;
        trajectory.translation = transform.translation;
        trajectory.rotation = transform.rotation;
        self.springs.predict(
            halflives,
            sampling,
            transform.translation,
            desired,
            &mut trajectory.samples,
        );
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const EPS: f32 = 1.0e-3;

    fn horizontal(range: f32) -> impl Strategy<Value = Vec3> {
        (-range..range, -range..range).prop_map(|(x, z)| Vec3::new(x, 0.0, z))
    }

    proptest! {
        #[test]
        fn the_prediction_is_where_the_simulation_goes_while_the_desired_motion_holds(
            velocity in horizontal(2.0),
            acceleration in horizontal(1.0),
            facing in -3.0f32..3.0,
            spin in -1.0f32..1.0,
            desired_velocity in horizontal(5.0),
            climb in -9.0f32..9.0,
            turn in -2.5f32..2.5,
            start in prop::array::uniform3(-5.0f32..5.0),
            halflives in prop::array::uniform2(0.05f32..1.0),
            sample_dt in 0.1f32..0.5,
            sample_count in 1usize..5,
        ) {
            const STEPS: usize = 300;
            let mut simulation = CharacterSimulation {
                velocity_halflife: halflives[0],
                rotation_halflife: halflives[1],
                sample_dt,
                sample_count,
                ..CharacterSimulation::default()
            };
            simulation.springs.velocity.value = velocity;
            simulation.springs.velocity.velocity = acceleration;
            simulation.springs.facing.value = Quat::from_rotation_y(facing);
            simulation.springs.facing.velocity = Vec3::new(0.0, spin, 0.0);
            let desired = DesiredMotion {
                velocity: desired_velocity.with_y(climb),
                rotation: Quat::from_rotation_y(facing + turn),
            };
            let start = Vec3::from_array(start);

            let samples = simulation.predict(start, &desired);

            prop_assert_eq!(samples.len(), sample_count);
            let dt = sample_dt / STEPS as f32;
            let mut position = start;
            let mut velocity = simulation.springs.velocity.value;
            for sample in &samples {
                for _ in 0..STEPS {
                    let next = simulation.advance(&desired, dt);
                    position += (velocity + next) * 0.5 * dt;
                    velocity = next;
                }
                prop_assert!(
                    (sample.position - position).length() < EPS,
                    "{:?} vs {position:?}",
                    sample.position
                );
                prop_assert!((sample.position.y - start.y).abs() < EPS);
                prop_assert!((sample.velocity - velocity).length() < EPS);
                prop_assert!(sample.velocity.y.abs() < EPS);
                let facing = if sample.rotation.dot(simulation.springs.facing.value) < 0.0 {
                    -simulation.springs.facing.value
                } else {
                    simulation.springs.facing.value
                };
                prop_assert!(
                    sample.rotation.abs_diff_eq(facing, EPS),
                    "{:?} vs {facing:?}",
                    sample.rotation
                );
            }
        }
    }

    #[test]
    fn a_spring_covers_forty_percent_of_the_way_in_one_halflife() {
        for halflife in [CharacterSimulation::default().velocity_halflife, 0.54] {
            let mut simulation = CharacterSimulation {
                velocity_halflife: halflife,
                rotation_halflife: halflife,
                ..CharacterSimulation::default()
            };
            let desired = DesiredMotion {
                velocity: Vec3::X,
                rotation: Quat::from_rotation_y(1.0),
            };

            let velocity = simulation.advance(&desired, halflife);

            assert!(
                (velocity.x - 0.4034).abs() < EPS,
                "{halflife}: {velocity:?}"
            );
            let rotated = Quat::from_rotation_y(0.4034);
            assert!(
                simulation.springs.facing.value.abs_diff_eq(rotated, EPS),
                "{halflife}"
            );
        }
    }
}
