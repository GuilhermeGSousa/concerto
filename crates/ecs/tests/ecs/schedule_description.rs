use std::any::type_name;

use concerto_ecs::{
    CommandQueue, Component, IntoSetConfig, IntoSystemConfig, Query, Res, Resource, SystemSet,
    SystemTag, TagFilter, World,
    resource::ResMut,
    system::{
        description::{
            AccessDescription, ConflictDescription, ConstraintDescription, ConstraintSide,
            ScheduleDescription, ScheduleTarget, SetDescription, SystemDescription,
        },
        executor::single_thread::SingleThreadedExecutor,
        schedule::{ScheduleLabel, Schedules},
    },
};

#[derive(ScheduleLabel, Clone, PartialEq, Eq, Hash, Debug)]
struct Described;

#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
enum Phase {
    Early,
    Late,
}

#[derive(SystemTag, Clone, PartialEq, Eq, Hash, Debug)]
struct Dropped;

#[derive(Resource, Default)]
struct Score;

#[derive(Resource, Default)]
struct Tally;

#[derive(Component)]
struct Health;

fn reads_score(_: Res<Score>) {}

fn writes_score(_: ResMut<Score>) {}

fn writes_health(_: Query<&mut Health>) {}

fn reads_health(_: Query<&Health>) {}

fn link_a(_: CommandQueue) {}

fn link_b() {}

fn tagged_out(_: ResMut<Tally>) {}

fn reads_everything(_: &World) {}

fn in_both() {}

fn name_of<T>(_: T) -> &'static str {
    type_name::<T>()
}

fn schedules() -> Schedules {
    let mut schedules = Schedules::default();
    schedules.configure_sets(Described, (Phase::Early, Phase::Late).chain());
    schedules.add_system(Described, reads_score.in_set(Phase::Early));
    schedules.add_system(Described, writes_score.in_set(Phase::Late));
    schedules.add_system(Described, writes_health.after(reads_score));
    schedules.add_system(Described, reads_health.before(Phase::Late));
    schedules.add_system(Described, (link_a, link_b).chain());
    schedules.add_system(Described, tagged_out.tagged(Dropped));
    schedules.add_system(Described, reads_everything);
    schedules.add_system(Described, in_both.in_set(Phase::Early).in_set(Phase::Late));
    schedules
}

fn without_dropped() -> TagFilter {
    TagFilter {
        include: Vec::new(),
        exclude: vec![Dropped.intern()],
    }
}

fn system(
    name: &'static str,
    sets: &[usize],
    access: AccessDescription,
    position: usize,
) -> SystemDescription {
    SystemDescription {
        name,
        sets: sets.to_vec(),
        tags: Vec::new(),
        access,
        admitted: true,
        position,
    }
}

fn reads(name: &'static str) -> AccessDescription {
    AccessDescription {
        reads: vec![name],
        ..AccessDescription::default()
    }
}

fn writes(name: &'static str) -> AccessDescription {
    AccessDescription {
        writes: vec![name],
        ..AccessDescription::default()
    }
}

fn constraint(
    earlier: ScheduleTarget,
    later: ScheduleTarget,
    declared_on: ConstraintSide,
) -> ConstraintDescription {
    ConstraintDescription {
        earlier,
        later,
        declared_on,
    }
}

fn conflict(earlier: usize, later: usize, constrained: bool) -> ConflictDescription {
    ConflictDescription {
        earlier,
        later,
        constrained,
    }
}

#[test]
fn a_described_schedule_lists_its_systems_sets_constraints_and_conflicts() {
    let mut world = World::new();
    let compiled =
        schedules().compile_described::<SingleThreadedExecutor>(&mut world, &without_dropped());
    let described: Vec<_> = compiled.descriptions().collect();
    assert_eq!(described.len(), 1);
    assert_eq!(described[0].label, Described.intern());

    let score = type_name::<Score>();
    let health = type_name::<Health>();
    let nothing = AccessDescription::default;
    let expected = ScheduleDescription {
        systems: vec![
            system(name_of(reads_score), &[0], reads(score), 0),
            system(name_of(writes_score), &[1], writes(score), 6),
            system(name_of(writes_health), &[], writes(health), 1),
            system(name_of(reads_health), &[], reads(health), 2),
            system(name_of(link_a), &[], nothing(), 3),
            system(name_of(link_b), &[], nothing(), 8),
            SystemDescription {
                tags: vec!["Dropped".to_owned()],
                admitted: false,
                ..system(name_of(tagged_out), &[], writes(type_name::<Tally>()), 4)
            },
            system(
                name_of(reads_everything),
                &[],
                AccessDescription {
                    reads_world: true,
                    ..nothing()
                },
                7,
            ),
            system(name_of(in_both), &[0, 1], nothing(), 5),
        ],
        sets: vec![
            SetDescription {
                name: "Early".to_owned(),
                members: vec![0, 8],
            },
            SetDescription {
                name: "Late".to_owned(),
                members: vec![1, 8],
            },
        ],
        constraints: vec![
            constraint(
                ScheduleTarget::System(0),
                ScheduleTarget::System(2),
                ConstraintSide::Later,
            ),
            constraint(
                ScheduleTarget::System(3),
                ScheduleTarget::Set(1),
                ConstraintSide::Earlier,
            ),
            constraint(
                ScheduleTarget::System(4),
                ScheduleTarget::System(5),
                ConstraintSide::Later,
            ),
            constraint(
                ScheduleTarget::Set(0),
                ScheduleTarget::Set(1),
                ConstraintSide::Later,
            ),
        ],
        conflicts: vec![
            conflict(0, 1, true),
            conflict(2, 3, false),
            conflict(1, 7, false),
            conflict(2, 7, false),
            conflict(6, 7, false),
        ],
    };
    assert_eq!(*described[0].description, expected);

    let mut world = World::new();
    let filtered =
        schedules().compile_filtered::<SingleThreadedExecutor>(&mut world, &without_dropped());
    let stand_in = &filtered.get(Described).unwrap().description().systems[6];
    assert!(!stand_in.admitted);
    assert_eq!(stand_in.access, nothing());
}
