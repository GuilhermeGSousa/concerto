//! Tests of the import engine: importing glTF and BVH sources, persistent identity across
//! re-imports, importing into a project, and packing imports.

use concerto_import::Importers;

mod import_bvh;
mod import_gltf;
mod import_into;
mod persistent_identity;
mod rename_hints;
mod source_metadata;

fn importers() -> Importers {
    let mut importers = Importers::default();
    importers
        .register::<concerto_render::importers::image_importer::ImageImporter>()
        .and_then(|()| importers.register::<concerto_gltf::gltf_importer::GltfImporter>())
        .and_then(|()| importers.register::<concerto_obj::obj_importer::ObjImporter>())
        .and_then(|()| importers.register::<concerto_bvh::bvh_importer::BvhImporter>())
        .expect("the importers read different files");
    importers
}
