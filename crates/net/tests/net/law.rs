use concerto_app::App;
use concerto_net::{memory::Faults, replicated::Replicated};
use proptest::prelude::*;

use crate::common::{Armor, Health, get, host, join, label, labelled, run, world};

const NAMES: [&str; 5] = ["a", "b", "c", "d", "e"];

#[derive(Clone, Debug)]
enum Change {
    Spawn(usize),
    Despawn(usize),
    Hurt { who: usize, points: u32 },
    Arm { who: usize, plates: Vec<f32> },
    Disarm(usize),
}

fn change() -> impl Strategy<Value = Change> {
    let who = 0..NAMES.len();
    prop_oneof![
        who.clone().prop_map(Change::Spawn),
        who.clone().prop_map(Change::Despawn),
        (who.clone(), any::<u32>()).prop_map(|(who, points)| Change::Hurt { who, points }),
        (who.clone(), proptest::collection::vec(-10.0f32..10.0, 0..4))
            .prop_map(|(who, plates)| Change::Arm { who, plates }),
        who.prop_map(Change::Disarm),
    ]
}

fn make(app: &mut App, change: Change) {
    match change {
        Change::Spawn(who) => {
            if labelled(app, NAMES[who]).is_none() {
                world(app).spawn((Replicated, label(NAMES[who]), Health::default()));
            }
        }
        Change::Despawn(who) => {
            if let Some(entity) = labelled(app, NAMES[who]) {
                world(app).despawn(entity);
            }
        }
        Change::Hurt { who, points } => {
            if let Some(entity) = labelled(app, NAMES[who]) {
                world(app)
                    .get_component_for_entity_mut::<Health>(entity)
                    .expect("every spawned entity has Health")
                    .points = points;
            }
        }
        Change::Arm { who, plates } => {
            if let Some(entity) = labelled(app, NAMES[who]) {
                world(app).insert(Armor { plates }, entity);
            }
        }
        Change::Disarm(who) => {
            if let Some(entity) = labelled(app, NAMES[who]) {
                world(app).remove_component::<Armor>(entity);
            }
        }
    }
}

#[derive(Debug, PartialEq)]
struct Seen {
    name: &'static str,
    health: Option<u32>,
    armor: Option<Vec<f32>>,
}

fn seen(app: &mut App) -> Vec<Seen> {
    let mut seen = Vec::new();
    for name in NAMES {
        if labelled(app, name).is_some() {
            seen.push(Seen {
                name,
                health: get::<Health>(app, name).map(|health| health.points),
                armor: get::<Armor>(app, name).map(|armor| armor.plates),
            });
        }
    }
    seen
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn a_joiner_there_throughout_and_one_that_joins_late_both_equal_the_host(
        changes in proptest::collection::vec(change(), 1..40),
        seed in any::<u64>(),
        lose_one_in in 0..4u32,
        delay_one_in in 0..4u32,
    ) {
        let mut hosted = host(3, |_| {});
        hosted.address.set_faults(Faults { seed, lose_one_in, delay_one_in });
        let mut early = join(&hosted.address, |_| {});
        run(&mut [&mut hosted.app, &mut early], 4);

        for change in changes {
            make(&mut hosted.app, change);
            run(&mut [&mut hosted.app, &mut early], 1);
        }
        let mut late = join(&hosted.address, |_| {});
        hosted.address.set_faults(Faults::default());
        run(&mut [&mut hosted.app, &mut early, &mut late], 8);

        let expected = seen(&mut hosted.app);
        prop_assert_eq!(seen(&mut early), &expected[..]);
        prop_assert_eq!(seen(&mut late), &expected[..]);
    }
}
