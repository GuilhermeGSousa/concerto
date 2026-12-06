use concerto_asset_format::Tagged;
use concerto_ecs::{
    component::scene::SceneEntityRef,
    reflect::{ReflectComponent, ReflectSceneComponent},
    Component, Entity,
};
use concerto_foundation::assets::{handle::AssetHandle, Asset, AssetId, LoadableAsset};
use concerto_name::Name;
use concerto_reflect::{
    FromType, JsonLeaf, Reflect, ReflectDefault, ReflectInternal, ReflectJson, TypeData,
};
use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fmt, ops::Deref};
use uuid::Uuid;

/// Translation, rotation and scale of one bone relative to its parent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointPose {
    /// The offset from the parent bone, in the parent's space.
    pub translation: Vec3,
    /// The rotation relative to the parent bone.
    pub rotation: Quat,
    /// The scale on each axis relative to the parent bone.
    pub scale: Vec3,
}

impl JointPose {
    /// The pose that leaves the bone where its parent is: no offset, rotation or scale.
    pub const IDENTITY: JointPose = JointPose {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    /// The matrix that applies scale, then rotation, then translation.
    pub fn to_mat4(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

/// Why a skeleton could not be built or evaluated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkeletonError {
    /// A per-bone slice has a different length from `inverse_bindposes`.
    LengthMismatch {
        /// The name of the slice.
        field: &'static str,
        /// The number of inverse bind poses.
        expected: usize,
        /// The slice's length.
        actual: usize,
    },
    /// A bone's parent does not come before it.
    ParentNotBefore {
        /// The index of the bone.
        bone: usize,
        /// The index of its parent.
        parent: usize,
    },
    /// A pose does not have one joint per bone.
    PoseLength {
        /// The number of bones.
        expected: usize,
        /// The number of joints in the pose.
        actual: usize,
    },
}

impl fmt::Display for SkeletonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkeletonError::LengthMismatch {
                field,
                expected,
                actual,
            } => write!(
                f,
                "skeleton field `{field}` has {actual} entries, expected {expected}"
            ),
            SkeletonError::ParentNotBefore { bone, parent } => write!(
                f,
                "bone {bone} has parent {parent}, which does not come before it"
            ),
            SkeletonError::PoseLength { expected, actual } => {
                write!(f, "pose has {actual} joints, skeleton has {expected} bones")
            }
        }
    }
}

impl std::error::Error for SkeletonError {}

/// The name of a bone of a [`Skeleton`].
///
/// It is stored as a reflected leaf, so an editor can offer the skeleton's bones.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(opaque, Default, Json)]
pub struct JointName(pub Name);

impl Deref for JointName {
    type Target = str;

    fn deref(&self) -> &str {
        self.0.as_str()
    }
}

impl From<&str> for JointName {
    fn from(name: &str) -> Self {
        Self(Name::new(name))
    }
}

impl JsonLeaf for JointName {
    fn to_json(&self) -> Value {
        self.0.to_json()
    }

    fn from_json(value: &Value) -> Result<Self, String> {
        Name::from_json(value).map(Self)
    }
}

/// Bone hierarchy, names, rest pose and bind data.
///
/// Every slice has one entry per bone, and each bone's parent comes before it.
#[derive(Asset, Tagged)]
pub struct Skeleton {
    /// The matrix from mesh space to each bone's space in the bind pose.
    pub inverse_bindposes: Box<[Mat4]>,
    /// The index of each bone's parent, `None` for a root.
    pub parents: Box<[Option<u16>]>,
    /// Each bone's name.
    pub names: Box<[Name]>,
    /// Each bone's pose relative to its parent when nothing animates it.
    pub rest_pose: Box<[JointPose]>,
    /// The stable id of each bone's scene node, which animation clips target.
    pub bone_ids: Box<[Uuid]>,
}

impl Skeleton {
    /// Builds a skeleton, checking that the slices agree in length and that each parent precedes its child.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::LengthMismatch`] when a slice's length differs from
    /// `inverse_bindposes`, and [`SkeletonError::ParentNotBefore`] when a parent
    /// does not precede its child.
    pub fn new(
        inverse_bindposes: Vec<Mat4>,
        parents: Vec<Option<u16>>,
        names: Vec<Name>,
        rest_pose: Vec<JointPose>,
        bone_ids: Vec<Uuid>,
    ) -> Result<Skeleton, SkeletonError> {
        let skeleton = Skeleton {
            inverse_bindposes: inverse_bindposes.into_boxed_slice(),
            parents: parents.into_boxed_slice(),
            names: names.into_boxed_slice(),
            rest_pose: rest_pose.into_boxed_slice(),
            bone_ids: bone_ids.into_boxed_slice(),
        };
        skeleton.validate()?;
        Ok(skeleton)
    }

