use concerto_mesh::{Mesh, Vertex};
use concerto_mesh_processing::{DEFAULT_CREASE_ANGLE, MeshCleanup, Topology};
use glam::Vec3;
use proptest::prelude::*;

fn soup(points: &[[f32; 3]]) -> Mesh {
    Mesh {
        vertices: points
            .iter()
            .map(|&pos_coords| Vertex {
                pos_coords,
                ..Default::default()
            })
            .collect(),
        indices: (0..points.len() as u32).collect(),
    }
}

fn quad([a, b, c, d]: [[f32; 3]; 4]) -> Vec<[f32; 3]> {
    vec![a, b, c, a, c, d]
}

fn cube() -> Vec<[f32; 3]> {
    [
        [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]],
        [[1., 0., 0.], [0., 0., 0.], [0., 1., 0.], [1., 1., 0.]],
        [[1., 0., 1.], [1., 0., 0.], [1., 1., 0.], [1., 1., 1.]],
        [[0., 0., 0.], [0., 0., 1.], [0., 1., 1.], [0., 1., 0.]],
        [[0., 1., 1.], [1., 1., 1.], [1., 1., 0.], [0., 1., 0.]],
        [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]],
    ]
    .into_iter()
    .flat_map(quad)
    .collect()
}

struct Case {
    name: &'static str,
    points: Vec<[f32; 3]>,
    crease_angle: f32,
    vertices: usize,
    triangles: usize,
    topology: Topology,
}

#[test]
fn a_raw_mesh_is_welded_at_its_creases_and_its_defects_are_counted() {
    let floor = [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]];
    let flat = Topology {
        open_edges: 4,
        ..Default::default()
    };
    let cases = [
        Case {
            name: "a cube keeps its hard edges",
            points: cube(),
            crease_angle: DEFAULT_CREASE_ANGLE,
            vertices: 24,
            triangles: 12,
            topology: Topology::default(),
        },
        Case {
            name: "a cube smoothed all over shares its corners",
            points: cube(),
            crease_angle: 180.0,
            vertices: 8,
            triangles: 12,
            topology: Topology::default(),
        },
        Case {
            name: "a missing face leaves a hole",
            points: cube()[6..].to_vec(),
            crease_angle: 180.0,
            vertices: 8,
            triangles: 10,
            topology: flat,
        },
        Case {
            name: "unusable triangles are dropped",
            points: [
                quad(floor),
                vec![[0., 0., 0.], [0.5, 0., 0.5], [1., 0., 1.]],
                vec![[2., 0., 0.], [2., 0., 0.], [3., 0., 0.]],
                vec![[f32::NAN, 0., 0.], [1., 0., 0.], [0., 0., 1.]],
            ]
            .concat(),
            crease_angle: DEFAULT_CREASE_ANGLE,
            vertices: 4,
            triangles: 2,
            topology: flat,
        },
        Case {
            name: "a mesh with no usable triangle is empty",
            points: vec![[1., 1., 1.]; 3],
            crease_angle: DEFAULT_CREASE_ANGLE,
            vertices: 0,
            triangles: 0,
            topology: Topology::default(),
        },
        Case {
            name: "a triangle wound the other way is flipped",
            points: vec![floor[0], floor[1], floor[2], floor[0], floor[3], floor[2]],
            crease_angle: DEFAULT_CREASE_ANGLE,
            vertices: 6,
            triangles: 2,
            topology: Topology {
                flipped_edges: 1,
                ..flat
            },
        },
        Case {
            name: "three triangles on one edge are not a surface",
            points: vec![
                [0., 0., 0.],
                [0., 0., 1.],
                [1., 0., 0.],
                [0., 0., 0.],
                [0., 0., 1.],
                [0., 1., 0.],
                [0., 0., 0.],
                [0., 0., 1.],
                [-1., 0., 0.],
            ],
            crease_angle: 0.0,
            vertices: 9,
            triangles: 3,
            topology: Topology {
                open_edges: 6,
                non_manifold_edges: 1,
                ..Default::default()
            },
        },
        Case {
            name: "two sheets through each other cross",
            points: [
                quad([[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]]),
                quad([[0., -1., -1.], [0., -1., 1.], [0., 1., 1.], [0., 1., -1.]]),
            ]
            .concat(),
            crease_angle: DEFAULT_CREASE_ANGLE,
            vertices: 8,
            triangles: 4,
            topology: Topology {
                open_edges: 8,
                crossing_triangles: 4,
                ..Default::default()
            },
        },
        Case {
            name: "a sheet resting on another does not cross it",
            points: [
                quad([[-1., 0., -1.], [-1., 0., 1.], [1., 0., 1.], [1., 0., -1.]]),
                quad([[0., 0., -0.5], [0., 0., 0.5], [0., 1., 0.5], [0., 1., -0.5]]),
            ]
            .concat(),
            crease_angle: DEFAULT_CREASE_ANGLE,
            vertices: 8,
            triangles: 4,
            topology: Topology {
                open_edges: 8,
                ..Default::default()
            },
        },
    ];
    for case in cases {
        let mut mesh = soup(&case.points);
        let report = MeshCleanup::new(case.crease_angle)
            .expect("the angle is valid")
            .run(&mut mesh);
        assert_eq!(report.before.triangles, case.points.len() / 3);
        assert_eq!(report.after.vertices, case.vertices, "{}", case.name);
        assert_eq!(report.after.triangles, case.triangles, "{}", case.name);
        assert_eq!(report.topology, case.topology, "{}", case.name);
        assert_eq!(mesh.vertices.len(), case.vertices, "{}", case.name);
        assert_eq!(mesh.indices.len(), case.triangles * 3, "{}", case.name);
    }
    for angle in [-1.0, 181.0, f32::NAN] {
        assert!(MeshCleanup::new(angle).is_err(), "{angle} is no angle");
    }
}

