use concerto_reflect::{LeafError, LeafHook, Reflect, compact};
use glam::Vec3;
use proptest::prelude::*;

#[derive(Reflect, Default, Debug, PartialEq, Clone)]
struct Inner {
    weight: f32,
    label: String,
}

#[derive(Reflect, Default, Debug, PartialEq, Clone)]
struct Pair(u32, bool);

#[derive(Reflect, Default, Debug, PartialEq, Clone)]
struct Marker;

#[derive(Reflect, Default, Debug, PartialEq, Clone)]
enum Shape {
    #[default]
    Point,
    Sphere(f32),
    Cone {
        angle: f32,
        inner: Inner,
    },
}

#[derive(Reflect, Default, Debug, PartialEq, Clone)]
struct Everything {
    position: Vec3,
    inner: Inner,
    pair: Pair,
    marker: Marker,
    shape: Shape,
    maybe: Option<Inner>,
    list: Vec<Shape>,
    markers: Vec<Marker>,
}

struct NoHook;

impl LeafHook for NoHook {
    fn encode(&mut self, _: &dyn Reflect) -> Option<Result<Vec<u8>, LeafError>> {
        None
    }

    fn decode(&mut self, _: &mut dyn Reflect, _: &[u8]) -> Option<Result<(), LeafError>> {
        None
    }
}

fn encoded(value: &dyn Reflect) -> Vec<u8> {
    let mut bytes = Vec::new();
    compact::encode(value, &mut NoHook, &mut bytes).expect("every leaf here encodes");
    bytes
}

fn finite() -> impl Strategy<Value = f32> {
    -1.0e6f32..1.0e6f32
}

fn inner() -> impl Strategy<Value = Inner> {
    (finite(), ".{0,12}").prop_map(|(weight, label)| Inner { weight, label })
}

fn shape() -> impl Strategy<Value = Shape> {
    prop_oneof![
        Just(Shape::Point),
        finite().prop_map(Shape::Sphere),
        (finite(), inner()).prop_map(|(angle, inner)| Shape::Cone { angle, inner }),
    ]
}

fn everything() -> impl Strategy<Value = Everything> {
    (
        (finite(), finite(), finite()),
        inner(),
        (any::<u32>(), any::<bool>()),
        shape(),
        proptest::option::of(inner()),
        proptest::collection::vec(shape(), 0..6),
        0..4usize,
    )
        .prop_map(
            |(position, inner, pair, shape, maybe, list, markers)| Everything {
                position: Vec3::new(position.0, position.1, position.2),
                inner,
                pair: Pair(pair.0, pair.1),
                marker: Marker,
                shape,
                maybe,
                list,
                markers: vec![Marker; markers],
            },
        )
}

proptest! {
    #[test]
    fn decoding_what_was_encoded_gives_the_value_back_whatever_was_there(
        value in everything(),
        mut target in everything(),
    ) {
        let bytes = encoded(&value);
        let mut rest = bytes.as_slice();

        compact::decode(&mut target, &mut NoHook, &mut rest).expect("its own encoding decodes");

        prop_assert_eq!(&target, &value);
        prop_assert!(rest.is_empty());
    }
}

struct Malformed {
    what: &'static str,
    bytes: Vec<u8>,
    target: Box<dyn Reflect>,
}

#[test]
fn decode_refuses_malformed_input() {
    let cone = encoded(&Shape::Cone {
        angle: 1.0,
        inner: Inner {
            weight: 2.0,
            label: "cone".into(),
        },
    });
    let cases = [
        Malformed {
            what: "no bytes for a struct with a field",
            bytes: Vec::new(),
            target: Box::new(Inner::default()),
        },
        Malformed {
            what: "input that ends inside a leaf",
            bytes: cone[..cone.len() - 1].to_vec(),
            target: Box::new(Shape::default()),
        },
        Malformed {
            what: "a variant index past the last variant",
            bytes: vec![3],
            target: Box::new(Shape::default()),
        },
        Malformed {
            what: "a leaf length longer than the input",
            bytes: vec![200, 1, 0, 0],
            target: Box::new(Pair::default()),
        },
        Malformed {
            what: "leaf bytes that are not the leaf's type",
            bytes: vec![4, 0, 0, 0, 0, 1, 7],
            target: Box::new(Pair::default()),
        },
        Malformed {
            what: "a list longer than the limit",
            bytes: vec![0xff, 0xff, 0xff, 0xff, 0x0f],
            target: Box::new(Vec::<Marker>::new()),
        },
        Malformed {
            what: "a length that never ends",
            bytes: vec![0x80; 11],
            target: Box::new(Vec::<Marker>::new()),
        },
    ];

    for mut case in cases {
        let mut rest = case.bytes.as_slice();
        let decoded = compact::decode(case.target.as_mut(), &mut NoHook, &mut rest);
        assert!(decoded.is_err(), "{} was accepted", case.what);
    }
}
