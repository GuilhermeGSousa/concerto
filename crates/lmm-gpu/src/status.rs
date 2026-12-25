use std::collections::HashMap;

use concerto_ecs::{
    component::name::Name, query::change_detection::DetectChanges, reflect::ReflectComponent,
    Component, Entity, Query, Ref, Res,
};
use concerto_foundation::assets::{asset_store::AssetStore, handle::AssetHandle, AssetId};
use concerto_lmm::LearnedMotionModel;
use concerto_mesh::{Mesh, Skeleton};
use concerto_neural::Network;
use concerto_reflect::{Reflect, ReflectDefault};
use concerto_render::assets::material::{AlphaMode, StandardMaterial};
use log::warn;

use crate::skeleton::GpuSkeleton;

/// What a [`GpuSkeleton`] is doing: waiting for what it names, playing its model, or refused.
///
/// Every `GpuSkeleton` carries one, and [`GpuSkeletonPlugin`](crate::GpuSkeletonPlugin) keeps it
/// up to date, while editing too. It is written only when it differs, so a change of it is a
/// change of what the character does, and a value anything else writes is put right on the next
/// `Update`. It is not saved with a scene.
#[derive(Component, Reflect, Clone, Debug, Default, PartialEq, Eq)]
#[reflect(Component, Default)]
pub enum GpuSkeletonStatus {
    /// Something the character names is not loaded: it has no model, or its model, one of the
    /// model's networks, the model's skeleton, or the mesh or the material of a part is missing.
    #[default]
    Waiting,
    /// Everything the character names is loaded and fits together, so it plays its model.
    Playing,
    /// Everything the character names is loaded, and it cannot be played.
    ///
    /// A network of the model is not a chain of dense layers, the networks' widths do not fit
    /// the model, the model writes another number of bones than its skeleton has, a part's mesh
    /// weights a vertex to a bone the skeleton does not have, or a part's material is blended or
    /// alpha-masked. Each refusal is logged once, as a warning that names the character.
    Refused {
        /// What cannot be played, and why.
        reason: String,
    },
}

#[derive(Clone, Copy)]
struct Stores<'a> {
    models: &'a AssetStore<LearnedMotionModel>,
    networks: &'a AssetStore<Network>,
    skeletons: &'a AssetStore<Skeleton>,
    meshes: &'a AssetStore<Mesh>,
    materials: &'a AssetStore<StandardMaterial>,
}

struct Rig {
    skeleton: AssetId,
    bones: usize,
    refusal: Option<String>,
}

impl Rig {
    fn of(model: &AssetHandle<LearnedMotionModel>, stores: Stores) -> Option<Self> {
        let model = stores.models.get(model)?;
        let skeleton = stores.skeletons.get(&model.skeleton)?;
        let decompressor = stores.networks.get(&model.networks.decompressor)?;
        let stepper = stores.networks.get(&model.networks.stepper)?;
        let projector = stores.networks.get(&model.networks.projector)?;
        let bones = model.bone_count(stores.networks)?;
        let refusal = Self::not_dense("decompressor", decompressor)
            .or_else(|| Self::not_dense("stepper", stepper))
            .or_else(|| Self::not_dense("projector", projector))
            .or_else(|| Self::wrong_bones(bones, skeleton))
            .or_else(|| model.live_channels().err().map(|error| error.to_string()));
        Some(Self {
            skeleton: model.skeleton.id(),
            bones: skeleton.bone_count(),
            refusal,
        })
    }

    fn not_dense(name: &str, network: &Network) -> Option<String> {
        let reason = network.dense().err()?;
        Some(format!(
            "the model's {name} is not a chain of dense layers: {reason}"
        ))
    }

