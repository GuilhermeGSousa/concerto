use std::f32::consts::FRAC_PI_2;

use concerto_animation::clip::{AnimationChanelOutput, AnimationChannel, AnimationClip};
use concerto_mesh::{JointPose, Skeleton};
use concerto_motion_matching::bake::{model_pose, model_velocities, sample_pose};
use concerto_motion_matching::{
    BoneDirections, BonePositions, BoneVelocities, FeatureChannelData, FeatureQuery, JointAxis,
    MotionDatabase, MotionEntry, PoseSample, SimulationBoneSettings, SimulationFacing,
};
use glam::{Mat4, Quat, Vec3};
use proptest::prelude::*;
use uuid::Uuid;

pub(crate) const LYING_RATE: f32 = 30.0;

pub(crate) const LYING_HEADING: f32 = 0.7;

const BONES: [&str; 3] = ["Head", "LeftHand", "RightFoot"];

fn hips_rest() -> Quat {
    Quat::from_xyzw(0.5, 0.5, 0.5, 0.5)
}

fn below_hips(model_offset: Vec3) -> JointPose {
    JointPose {
        translation: hips_rest().inverse() * model_offset,
        ..JointPose::IDENTITY
    }
}

pub(crate) fn lying_skeleton() -> Skeleton {
    Skeleton::new(
        vec![Mat4::IDENTITY; 5],
        vec![None, Some(0), Some(1), Some(1), Some(1)],
        vec![
            "Root".into(),
            "Hips".into(),
            "Head".into(),
            "LeftHand".into(),
            "RightFoot".into(),
        ],
        vec![
            JointPose::IDENTITY,
            JointPose {
                translation: Vec3::new(0.0, 0.9, 0.0),
                rotation: hips_rest(),
                ..JointPose::IDENTITY
            },
            below_hips(Vec3::new(0.0, 0.6, 0.05)),
            below_hips(Vec3::new(0.45, 0.3, 0.1)),
            below_hips(Vec3::new(-0.1, -0.85, 0.05)),
        ],
        (1..=5).map(Uuid::from_u128).collect(),
    )
    .unwrap()
}

pub(crate) fn tall_lying_skeleton() -> Skeleton {
    let short = lying_skeleton();
    Skeleton::new(
        short.inverse_bindposes.to_vec(),
        short.parents.to_vec(),
        short.names.to_vec(),
        short
            .rest_pose
            .iter()
            .map(|joint| JointPose {
                translation: joint.translation * 1.2,
                ..joint.clone()
            })
            .collect(),
        (11..=15).map(Uuid::from_u128).collect(),
    )
    .unwrap()
}

pub(crate) fn lying_clip() -> AnimationClip {
    let lies = [
        Quat::from_rotation_x(-FRAC_PI_2),
        Quat::IDENTITY,
        Quat::from_rotation_z(FRAC_PI_2),
        Quat::IDENTITY,
        Quat::from_rotation_z(-FRAC_PI_2),
        Quat::IDENTITY,
        Quat::from_rotation_x(FRAC_PI_2),
    ];
    let times: Vec<f32> = (0..lies.len()).map(|key| key as f32 * 0.5).collect();
    let heading = Quat::from_rotation_y(LYING_HEADING);
    let mut clip = AnimationClip::default();
    clip.add_channel(
        Uuid::from_u128(1),
        AnimationChannel::new(
            vec![0.0, 3.0],
            AnimationChanelOutput::Translation(vec![Vec3::ZERO, Vec3::new(1.0, 0.0, 2.0)]),
        ),
    );
    clip.add_channel(
        Uuid::from_u128(2),
        AnimationChannel::new(
            vec![0.0, 1.0, 1.5, 2.0, 2.5, 3.0],
            AnimationChanelOutput::Translation(
                [0.25, 0.25, 0.9, 0.9, 0.25, 0.25]
                    .map(|height| Vec3::new(0.0, height, 0.0))
                    .to_vec(),
            ),
        ),
    );
    clip.add_channel(
        Uuid::from_u128(2),
        AnimationChannel::new(
            times,
            AnimationChanelOutput::Rotation(
                lies.iter()
                    .map(|lie| heading * *lie * hips_rest())
                    .collect(),
            ),
        ),
    );
    clip
}

pub(crate) fn lying_database() -> MotionDatabase {
    let bones = || BONES.iter().map(|bone| (*bone).into()).collect::<Vec<_>>();
    let definition = MotionDatabase {
        entries: vec![MotionEntry::default()],
        rate: LYING_RATE,
        speed: 1.0,
        simulation: SimulationBoneSettings {
            position_joint: "Hips".into(),
            facing_joint: "Hips".into(),
            facing: SimulationFacing::AcrossHips,
            position_window: 1,
            facing_window: 1,
        },
        channels: vec![
            FeatureChannelData::live(BonePositions {
                bones: bones(),
                weight: 1.0,
            }),
            FeatureChannelData::live(BoneVelocities {
                bones: bones(),
                weight: 1.0,
            }),
            FeatureChannelData::live(BoneDirections {
                bones: vec!["Hips".into()],
                axis: JointAxis::Y,
                weight: 2.0,
            }),
        ],
        ..Default::default()
    };
    let baked = definition
        .bake(&lying_skeleton(), &[&lying_clip()])
        .unwrap();
    definition.with_baked(baked)
}

proptest! {
    #[test]
    fn a_query_from_a_frames_pose_is_that_frames_features_and_simulation_bone(
        frame in any::<prop::sample::Index>(),
    ) {
        let skeleton = lying_skeleton();
        let clip = lying_clip();
        let database = lying_database();
        let frame = frame.index(database.frame_count().unwrap());
        let (_, time) = database.clip_time(frame).unwrap();
        let models: Vec<_> = (0..database.frame_count().unwrap())
            .map(|frame| {
                let time = database.clip_time(frame).unwrap().1;
                model_pose(&skeleton, &sample_pose(&skeleton, &clip, time))
            })
            .collect();
        let velocities = model_velocities(&models, LYING_RATE);
        let local_pose = sample_pose(&skeleton, &clip, time);

        let query = FeatureQuery::new(&database)
            .unwrap()
            .from_pose(
                &database,
                &skeleton,
                &PoseSample {
                    local_pose: &local_pose,
                    model_velocities: &velocities[frame],
                },
            )
            .unwrap();

        let baked = database.normalised_features(frame).unwrap();
        prop_assert_eq!(query.features.len(), baked.len());
        for (index, (online, offline)) in query.features.iter().zip(&baked).enumerate() {
            prop_assert!(
                (online - offline).abs() < 1e-4,
                "frame {} feature {}: {} vs {}", frame, index, online, offline
            );
        }
        let bone = database.simulation_bone(frame).unwrap();
        prop_assert!(
            query.simulation.translation.distance(bone.translation) < 1e-4,
            "frame {}: {:?} vs {:?}", frame, query.simulation.translation, bone.translation
        );
        prop_assert!(
            query.simulation.rotation.angle_between(bone.rotation) < 1e-3,
            "frame {}: {:?} vs {:?}", frame, query.simulation.rotation, bone.rotation
        );
        let heading = Quat::from_rotation_y(LYING_HEADING);
        prop_assert!(
            query.simulation.rotation.angle_between(heading) < 1e-3,
            "frame {} heads {:?}", frame, query.simulation.rotation * Vec3::Z
        );
    }
}