#[test]
fn a_computed_tangent_follows_u_and_its_bitangent_runs_against_v() {
    for mirror in [1.0, -1.0] {
        let mut mesh = soup(&quad([
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
        ]));
        for vertex in &mut mesh.vertices {
            let [x, y, _] = vertex.pos_coords;
            vertex.uv_coords = [x * mirror, 1.0 - y];
        }
        MeshCleanup::new(DEFAULT_CREASE_ANGLE)
            .expect("the angle is valid")
            .run(&mut mesh);
        assert_eq!(mesh.vertices.len(), 4);
        for vertex in &mesh.vertices {
            let tangent = Vec3::from(vertex.tangent);
            let bitangent = Vec3::from(vertex.bitangent);
            assert!(tangent.abs_diff_eq(Vec3::X * mirror, 1e-5), "{tangent}");
            assert!(bitangent.abs_diff_eq(Vec3::Y, 1e-5), "{bitangent}");
        }
    }
}

#[test]
fn what_the_source_gives_is_kept_and_only_its_unusable_parts_are_computed() {
    let given = Vec3::new(0.6, 0.0, 0.8);
    let mut mesh = soup(&quad([
        [0., 0., 0.],
        [1., 0., 0.],
        [1., 1., 0.],
        [0., 1., 0.],
    ]));
    for vertex in &mut mesh.vertices {
        vertex.normal = given.into();
        vertex.tangent = [0.0, 1.0, 0.0];
        vertex.bitangent = given.cross(Vec3::Y).into();
        if vertex.pos_coords == [0.0; 3] {
            vertex.normal = [f32::NAN; 3];
        }
    }
    let order: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| v.pos_coords).collect();
    MeshCleanup::new(DEFAULT_CREASE_ANGLE)
        .expect("the angle is valid")
        .with_normals(true)
        .with_tangents(true)
        .with_triangle_order_kept(true)
        .run(&mut mesh);
    let kept: Vec<[f32; 3]> = mesh
        .indices
        .iter()
        .map(|&index| mesh.vertices[index as usize].pos_coords)
        .collect();
    assert_eq!(kept, order);
    for vertex in &mesh.vertices {
        let normal = Vec3::from(vertex.normal);
        let tangent = Vec3::from(vertex.tangent);
        if vertex.pos_coords == [0.0; 3] {
            assert_eq!(normal, Vec3::Z);
            assert!(normal.dot(tangent).abs() < 1e-5);
        } else {
            assert_eq!(normal, given);
            assert_eq!(tangent, Vec3::Y);
        }
    }
}

fn triangles(mesh: &Mesh) -> Vec<[[u32; 3]; 3]> {
    let mut triangles: Vec<_> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|corners| {
            let mut corners = corners.map(|index| {
                mesh.vertices[index as usize]
                    .pos_coords
                    .map(|value| (value + 0.0).to_bits())
            });
            let first = (0..3).min_by_key(|&corner| corners[corner]).unwrap_or(0);
            corners.rotate_left(first);
            corners
        })
        .collect();
    triangles.sort_unstable();
    triangles
}

#[derive(Debug, Clone)]
struct Source {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

fn source() -> impl Strategy<Value = Source> {
    let vertex = (
        prop::array::uniform3(-3i8..=3),
        prop::array::uniform2(0u8..=2),
    );
    prop::collection::vec(vertex, 3..40).prop_flat_map(|vertices| {
        let count = vertices.len() as u32;
        let vertices: Vec<Vertex> = vertices
            .into_iter()
            .map(|(position, uv)| Vertex {
                pos_coords: position.map(f32::from),
                uv_coords: uv.map(|value| f32::from(value) * 0.5),
                ..Default::default()
            })
            .collect();
        prop::collection::vec(prop::array::uniform3(0..count), 1..60).prop_map(move |indices| {
            Source {
                vertices: vertices.clone(),
                indices: indices.concat(),
            }
        })
    })
}

proptest! {
    #[test]
    fn a_cleaned_mesh_is_the_same_surface_with_sound_vertices(
        source in source(),
        crease_angle in 0.0f32..=180.0,
    ) {
        let mut mesh = Mesh {
            vertices: source.vertices,
            indices: source.indices,
        };
        let before = triangles(&mesh);
        let cleanup = MeshCleanup::new(crease_angle).expect("the angle is valid");
        cleanup.run(&mut mesh);
        let after = triangles(&mesh);
        let with_area: Vec<_> = before
            .into_iter()
            .filter(|corners| {
                let [a, b, c] = corners.map(|corner| Vec3::from(corner.map(f32::from_bits)));
                (b - a).cross(c - a) != Vec3::ZERO
            })
            .collect();
        prop_assert_eq!(&after, &with_area);
        for vertex in &mesh.vertices {
            let normal = Vec3::from(vertex.normal);
            let tangent = Vec3::from(vertex.tangent);
            let bitangent = Vec3::from(vertex.bitangent);
            prop_assert!(normal.is_normalized(), "normal {}", normal);
            prop_assert!(tangent.is_normalized(), "tangent {}", tangent);
            prop_assert!(bitangent.is_normalized(), "bitangent {}", bitangent);
            prop_assert!(normal.dot(tangent).abs() < 1e-3);
        }
        let welded = mesh.vertices.len();
        cleanup.with_normals(true).with_tangents(true).run(&mut mesh);
        prop_assert_eq!(mesh.vertices.len(), welded);
        prop_assert_eq!(triangles(&mesh), after);
    }
}