    fn wrong_bones(written: anyhow::Result<usize>, skeleton: &Skeleton) -> Option<String> {
        match written {
            Err(error) => Some(format!("{error:#}")),
            Ok(bones) if bones != skeleton.bone_count() => Some(format!(
                "the model's decompressor writes {bones} bones and its skeleton has {}",
                skeleton.bone_count()
            )),
            Ok(_) => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Skinning {
    mesh: AssetId,
    skeleton: AssetId,
}

enum Verdict {
    Waiting,
    Fits,
    Refused(String),
}

impl Verdict {
    fn of_skinning(mesh: Option<&Mesh>, bones: usize) -> Self {
        let Some(mesh) = mesh else {
            return Self::Waiting;
        };
        let stray = mesh.vertices.iter().find_map(|vertex| {
            vertex
                .bone_indices
                .iter()
                .zip(&vertex.bone_weights)
                .find(|(bone, weight)| **weight > 0.0 && **bone as usize >= bones)
                .map(|(bone, _)| *bone)
        });
        match stray {
            Some(bone) => Self::Refused(format!(
                "weights a vertex to bone {bone}, and the model's skeleton has {bones} bones"
            )),
            None => Self::Fits,
        }
    }

    fn of_surface(material: Option<&StandardMaterial>) -> Self {
        match material.map(StandardMaterial::alpha_mode) {
            None => Self::Waiting,
            Some(AlphaMode::Opaque) => Self::Fits,
            Some(AlphaMode::Blend) => Self::Refused("is blended".to_owned()),
            Some(AlphaMode::Mask { .. }) => Self::Refused("is alpha-masked".to_owned()),
        }
    }

    fn is_waiting(&self) -> bool {
        matches!(self, Self::Waiting)
    }

    fn refusal(&self) -> Option<&str> {
        match self {
            Self::Refused(reason) => Some(reason),
            Self::Waiting | Self::Fits => None,
        }
    }
}

struct Validation<'a> {
    stores: Stores<'a>,
    rigs: HashMap<AssetId, Option<Rig>>,
    skinnings: HashMap<Skinning, Verdict>,
    surfaces: HashMap<AssetId, Verdict>,
}

impl<'a> Validation<'a> {
    fn new(stores: Stores<'a>) -> Self {
        Self {
            stores,
            rigs: HashMap::new(),
            skinnings: HashMap::new(),
            surfaces: HashMap::new(),
        }
    }

    fn status(&mut self, character: &GpuSkeleton) -> GpuSkeletonStatus {
        let stores = self.stores;
        let rig = self
            .rigs
            .entry(character.model.id())
            .or_insert_with(|| Rig::of(&character.model, stores));
        let Some(rig) = rig else {
            return GpuSkeletonStatus::Waiting;
        };
        let mut refusal = rig.refusal.clone();
        for (index, part) in character.parts.iter().enumerate() {
            let skinning = Skinning {
                mesh: part.mesh.id(),
                skeleton: rig.skeleton,
            };
            let mesh = self
                .skinnings
                .entry(skinning)
                .or_insert_with(|| Verdict::of_skinning(stores.meshes.get(&part.mesh), rig.bones));
            let material = self
                .surfaces
                .entry(part.material.id())
                .or_insert_with(|| Verdict::of_surface(stores.materials.get(&part.material)));
            if mesh.is_waiting() || material.is_waiting() {
                return GpuSkeletonStatus::Waiting;
            }
            refusal = refusal
                .or_else(|| {
                    let reason = mesh.refusal()?;
                    Some(format!("the mesh of part {index} {reason}"))
                })
                .or_else(|| {
                    let reason = material.refusal()?;
                    Some(format!(
                        "the material of part {index} {reason}, and a GPU skeleton draws opaque materials only"
                    ))
                });
        }
        match refusal {
            Some(reason) => GpuSkeletonStatus::Refused { reason },
            None => GpuSkeletonStatus::Playing,
        }
    }
}

pub(crate) fn validate_gpu_skeletons(
    mut characters: Query<(
        Entity,
        Ref<GpuSkeleton>,
        &mut GpuSkeletonStatus,
        Option<&Name>,
    )>,
    models: Res<AssetStore<LearnedMotionModel>>,
    networks: Res<AssetStore<Network>>,
    skeletons: Res<AssetStore<Skeleton>>,
    meshes: Res<AssetStore<Mesh>>,
    materials: Res<AssetStore<StandardMaterial>>,
) {
    let reloaded = models.is_changed()
        || networks.is_changed()
        || skeletons.is_changed()
        || meshes.is_changed()
        || materials.is_changed();
    let mut validation = Validation::new(Stores {
        models: &models,
        networks: &networks,
        skeletons: &skeletons,
        meshes: &meshes,
        materials: &materials,
    });
    for (entity, character, mut status, name) in characters.iter_mut() {
        if !(reloaded || character.is_changed() || status.is_changed()) {
            continue;
        }
        let verdict = validation.status(&character);
        if **status == verdict {
            continue;
        }
        if let GpuSkeletonStatus::Refused { reason } = &verdict {
            let shown = name
                .map(Name::as_str)
                .filter(|name| !name.is_empty())
                .map_or_else(|| entity.to_id_string(), str::to_owned);
            warn!("the GPU skeleton {shown} is refused: {reason}");
        }
        **status = verdict;
    }
}
