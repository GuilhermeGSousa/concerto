use concerto_mesh::{Mesh, lod::MeshLod};
use concerto_mesh_processing::MeshLodsBuilder;
use glam::Vec3;

#[test]
fn each_lod_is_a_coarser_version_of_the_same_surface() {
    let mut mesh = Mesh::uv_sphere(1.0, 32, 64);
    mesh.lods = vec![MeshLod {
        indices: vec![u32::MAX; 3],
    }];
    let source = Mesh::uv_sphere(1.0, 32, 64);

    MeshLodsBuilder::default()
        .run(&mut mesh)
        .expect("the sphere is valid");

    assert_eq!(mesh.indices, source.indices);
    assert_eq!(mesh.vertices.len(), source.vertices.len());
    assert!(mesh.lods.len() >= 2, "{} lods", mesh.lods.len());
    let mut finer = &mesh.indices;
    for lod in &mesh.lods {
        assert!(!lod.indices.is_empty());
        assert_eq!(lod.indices.len() % 3, 0);
        assert!(lod.indices.len() < finer.len());
        for triangle in lod.indices.as_chunks::<3>().0 {
            let center: Vec3 = triangle
                .map(|index| Vec3::from(mesh.vertices[index as usize].pos_coords))
                .iter()
                .sum::<Vec3>()
                / 3.0;
            assert!(center.length() > 0.85, "{center} is far inside the sphere");
        }
        finer = &lod.indices;
    }
}

#[test]
fn a_mesh_that_cannot_be_simplified_gets_no_lods_and_a_broken_one_an_error() {
    for mut mesh in [Mesh::default(), Mesh::cuboid(Vec3::ONE)] {
        MeshLodsBuilder::default()
            .run(&mut mesh)
            .expect("the mesh is valid");
        assert!(mesh.lods.is_empty());
    }
    let vertices = Mesh::cuboid(Vec3::ONE).vertices;
    for indices in [vec![0, 1, 99], vec![0, 1, 2, 3]] {
        let mut mesh = Mesh::new(vertices.clone(), indices);
        assert!(MeshLodsBuilder::default().run(&mut mesh).is_err());
    }
}
