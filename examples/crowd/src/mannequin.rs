use concerto::{
    color::Color,
    mesh::{JointPose, Mesh, Skeleton},
    render::assets::material::StandardMaterial,
};
use glam::{Mat4, Vec3};
use uuid::Uuid;

pub const HIPS_HEIGHT: f32 = 0.95;
pub const HIP: Vec3 = Vec3::new(0.1, -0.05, 0.0);
pub const THIGH: f32 = 0.42;
pub const SHIN: f32 = 0.4;
pub const ANKLE_HEIGHT: f32 = 0.08;
pub const TOE: Vec3 = Vec3::new(0.0, -0.06, 0.13);
pub const HEEL: f32 = 0.06;

pub const HIPS: usize = 0;
pub const SPINE: usize = 1;
pub const CHEST: usize = 2;
pub const NECK: usize = 3;

const SHOULDER: Vec3 = Vec3::new(0.215, 0.19, 0.0);
const UPPER_ARM: f32 = 0.28;
const LOWER_ARM: f32 = 0.25;
const COLOURS: [[f32; 3]; 4] = [
    [0.78, 0.22, 0.18],
    [0.12, 0.5, 0.58],
    [0.88, 0.66, 0.16],
    [0.82, 0.82, 0.78],
];

struct Bone {
    name: &'static str,
    parent: Option<u16>,
    offset: Vec3,
    size: Vec3,
    centre: Vec3,
}

impl Bone {
    const fn new(name: &'static str, parent: Option<u16>, offset: Vec3) -> Self {
        Self {
            name,
            parent,
            offset,
            size: Vec3::ZERO,
            centre: Vec3::ZERO,
        }
    }

    const fn boxed(mut self, size: Vec3, centre: Vec3) -> Self {
        self.size = size;
        self.centre = centre;
        self
    }

    const fn upper_arm(name: &'static str, side: f32) -> Self {
        Self::new(
            name,
            Some(CHEST as u16),
            Vec3::new(side * SHOULDER.x, SHOULDER.y, 0.0),
        )
        .boxed(
            Vec3::new(0.085, UPPER_ARM, 0.085),
            Vec3::new(0.0, -0.5 * UPPER_ARM, 0.0),
        )
    }

    const fn lower_arm(name: &'static str, parent: u16) -> Self {
        Self::new(name, Some(parent), Vec3::new(0.0, -UPPER_ARM, 0.0)).boxed(
            Vec3::new(0.07, LOWER_ARM, 0.07),
            Vec3::new(0.0, -0.5 * LOWER_ARM, 0.0),
        )
    }

    const fn hand(name: &'static str, parent: u16) -> Self {
        Self::new(name, Some(parent), Vec3::new(0.0, -LOWER_ARM, 0.0))
            .boxed(Vec3::new(0.04, 0.16, 0.08), Vec3::new(0.0, -0.08, 0.0))
    }

    const fn upper_leg(name: &'static str, side: f32) -> Self {
        Self::new(name, Some(HIPS as u16), Vec3::new(side * HIP.x, HIP.y, 0.0)).boxed(
            Vec3::new(0.13, THIGH, 0.13),
            Vec3::new(0.0, -0.5 * THIGH, 0.0),
        )
    }

    const fn lower_leg(name: &'static str, parent: u16) -> Self {
        Self::new(name, Some(parent), Vec3::new(0.0, -THIGH, 0.0))
            .boxed(Vec3::new(0.1, SHIN, 0.1), Vec3::new(0.0, -0.5 * SHIN, 0.0))
    }

    const fn foot(name: &'static str, parent: u16) -> Self {
        Self::new(name, Some(parent), Vec3::new(0.0, -SHIN, 0.0)).boxed(
            Vec3::new(0.09, ANKLE_HEIGHT, HEEL + TOE.z),
            Vec3::new(0.0, -0.5 * ANKLE_HEIGHT, 0.5 * (TOE.z - HEEL)),
        )
    }

    const fn toe(name: &'static str, parent: u16) -> Self {
        Self::new(name, Some(parent), TOE)
            .boxed(Vec3::new(0.09, 0.05, 0.09), Vec3::new(0.0, 0.005, 0.045))
    }
}

