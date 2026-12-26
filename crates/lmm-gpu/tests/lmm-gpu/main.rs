//! Tests of the GPU skeleton's public behaviour: the status each character is given, and the
//! palette each playing character is drawn with.

mod fixture;
mod playing;

use std::mem::discriminant;

use concerto_ecs::Entity;
use concerto_foundation::assets::{handle::AssetHandle, AssetId};
use concerto_lmm::LearnedMotionModel;
use concerto_lmm_gpu::{GpuSkeleton, GpuSkeletonStatus};
use concerto_render::assets::material::AlphaMode;

use fixture::{OnnxFiles, Stage};

struct Row {
    name: &'static str,
    character: Entity,
    expected: GpuSkeletonStatus,
}

#[test]
fn a_gpu_skeleton_waits_for_what_it_names_plays_what_fits_and_is_refused_what_it_cannot_play() {
    let mut stage = Stage::new();
    let assets = stage.assets();
    let skeleton = assets.skeleton(2);
    let model = assets.model(OnnxFiles::trained(), &skeleton);
    let mesh = assets.mesh([0, 1, 0, 0], [0.25, 0.75, 0.0, 0.0]);
    let opaque = assets.material(AlphaMode::Opaque);
    let wearing = |model: &AssetHandle<LearnedMotionModel>| {
        GpuSkeleton::new(model.clone()).with_part(mesh.clone(), opaque.clone())
    };
    let refused = GpuSkeletonStatus::Refused {
        reason: String::new(),
    };
    let rows = [
        Row {
            name: "no model",
            character: stage.spawn(GpuSkeleton::default()),
            expected: GpuSkeletonStatus::Waiting,
        },
        Row {
            name: "a model that is not loaded",
            character: stage.spawn(wearing(&AssetHandle::weak(AssetId::new()))),
            expected: GpuSkeletonStatus::Waiting,
        },
        Row {
            name: "a part whose mesh is not loaded",
            character: stage.spawn(
                GpuSkeleton::new(model.clone())
                    .with_part(AssetHandle::weak(AssetId::new()), opaque.clone()),
            ),
            expected: GpuSkeletonStatus::Waiting,
        },
        Row {
            name: "a mesh skinned to the model's skeleton, with an opaque material",
            character: stage.spawn(wearing(&model)),
            expected: GpuSkeletonStatus::Playing,
        },
        Row {
            name: "a bone past the skeleton in a slot with no weight",
            character: stage.spawn(GpuSkeleton::new(model.clone()).with_part(
                assets.mesh([1, 9, 0, 0], [1.0, 0.0, 0.0, 0.0]),
                opaque.clone(),
            )),
            expected: GpuSkeletonStatus::Playing,
        },
        Row {
            name: "a stepper that is not a chain of dense layers",
            character: stage.spawn(wearing(
                &assets.model(OnnxFiles::with_a_tanh_stepper(), &skeleton),
            )),
            expected: refused.clone(),
        },
        Row {
            name: "networks whose widths do not fit the model",
            character: stage.spawn(wearing(&assets.model(
                OnnxFiles::with_a_decompressor_of_the_wrong_width(),
                &skeleton,
            ))),
            expected: refused.clone(),
        },
        Row {
            name: "a skeleton with a bone the decompressor does not write",
            character: stage.spawn(wearing(
                &assets.model(OnnxFiles::trained(), &assets.skeleton(3)),
            )),
            expected: refused.clone(),
        },
        Row {
            name: "a mesh weighted to a bone past the skeleton",
            character: stage.spawn(GpuSkeleton::new(model.clone()).with_part(
                assets.mesh([0, 2, 0, 0], [0.5, 0.5, 0.0, 0.0]),
                opaque.clone(),
            )),
            expected: refused.clone(),
        },
        Row {
            name: "a blended material",
            character: stage.spawn(
                GpuSkeleton::new(model.clone())
                    .with_part(mesh.clone(), assets.material(AlphaMode::Blend)),
            ),
            expected: refused.clone(),
        },
        Row {
            name: "a masked material",
            character: stage.spawn(GpuSkeleton::new(model.clone()).with_part(
                mesh.clone(),
                assets.material(AlphaMode::Mask { cutoff: 0.5 }),
            )),
            expected: refused,
        },
    ];

    for _ in 0..3 {
        stage.update();
    }

    let overridden = rows[rows.len() - 1].character;
    for row in rows {
        let status = stage.status(row.character);
        assert_eq!(
            discriminant(&status),
            discriminant(&row.expected),
            "{}: {status:?}",
            row.name
        );
    }
    stage.set_status(overridden, GpuSkeletonStatus::Playing);
    stage.update();
    let status = stage.status(overridden);
    assert!(
        matches!(status, GpuSkeletonStatus::Refused { .. }),
        "a status written by hand is put right: {status:?}"
    );
}
