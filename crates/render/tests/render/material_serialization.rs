//! Covers StandardMaterial round-tripping directly through bincode (no DTO)
//! and reporting its texture references for import-time validation.

use concerto_color::Color;
use concerto_foundation::assets::{handle::AssetHandle, Asset, AssetId};
use concerto_render::assets::material::StandardMaterial;

#[test]
fn a_material_decodes_with_weak_texture_handles_and_lists_only_its_present_textures() {
    let albedo_id = AssetId::from_path("models/character.gltf#texture/albedo");
    let material = StandardMaterial::new(Some(AssetHandle::weak(albedo_id)), None)
        .with_base_color_factor(Color::rgba(0.25, 0.5, 0.75, 1.0));

    let bytes = bincode::serialize(&material).unwrap();
    let decoded: StandardMaterial = bincode::deserialize(&bytes).unwrap();

    assert_eq!(
        decoded.base_color_texture().map(|h| h.id()),
        Some(albedo_id)
    );
    assert_eq!(decoded.base_color_factor(), material.base_color_factor());
    assert_eq!(Asset::referenced_sub_assets(&decoded), vec![albedo_id]);
}
