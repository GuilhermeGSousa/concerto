use concerto_animation::{inertialization::PoseVelocity, pose::Pose};
use concerto_mesh::JointPose;
use glam::{Mat3, Quat, Vec3};

use crate::model::{POSE_VALUES_PER_BONE, ROOT_VALUES};

pub(crate) struct TwoColumns {
    pub(crate) first: Vec3,
    pub(crate) second: Vec3,
}

impl TwoColumns {
    const PARALLEL: f32 = 1.0e-6;

    pub(crate) fn rotation(&self) -> Quat {
        let (Some(x), Some(towards_y)) = (self.first.try_normalize(), self.second.try_normalize())
        else {
            return Quat::IDENTITY;
        };
        let z = x.cross(towards_y);
        if z.length() < Self::PARALLEL {
            return Quat::IDENTITY;
        }
        let z = z.normalize();
        Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z)).normalize()
    }
}

pub(crate) struct DecompressedPose {
    pub(crate) pose: Pose,
    pub(crate) velocity: PoseVelocity,
    pub(crate) root_velocity: Vec3,
    pub(crate) root_angular_velocity: Vec3,
}

impl DecompressedPose {
    pub(crate) fn len_for(bone_count: usize) -> usize {
        POSE_VALUES_PER_BONE * bone_count + ROOT_VALUES
    }

    pub(crate) fn read(values: &[f32], rest: &[JointPose]) -> Option<Self> {
        let bones = rest.len();
        if values.len() != Self::len_for(bones) {
            return None;
        }
        let vector = |at: usize| Vec3::from_slice(&values[at..at + 3]);
        let rotations = 3 * bones;
        let linear = 9 * bones;
        let angular = 12 * bones;
        let root = 15 * bones;
        let joints: Vec<JointPose> = rest
            .iter()
            .enumerate()
            .map(|(bone, rest)| JointPose {
                translation: vector(3 * bone),
                rotation: TwoColumns {
                    first: vector(rotations + 6 * bone),
                    second: vector(rotations + 6 * bone + 3),
                }
                .rotation(),
                scale: rest.scale,
            })
            .collect();
        Some(Self {
            pose: Pose::from_joints(joints),
            velocity: PoseVelocity {
                linear: (0..bones).map(|bone| vector(linear + 3 * bone)).collect(),
                angular: (0..bones).map(|bone| vector(angular + 3 * bone)).collect(),
            },
            root_velocity: vector(root),
            root_angular_velocity: vector(root + 3),
        })
    }
}

#[cfg(test)]
mod tests {
    use glam::{Mat3, Quat, Vec3};

    use super::TwoColumns;

    struct Case {
        name: &'static str,
        first: Vec3,
        second: Vec3,
        expected: Quat,
    }

    #[test]
    fn a_rotation_is_rebuilt_from_two_columns_that_need_not_be_orthonormal() {
        let turn = Quat::from_euler(glam::EulerRot::XYZ, 0.4, -1.1, 2.3);
        let matrix = Mat3::from_quat(turn);
        let cases = [
            Case {
                name: "the columns of a rotation",
                first: matrix.x_axis,
                second: matrix.y_axis,
                expected: turn,
            },
            Case {
                name: "columns of other lengths",
                first: matrix.x_axis * 3.0,
                second: matrix.y_axis * 0.25,
                expected: turn,
            },
            Case {
                name: "a second column that leans on the first",
                first: matrix.x_axis,
                second: matrix.y_axis + matrix.x_axis * 0.7,
                expected: turn,
            },
            Case {
                name: "a first column of zero",
                first: Vec3::ZERO,
                second: matrix.y_axis,
                expected: Quat::IDENTITY,
            },
            Case {
                name: "parallel columns",
                first: matrix.x_axis,
                second: matrix.x_axis * -2.0,
                expected: Quat::IDENTITY,
            },
            Case {
                name: "a column that is not a number",
                first: Vec3::NAN,
                second: matrix.y_axis,
                expected: Quat::IDENTITY,
            },
        ];
        for case in cases {
            let rotation = TwoColumns {
                first: case.first,
                second: case.second,
            }
            .rotation();

            assert!(rotation.is_normalized(), "{}: {rotation:?}", case.name);
            assert!(
                rotation.angle_between(case.expected) < 1e-4,
                "{}: {rotation:?} for {:?}",
                case.name,
                case.expected
            );
        }
    }
}