const BONES: [Bone; Mannequin::BONES] = [
    Bone::new("Hips", None, Vec3::new(0.0, HIPS_HEIGHT, 0.0))
        .boxed(Vec3::new(0.3, 0.16, 0.18), Vec3::new(0.0, 0.02, 0.0)),
    Bone::new("Spine", Some(HIPS as u16), Vec3::new(0.0, 0.1, 0.0))
        .boxed(Vec3::new(0.26, 0.18, 0.16), Vec3::new(0.0, 0.09, 0.0)),
    Bone::new("Chest", Some(SPINE as u16), Vec3::new(0.0, 0.18, 0.0))
        .boxed(Vec3::new(0.34, 0.24, 0.2), Vec3::new(0.0, 0.12, 0.0)),
    Bone::new("Neck", Some(CHEST as u16), Vec3::new(0.0, 0.24, 0.0))
        .boxed(Vec3::new(0.09, 0.08, 0.09), Vec3::new(0.0, 0.04, 0.0)),
    Bone::new("Head", Some(NECK as u16), Vec3::new(0.0, 0.08, 0.0))
        .boxed(Vec3::new(0.17, 0.23, 0.2), Vec3::new(0.0, 0.115, 0.01)),
    Bone::upper_arm("LeftUpperArm", 1.0),
    Bone::lower_arm("LeftLowerArm", 5),
    Bone::hand("LeftHand", 6),
    Bone::upper_arm("RightUpperArm", -1.0),
    Bone::lower_arm("RightLowerArm", 8),
    Bone::hand("RightHand", 9),
    Bone::upper_leg("LeftUpperLeg", 1.0),
    Bone::lower_leg("LeftLowerLeg", 11),
    Bone::foot("LeftFoot", 12),
    Bone::toe("LeftToe", 13),
    Bone::upper_leg("RightUpperLeg", -1.0),
    Bone::lower_leg("RightLowerLeg", 15),
    Bone::foot("RightFoot", 16),
    Bone::toe("RightToe", 17),
];

#[derive(Clone, Copy)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub const BOTH: [Side; 2] = [Side::Left, Side::Right];

    pub fn sign(self) -> f32 {
        match self {
            Side::Left => 1.0,
            Side::Right => -1.0,
        }
    }

    pub fn upper_arm(self) -> usize {
        match self {
            Side::Left => 5,
            Side::Right => 8,
        }
    }

    pub fn lower_arm(self) -> usize {
        self.upper_arm() + 1
    }

    pub fn upper_leg(self) -> usize {
        match self {
            Side::Left => 11,
            Side::Right => 15,
        }
    }

    pub fn lower_leg(self) -> usize {
        self.upper_leg() + 1
    }

    pub fn foot(self) -> usize {
        self.upper_leg() + 2
    }

    pub fn toe(self) -> usize {
        self.upper_leg() + 3
    }
}

pub struct Mannequin;

impl Mannequin {
    pub const BONES: usize = 19;

    pub fn bone_id(bone: usize) -> Uuid {
        Uuid::from_u128(bone as u128 + 1)
    }

    pub fn skeleton() -> Skeleton {
        Skeleton::new(
            Self::joints()
                .iter()
                .map(|joint| Mat4::from_translation(-*joint))
                .collect(),
            BONES.iter().map(|bone| bone.parent).collect(),
            BONES.iter().map(|bone| bone.name.into()).collect(),
            BONES
                .iter()
                .map(|bone| JointPose {
                    translation: bone.offset,
                    ..JointPose::IDENTITY
                })
                .collect(),
            (0..Self::BONES).map(Self::bone_id).collect(),
        )
        .expect("the mannequin's bones are listed parents first")
    }

    pub fn mesh() -> Mesh {
        let mut mesh = Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
        };
        for (index, (bone, joint)) in BONES.iter().zip(Self::joints()).enumerate() {
            let part = Mesh::cuboid(bone.size);
            let first = mesh.vertices.len() as u32;
            mesh.indices
                .extend(part.indices.iter().map(|vertex| first + vertex));
            mesh.vertices
                .extend(part.vertices.into_iter().map(|mut vertex| {
                    let place = Vec3::from(vertex.pos_coords) + joint + bone.centre;
                    vertex.pos_coords = place.to_array();
                    vertex.bone_indices = [index as u32, 0, 0, 0];
                    vertex.bone_weights = [1.0, 0.0, 0.0, 0.0];
                    vertex
                }));
        }
        mesh
    }

    pub fn materials() -> [StandardMaterial; 4] {
        COLOURS.map(|[red, green, blue]| {
            StandardMaterial::new(None, None)
                .with_base_color_factor(Color::rgba(red, green, blue, 1.0))
        })
    }

    fn joints() -> [Vec3; Self::BONES] {
        let mut joints = [Vec3::ZERO; Self::BONES];
        for (index, bone) in BONES.iter().enumerate() {
            let parent = bone
                .parent
                .map_or(Vec3::ZERO, |parent| joints[usize::from(parent)]);
            joints[index] = parent + bone.offset;
        }
        joints
    }
}
