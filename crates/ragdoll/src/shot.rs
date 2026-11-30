use concerto_reflect::{Reflect, ReflectDefault};
use serde::{Deserialize, Serialize};

use crate::{
    asset::{PartStrength, Segment},
    node::balance::{ClaimsOut, PartCommand},
    resolve::ResolvedRagdoll,
};

/// How a gunshot reaction plays out: the muscles at a wound go slack the moment it is struck and come back over `recover` seconds.
///
/// The legs and the pelvis are balance's, so a wound there slackens nothing and
/// the bullet's impulse alone moves them.
#[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default)]
pub struct ShotSettings {
    /// The stiffness of the muscles at a wound at full strength, in N·m/rad.
    pub stiffness: f32,
    /// The most torque one of them applies at full strength, in N·m.
    pub torque: f32,
    /// The share of their strength the muscles at and beside a wound keep the moment it is struck, from 0 to 1.
    pub slack: f32,
    /// The seconds over which they come back from `slack`, handing the wounded parts back to balance and the profile.
    pub recover: f32,
}

impl Default for ShotSettings {
    fn default() -> Self {
        Self {
            stiffness: 400.0,
            torque: 120.0,
            slack: 0.3,
            recover: 1.0,
        }
    }
}

impl ShotSettings {
    /// Sets `stiffness` and `torque`.
    pub fn with_muscles(mut self, stiffness: f32, torque: f32) -> Self {
        self.stiffness = stiffness;
        self.torque = torque;
        self
    }

    /// Sets `slack`.
    pub fn with_slack(mut self, slack: f32) -> Self {
        self.slack = slack;
        self
    }

    /// Sets `recover`.
    pub fn with_recover(mut self, recover: f32) -> Self {
        self.recover = recover;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Wound {
    part: usize,
    age: f32,
}

impl Wound {
    pub(crate) fn struck(part: usize) -> Self {
        Self { part, age: 0.0 }
    }

    fn left(self, settings: &ShotSettings) -> f32 {
        if settings.recover > 0.0 {
            (1.0 - self.age / settings.recover).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

fn is_leg(segment: Segment) -> bool {
    matches!(segment, Segment::Thigh | Segment::Shin | Segment::Foot)
}

fn joined(resolved: &ResolvedRagdoll, a: usize, b: usize) -> bool {
    let parts = &resolved.settings().parts;
    parts[a].parent == Some(b) || parts[b].parent == Some(a)
}

pub(crate) struct ShotController<'a> {
    pub(crate) settings: &'a ShotSettings,
    pub(crate) wounds: &'a mut Vec<Wound>,
}

impl ShotController<'_> {
    pub(crate) fn step(&mut self, resolved: &ResolvedRagdoll, dt: f32, claims: &mut ClaimsOut) {
        let settings = self.settings;
        let count = resolved.part_count();
        claims.reset(count);
        for wound in self.wounds.iter_mut() {
            wound.age += dt;
        }
        self.wounds
            .retain(|wound| wound.part < count && wound.left(settings) > 0.0);

        let pelvis = resolved.landmarks().pelvis;
        let mut slackness = vec![0.0_f32; count];
        for wound in self.wounds.iter() {
            let left = wound.left(settings);
            for (part, slack) in slackness.iter_mut().enumerate() {
                let near = part == wound.part || joined(resolved, part, wound.part);
                if near && !is_leg(resolved.segment(part)) && Some(part) != pelvis {
                    *slack = slack.max(left);
                }
            }
        }

        let slack = settings.slack.clamp(0.0, 1.0);
        let muscle = PartCommand::held(PartStrength::Powered {
            stiffness: settings.stiffness * slack,
            damping: settings.stiffness * slack * 0.1,
            torque_limit: settings.torque * slack,
        });
        for (part, weight) in slackness.into_iter().enumerate() {
            if weight > 0.0 {
                claims.claim(part, weight, muscle);
            }
        }
    }
}
