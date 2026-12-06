use concerto_foundation::assets::content::{decode_content_asset, ContentAssetHeader};
use concerto_foundation::assets::{Asset, AssetId};
use serde::{Deserialize, Serialize};

#[derive(Asset, Serialize, Deserialize, PartialEq, Debug)]
struct Gear {
    teeth: u32,
}

#[derive(Asset, Serialize, Deserialize, PartialEq, Debug)]
#[asset(version = 3)]
struct Spring {
    coils: u32,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Wheel {
    spokes: u32,
    rim: u32,
}

impl Asset for Wheel {
    const VERSION: u32 = 3;
    const OLDEST_VERSION: u32 = 2;

    fn name() -> &'static str {
        "Wheel"
    }

    fn fix_up(&mut self, stored: u32) -> anyhow::Result<()> {
        self.rim = stored * 100;
        Ok(())
    }
}

fn content_asset(kind: &str, kind_version: u32, payload: &[u8]) -> Vec<u8> {
    let header = ContentAssetHeader {
        asset_id: AssetId::from_path("content/parts/thing.gasset"),
        references: Vec::new(),
        kind: kind.to_string(),
        kind_version,
        provenance: None,
        uncooked: None,
        derived: None,
        embedded: Vec::new(),
    };
    header.write(payload).unwrap()
}

struct Decode {
    name: &'static str,
    bytes: Vec<u8>,
    decode: fn(&[u8]) -> Result<String, String>,
    expected: Option<String>,
}

fn decoded<A: Asset + std::fmt::Debug>(bytes: &[u8]) -> Result<String, String> {
    decode_content_asset::<A>(bytes)
        .map(|decoded| format!("{:?}", decoded.1))
        .map_err(|err| format!("{err:#}"))
}

#[test]
fn a_payload_decodes_at_its_version_is_fixed_up_from_an_older_one_and_is_refused_otherwise() {
    let wheel = bincode::serialize(&Wheel { spokes: 36, rim: 1 }).unwrap();
    let cases = [
        Decode {
            name: "the version the derive's attribute names",
            bytes: content_asset(
                "Spring",
                3,
                &bincode::serialize(&Spring { coils: 5 }).unwrap(),
            ),
            decode: decoded::<Spring>,
            expected: Some(format!("{:?}", Spring { coils: 5 })),
        },
        Decode {
            name: "the current version is not fixed up",
            bytes: content_asset("Wheel", 3, &wheel),
            decode: decoded::<Wheel>,
            expected: Some(format!("{:?}", Wheel { spokes: 36, rim: 1 })),
        },
        Decode {
            name: "an older version is decoded, then fixed up",
            bytes: content_asset("Wheel", 2, &wheel),
            decode: decoded::<Wheel>,
            expected: Some(format!(
                "{:?}",
                Wheel {
                    spokes: 36,
                    rim: 200
                }
            )),
        },
        Decode {
            name: "an older version without a fix-up decodes as it is",
            bytes: content_asset(
                "Spring",
                2,
                &bincode::serialize(&Spring { coils: 5 }).unwrap(),
            ),
            decode: decoded::<Spring>,
            expected: Some(format!("{:?}", Spring { coils: 5 })),
        },
        Decode {
            name: "a version older than the oldest read",
            bytes: content_asset("Wheel", 1, &wheel),
            decode: decoded::<Wheel>,
            expected: None,
        },
        Decode {
            name: "a newer version",
            bytes: content_asset("Gear", 2, &bincode::serialize(&Gear { teeth: 1 }).unwrap()),
            decode: decoded::<Gear>,
            expected: None,
        },
        Decode {
            name: "another kind",
            bytes: content_asset(
                "Spring",
                3,
                &bincode::serialize(&Spring { coils: 1 }).unwrap(),
            ),
            decode: decoded::<Gear>,
            expected: None,
        },
    ];
    for case in cases {
        let outcome = (case.decode)(&case.bytes);
        assert_eq!(outcome.ok(), case.expected, "{}", case.name);
    }
}
