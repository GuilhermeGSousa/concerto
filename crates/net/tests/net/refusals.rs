use concerto_app::App;
use concerto_ecs::Component;
use concerto_foundation::assets::{
    AssetId,
    registry::{AssetEntry, AssetRegistry},
};
use concerto_net::{
    plugin::ReplicateApp,
    session::{Refusal, SessionEnd, SessionState},
};

use concerto_reflect::Reflect;

use crate::common::{ended, host, join, peers, run, state};

#[derive(Component, Reflect, Default)]
struct Extra {
    value: u8,
}

fn content(address: &str) -> AssetRegistry {
    let mut registry = AssetRegistry::new();
    registry.insert(AssetEntry {
        id: AssetId::from_path(address),
        address: address.into(),
        kind: "Scene".into(),
        provenance: None,
        embedded_in: None,
    });
    registry
}

struct Case {
    what: &'static str,
    host: fn(&mut App),
    joiner: fn(&mut App),
    seats: usize,
    refusal: Refusal,
}

#[test]
fn a_joiner_the_host_cannot_take_is_told_why_and_a_matching_one_is_welcomed() {
    let cases = [
        Case {
            what: "a joiner that replicates another type",
            host: |_| {},
            joiner: |app| {
                app.replicate::<Extra>();
            },
            seats: 3,
            refusal: Refusal::Types,
        },
        Case {
            what: "a joiner with other content",
            host: |app| {
                app.insert_resource(content("content/level/scene.gasset"));
            },
            joiner: |app| {
                app.insert_resource(content("content/other/scene.gasset"));
            },
            seats: 3,
            refusal: Refusal::Content,
        },
        Case {
            what: "a joiner beyond the last seat",
            host: |_| {},
            joiner: |_| {},
            seats: 0,
            refusal: Refusal::Full,
        },
    ];

    for case in cases {
        let mut hosted = host(case.seats, case.host);
        let mut joiner = join(&hosted.address, case.joiner);
        run(&mut [&mut hosted.app, &mut joiner], 6);

        assert_eq!(state(&mut joiner), SessionState::Offline, "{}", case.what);
        assert_eq!(
            ended(&joiner),
            [SessionEnd::Refused(case.refusal)],
            "{}",
            case.what
        );
        assert!(peers(&mut hosted.app).is_empty(), "{}", case.what);
        assert!(peers(&mut joiner).is_empty(), "{}", case.what);
    }

    let mut hosted = host(1, |app| {
        app.insert_resource(content("content/level/scene.gasset"));
    });
    let mut joiner = join(&hosted.address, |app| {
        app.insert_resource(content("content/level/scene.gasset"));
    });
    run(&mut [&mut hosted.app, &mut joiner], 6);

    assert_eq!(state(&mut joiner), SessionState::Live);
    assert_eq!(peers(&mut hosted.app).len(), 1);
    assert_eq!(peers(&mut joiner).len(), 1);
}
