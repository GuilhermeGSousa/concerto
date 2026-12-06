use std::collections::HashMap;

use concerto_asset_format::Tagged;
use proptest::prelude::*;

mod before {
    use concerto_asset_format::Tagged;

    #[derive(Tagged, Debug, PartialEq)]
    pub struct Gear {
        pub teeth: u32,
        pub label: String,
        pub ratio: f32,
        pub shape: Shape,
        pub removed: u64,
    }

    #[derive(Tagged, Debug, PartialEq)]
    pub enum Shape {
        Round,
        Spur { pitch: f32 },
        Bevel(u32, u32),
        Gone,
    }

    #[derive(Tagged)]
    pub struct Bare {
        pub label: String,
    }

    #[derive(Tagged)]
    pub struct Wide {
        pub teeth: u64,
    }
}

mod after {
    use concerto_asset_format::Tagged;

    pub fn one() -> f32 {
        1.0
    }

    #[derive(Tagged, Debug, PartialEq)]
    pub struct Gear {
        pub shape: Shape,
        #[tagged(alias = "label")]
        pub name: String,
        pub teeth: u32,
        #[tagged(default)]
        pub added: u16,
        #[tagged(default = "one")]
        pub scale: f32,
        #[tagged(deprecated)]
        pub ratio: f32,
        #[tagged(skip)]
        pub cache: u8,
    }

    #[derive(Tagged, Debug, PartialEq)]
    pub enum Shape {
        Bevel(u32, u32),
        #[tagged(alias = "Spur")]
        Helical {
            #[tagged(default)]
            angle: f32,
            pitch: f32,
        },
        Round,
    }
}

#[derive(Tagged, Debug, PartialEq)]
struct Small {
    a: u8,
}

fn stored(shape: before::Shape) -> Vec<u8> {
    bincode::serialize(&before::Gear {
        teeth: 12,
        label: "cog".into(),
        ratio: 0.5,
        shape,
        removed: 9,
    })
    .unwrap()
}

fn read(bytes: &[u8]) -> Result<after::Gear, String> {
    bincode::deserialize(bytes).map_err(|error| error.to_string())
}

#[test]
fn a_changed_declaration_reads_what_an_older_one_wrote() {
    let gear = read(&stored(before::Shape::Spur { pitch: 2.0 })).unwrap();
    assert_eq!(
        gear,
        after::Gear {
            shape: after::Shape::Helical {
                angle: 0.0,
                pitch: 2.0
            },
            name: "cog".into(),
            teeth: 12,
            added: 0,
            scale: 1.0,
            ratio: 0.5,
            cache: 0,
        }
    );
    assert_eq!(
        read(&stored(before::Shape::Bevel(3, 4))).unwrap().shape,
        after::Shape::Bevel(3, 4)
    );
    assert_eq!(
        read(&stored(before::Shape::Round)).unwrap().shape,
        after::Shape::Round
    );

    let reread = read(&bincode::serialize(&gear).unwrap()).unwrap();
    assert_eq!(reread.ratio, 0.0, "a deprecated field is not written");
    assert_eq!(reread.name, "cog");

    struct Refusal {
        error: String,
        names: [&'static str; 2],
    }
    let wide = bincode::serialize(&before::Wide { teeth: 12 }).unwrap();
    let bare = bincode::serialize(&before::Bare {
        label: "cog".into(),
    })
    .unwrap();
    let refusals = [
        Refusal {
            error: read(&stored(before::Shape::Gone)).unwrap_err(),
            names: ["Shape", "Gone"],
        },
        Refusal {
            error: read(&bare).unwrap_err(),
            names: ["Gear", "shape"],
        },
        Refusal {
            error: bincode::deserialize::<Teeth>(&wide)
                .map(|_| ())
                .unwrap_err()
                .to_string(),
            names: ["Teeth", "teeth"],
        },
    ];
    for refusal in refusals {
        for name in refusal.names {
            assert!(
                refusal.error.contains(name),
                "'{}' does not name {name}",
                refusal.error
            );
        }
    }

    assert_eq!(
        bincode::serialize(&Small { a: 7 }).unwrap(),
        [1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, b'a', 1, 0, 0, 0, 0, 0, 0, 0, 7]
    );
    assert!(toml::to_string(&Small { a: 7 }).is_err());
    assert!(toml::from_str::<Small>("a = 7").is_err());
}

#[derive(Tagged)]
struct Teeth {
    teeth: u32,
}

#[derive(Tagged, Debug, PartialEq, Clone)]
struct Nest {
    small: Vec<Leaf>,
    maybe: Option<Leaf>,
    named: HashMap<String, Leaf>,
}

#[derive(Tagged, Debug, PartialEq, Clone)]
enum Leaf {
    Unit,
    Pair(u8, String),
    Named { values: Vec<f32> },
}

fn leaf() -> impl Strategy<Value = Leaf> {
    prop_oneof![
        Just(Leaf::Unit),
        (any::<u8>(), ".{0,8}").prop_map(|(a, b)| Leaf::Pair(a, b)),
        proptest::collection::vec(-1.0e6f32..1.0e6, 0..8).prop_map(|values| Leaf::Named { values }),
    ]
}

proptest! {
    #[test]
    fn a_tagged_value_round_trips(
        small in proptest::collection::vec(leaf(), 0..6),
        maybe in proptest::option::of(leaf()),
        named in proptest::collection::hash_map(".{0,6}", leaf(), 0..4),
    ) {
        let nest = Nest { small, maybe, named };
        let bytes = bincode::serialize(&nest).unwrap();
        prop_assert_eq!(bincode::deserialize::<Nest>(&bytes).unwrap(), nest);
    }
}