    /// Checks that every slice has one entry per inverse bind pose and that each parent precedes its child.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::LengthMismatch`] for the first slice of another
    /// length, and [`SkeletonError::ParentNotBefore`] for the first parent that
    /// does not precede its child.
    pub fn validate(&self) -> Result<(), SkeletonError> {
        let expected = self.inverse_bindposes.len();
        for (field, actual) in [
            ("parents", self.parents.len()),
            ("names", self.names.len()),
            ("rest_pose", self.rest_pose.len()),
            ("bone_ids", self.bone_ids.len()),
        ] {
            if actual != expected {
                return Err(SkeletonError::LengthMismatch {
                    field,
                    expected,
                    actual,
                });
            }
        }
        for (bone, parent) in self.parents.iter().enumerate() {
            if let Some(parent) = parent {
                if usize::from(*parent) >= bone {
                    return Err(SkeletonError::ParentNotBefore {
                        bone,
                        parent: usize::from(*parent),
                    });
                }
            }
        }
        Ok(())
    }

    /// Returns the number of bones.
    pub fn bone_count(&self) -> usize {
        self.inverse_bindposes.len()
    }

    /// The index of the first bone with this name.
    pub fn bone_index(&self, name: Name) -> Option<usize> {
        self.names.iter().position(|bone| *bone == name)
    }

    /// The global transform of every bone for the given local poses.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::PoseLength`] when `local` does not hold one pose per bone.
    ///
    /// # Panics
    ///
    /// Panics when a parent does not precede its child, which [`Self::validate`] rejects.
    pub fn forward_kinematics(&self, local: &[JointPose]) -> Result<Vec<Mat4>, SkeletonError> {
        if local.len() != self.bone_count() {
            return Err(SkeletonError::PoseLength {
                expected: self.bone_count(),
                actual: local.len(),
            });
        }
        let mut global: Vec<Mat4> = Vec::with_capacity(local.len());
        for (pose, parent) in local.iter().zip(self.parents.iter()) {
            let local_matrix = pose.to_mat4();
            let matrix = match parent {
                Some(parent) => global[usize::from(*parent)] * local_matrix,
                None => local_matrix,
            };
            global.push(matrix);
        }
        Ok(global)
    }
}

impl LoadableAsset for Skeleton {}

/// An asset that names the skeleton its bone fields refer to.
pub trait SkeletonSource: Reflect {
    /// Returns the skeleton, or `None` when none is set.
    fn skeleton(&self) -> Option<&AssetHandle<Skeleton>>;
}

/// Reads a value's skeleton without naming its type.
#[derive(Clone, Copy)]
pub struct ReflectSkeletonSource {
    /// Returns the id of the value's skeleton, or `None` when the value has none or is not of
    /// the registered type.
    pub skeleton: fn(&dyn Reflect) -> Option<AssetId>,
}

impl TypeData for ReflectSkeletonSource {}

impl<T: SkeletonSource> FromType<T> for ReflectSkeletonSource {
    fn from_type() -> Self {
        Self {
            skeleton: skeleton_of::<T>,
        }
    }
}

fn skeleton_of<T: SkeletonSource>(value: &dyn Reflect) -> Option<AssetId> {
    value.downcast_ref::<T>()?.skeleton().map(AssetHandle::id)
}

/// The skeleton a skinned entity is posed by, and the scene entities that are its bones.
///
/// The importer fills it.
#[derive(Component, Clone, Reflect, Default)]
#[reflect(Component, SceneComponent, Internal)]
pub struct SkeletonComponent {
    /// The skeleton asset.
    pub skeleton: AssetHandle<Skeleton>,
    /// The entity of each bone, in the skeleton's bone order.
    pub bones: Vec<SceneEntityRef>,
    /// The entity of the skeleton's root bone, set on the entity that owns the skeleton and
    /// `None` on extra mesh parts skinned by the same bones.
    pub root: Option<SceneEntityRef>,
}

impl SkeletonComponent {
    /// Creates the component from its three fields.
    pub fn new(
        skeleton: AssetHandle<Skeleton>,
        bones: Vec<SceneEntityRef>,
        root: Option<SceneEntityRef>,
    ) -> Self {
        Self {
            skeleton,
            bones,
            root,
        }
    }

    /// Returns the skeleton asset.
    pub fn skeleton(&self) -> &AssetHandle<Skeleton> {
        &self.skeleton
    }

    /// Returns the entity of each bone, in the skeleton's bone order.
    pub fn bones(&self) -> &[SceneEntityRef] {
        &self.bones
    }

    /// Returns the root bone's entity, or `None` when there is none or it is not resolved yet.
    pub fn root(&self) -> Option<Entity> {
        self.root.and_then(SceneEntityRef::entity)
    }
}
