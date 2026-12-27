use concerto_mesh::{Mesh, Vertex};
use glam::{Vec2, Vec3};

const EPSILON: f32 = 1e-5;

fn position(mesh: &Mesh, index: u32) -> Vec3 {
    Vec3::from(mesh.vertices[index as usize].pos_coords)
}

fn normal(mesh: &Mesh, index: u32) -> Vec3 {
    Vec3::from(mesh.vertices[index as usize].normal)
}

fn assert_well_formed(mesh: &Mesh) {
    assert_eq!(mesh.indices.len() % 3, 0);
    assert!(mesh
        .indices
        .iter()
        .all(|index| (*index as usize) < mesh.vertices.len()));
    for vertex in &mesh.vertices {
        let normal = Vec3::from(vertex.normal);
        let tangent = Vec3::from(vertex.tangent);
        let bitangent = Vec3::from(vertex.bitangent);
        assert!((normal.length() - 1.0).abs() < EPSILON, "{normal}");
        assert!((tangent.length() - 1.0).abs() < EPSILON, "{tangent}");
        assert!(normal.dot(tangent).abs() < EPSILON);
        assert!(bitangent.abs_diff_eq(normal.cross(tangent), EPSILON));
        assert_eq!(vertex.bone_weights, [0.0; 4]);
    }
    for triangle in mesh.indices.chunks(3) {
        let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
        let face =
            (position(mesh, b) - position(mesh, a)).cross(position(mesh, c) - position(mesh, a));
        assert!(face.length() > 1e-7, "degenerate triangle {triangle:?}");
        let vertices = normal(mesh, a) + normal(mesh, b) + normal(mesh, c);
        assert!(face.dot(vertices) > 0.0, "inward triangle {triangle:?}");
    }
}

fn uv(mesh: &Mesh, index: u32) -> Vec2 {
    Vec2::from(mesh.vertices[index as usize].uv_coords)
}

fn assert_uvs_follow_tangents(mesh: &Mesh) {
    for triangle in mesh.indices.chunks(3) {
        let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
        let (edge_1, edge_2) = (
            position(mesh, b) - position(mesh, a),
            position(mesh, c) - position(mesh, a),
        );
        let (delta_1, delta_2) = (uv(mesh, b) - uv(mesh, a), uv(mesh, c) - uv(mesh, a));
        let scale = 1.0 / (delta_1.x * delta_2.y - delta_1.y * delta_2.x);
        let along_u = (edge_1 * delta_2.y - edge_2 * delta_1.y) * scale;
        let along_v = (edge_2 * delta_1.x - edge_1 * delta_2.x) * scale;
        let vertex = &mesh.vertices[a as usize];
        assert!(
            Vec3::from(vertex.tangent).dot(along_u) > 0.0,
            "u runs against the tangent in {triangle:?}"
        );
        assert!(
            Vec3::from(vertex.bitangent).dot(along_v) < 0.0,
            "v runs with the bitangent in {triangle:?}"
        );
    }
}

struct Shape {
    case: &'static str,
    mesh: Mesh,
    vertices: usize,
    indices: usize,
    half_extents: Vec3,
}

#[test]
fn every_shape_is_well_formed_with_its_counts_bounds_and_texture_directions() {
    let shapes = [
        Shape {
            case: "plane",
            mesh: Mesh::plane(Vec2::new(4.0, 2.0)),
            vertices: 4,
            indices: 6,
            half_extents: Vec3::new(2.0, 0.0, 1.0),
        },
        Shape {
            case: "cuboid",
            mesh: Mesh::cuboid(Vec3::new(2.0, 4.0, 6.0)),
            vertices: 24,
            indices: 36,
            half_extents: Vec3::new(1.0, 2.0, 3.0),
        },
        Shape {
            case: "sphere",
            mesh: Mesh::uv_sphere(1.5, 8, 16),
            vertices: 9 * 17,
            indices: 6 * 16 * 7,
            half_extents: Vec3::splat(1.5),
        },
        Shape {
            case: "capsule",
            mesh: Mesh::capsule(0.5, 1.0, 4, 16),
            vertices: 10 * 17,
            indices: 6 * 16 * 8,
            half_extents: Vec3::new(0.5, 1.5, 0.5),
        },
        Shape {
            case: "cylinder",
            mesh: Mesh::cylinder(0.5, 1.0, 16),
            vertices: 2 * 17 + 2 * 16,
            indices: 6 * 16 + 2 * 3 * 14,
            half_extents: Vec3::new(0.5, 1.0, 0.5),
        },
    ];
    for shape in &shapes {
        let mesh = &shape.mesh;
        assert_eq!(mesh.vertices.len(), shape.vertices, "{}", shape.case);
        assert_eq!(mesh.indices.len(), shape.indices, "{}", shape.case);
        assert_well_formed(mesh);
        assert_uvs_follow_tangents(mesh);
        let bounds = mesh.local_aabb().unwrap();
        assert!(
            bounds.min.abs_diff_eq(-shape.half_extents, EPSILON)
                && bounds.max.abs_diff_eq(shape.half_extents, EPSILON),
            "{}: {bounds:?}",
            shape.case
        );
    }
}

struct Round {
    mesh: Mesh,
    radius: f32,
    half_height: f32,
    segments: usize,
    rings: usize,
}

#[test]
fn a_round_shape_puts_every_vertex_at_its_radius_from_its_axis_and_closes_its_seam() {
    let shapes = [
        Round {
            mesh: Mesh::uv_sphere(1.5, 8, 16),
            radius: 1.5,
            half_height: 0.0,
            segments: 16,
            rings: 9,
        },
        Round {
            mesh: Mesh::capsule(0.25, 2.0, 6, 12),
            radius: 0.25,
            half_height: 2.0,
            segments: 12,
            rings: 14,
        },
        Round {
            mesh: Mesh::cylinder(0.75, 2.0, 12),
            radius: 0.75,
            half_height: 2.0,
            segments: 12,
            rings: 2,
        },
    ];
    for shape in &shapes {
        let ringed = shape.rings * (shape.segments + 1);
        for (index, vertex) in shape.mesh.vertices.iter().enumerate() {
            let position = Vec3::from(vertex.pos_coords);
            let on_axis = Vec3::new(
                0.0,
                position.y.clamp(-shape.half_height, shape.half_height),
                0.0,
            );
            let outward = position - on_axis;
            assert!((outward.length() - shape.radius).abs() < EPSILON * shape.radius.max(1.0));
            let normal = if index < ringed {
                outward.normalize()
            } else {
                Vec3::Y * position.y / shape.half_height
            };
            assert!(normal.abs_diff_eq(Vec3::from(vertex.normal), EPSILON));
        }
        for ring in shape.mesh.vertices[..ringed].chunks(shape.segments + 1) {
            assert_eq!(ring[0].pos_coords, ring[shape.segments].pos_coords);
        }
    }
}

#[test]
fn a_triangle_without_area_leaves_its_vertices_finite() {
    let corner = |x: f32, y: f32| Vertex {
        pos_coords: [x, y, 0.0],
        uv_coords: [x, 0.0],
        ..Default::default()
    };
    let mut mesh = Mesh {
        vertices: vec![corner(0.0, 0.0), corner(1.0, 0.0), corner(0.0, 1.0)],
        indices: vec![0, 1, 2, 0, 1, 1],
    };
    mesh.compute_normals().compute_tangents();
    for vertex in &mesh.vertices {
        assert_eq!(vertex.normal, [0.0, 0.0, 1.0]);
        assert!(Vec3::from(vertex.tangent).is_finite());
        assert!(Vec3::from(vertex.bitangent).is_finite());
    }
}
