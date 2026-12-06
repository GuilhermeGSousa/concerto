use concerto_mesh::mesh::Mesh;
use concerto_mesh::vertex::Vertex;
use glam::{Mat4, Quat, Vec3};

fn sample_vertex(x: f32) -> Vertex {
    Vertex {
        pos_coords: [x, 0.0, 0.0],
        uv_coords: [0.5, 0.5],
        normal: [0.0, 1.0, 0.0],
        tangent: [1.0, 0.0, 0.0],
        bitangent: [0.0, 0.0, 1.0],
        bone_indices: [0, 0, 0, 0],
        bone_weights: [1.0, 0.0, 0.0, 0.0],
    }
}

#[test]
fn an_aabb_spans_the_vertices_and_its_transform_spans_the_moved_corners() {
    let mesh = Mesh {
        vertices: vec![sample_vertex(-2.0), sample_vertex(4.0)],
        indices: vec![],
    };
    let bounds = mesh.local_aabb().unwrap();
    assert_eq!(bounds.min, Vec3::new(-2.0, 0.0, 0.0));
    assert_eq!(bounds.max, Vec3::new(4.0, 0.0, 0.0));

    let corners = Mesh {
        vertices: vec![
            Vertex {
                pos_coords: [-1.0, -2.0, -3.0],
                ..Default::default()
            },
            Vertex {
                pos_coords: [1.0, 2.0, 3.0],
                ..Default::default()
            },
        ],
        indices: vec![],
    };
    let transform = Mat4::from_scale_rotation_translation(
        Vec3::new(2.0, 1.0, 0.5),
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
        Vec3::new(10.0, 20.0, 30.0),
    );
    let moved = corners.local_aabb().unwrap().transformed(transform);

    assert!(moved.min.abs_diff_eq(Vec3::new(8.0, 18.0, 28.5), 1e-5));
    assert!(moved.max.abs_diff_eq(Vec3::new(12.0, 22.0, 31.5), 1e-5));
}
