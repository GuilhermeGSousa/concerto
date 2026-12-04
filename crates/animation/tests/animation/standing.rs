use std::{thread, time::Duration};

use concerto_animation::{
    clip::{AnimationChanelOutput, AnimationChannel, AnimationClip},
    graph::AnimationGraph,
    message::Stood,
    node::{
        AnimationClipNode, StandingNode,
        state_machine::{AnimationFSMTrigger, AnimationStateMachine},
    },
    player::{AnimationHandleComponent, AnimationPlayer},
    plugin::AnimationPlugin,
    root::AnimationRootBone,
};
use concerto_app::{App, plugins::AssetManagerPlugin, schedule_groups::LateUpdate};
use concerto_ecs::{
    Entity, ResMut,
    component::scene::SceneEntityRef,
    reflect::AppTypeRegistry,
    resource::Resource,
    signal::{On, listener::IntoListener},
    system::{executor::single_thread::SingleThreadedExecutor, schedule::Schedules},
    world::World,
};
use concerto_foundation::{
    assets::{Asset, AssetId, asset_store::AssetStore, handle::AssetHandle},
    time::Time,
    transform::Transform,
};
use concerto_mesh::skeleton::{JointPose, Skeleton, SkeletonComponent};
use concerto_name::{Name, name};
use glam::{Mat4, Quat, Vec3};
use uuid::Uuid;

const LONGEST_FRAME: Duration = Duration::from_millis(250);

#[derive(Default, Resource)]
struct HeardStood(u32);

fn hear_stood(_: On<Stood>, mut heard: ResMut<HeardStood>) {
    heard.0 += 1;
}

fn rising() -> Name {
    name!("rising")
}

fn stood() -> Name {
    name!("stood")
}

fn skeleton() -> Skeleton {
    Skeleton::new(
        vec![Mat4::IDENTITY; 3],
        vec![None, Some(0), Some(1)],
        vec!["root".into(), "Hips".into(), "chest".into()],
        vec![
            JointPose::IDENTITY,
            JointPose {
                translation: Vec3::Y,
                ..JointPose::IDENTITY
            },
            JointPose {
                translation: Vec3::Y * 0.5,
                ..JointPose::IDENTITY
            },
        ],
        vec![Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3)],
    )
    .unwrap()
}

fn get_up_clip() -> AnimationClip {
    let mut clip = AnimationClip::default();
    clip.add_channel(
        Uuid::from_u128(1),
        AnimationChannel::new(
            vec![0.0, 2.5, 3.0],
            AnimationChanelOutput::Translation(vec![Vec3::ZERO, Vec3::X * 2.5, Vec3::X * 2.5]),
        ),
    );
    clip.add_channel(
        Uuid::from_u128(2),
        AnimationChannel::new(
            vec![0.0, 0.5, 1.0, 3.0],
            AnimationChanelOutput::Translation(
                [0.2, 0.2, 1.0, 1.0]
                    .map(|height| Vec3::new(0.0, height, 0.0))
                    .to_vec(),
            ),
        ),
    );
    clip.add_channel(
        Uuid::from_u128(2),
        AnimationChannel::new(
            vec![0.0, 1.5, 2.0, 3.0],
            AnimationChanelOutput::Rotation(
                [0.8, 0.8, 0.0, 0.0].map(Quat::from_rotation_x).to_vec(),
            ),
        ),
    );
    clip
}

fn insert<T: Asset>(world: &mut World, asset: T) -> AssetHandle<T> {
    let id = AssetId::new();
    world
        .get_resource_mut::<AssetStore<T>>()
        .unwrap()
        .insert(id, asset);
    AssetHandle::weak(id)
}

fn graph(app: &mut App, mut graph: AnimationGraph) -> AssetHandle<AnimationGraph> {
    {
        let registry = app.get_resource::<AppTypeRegistry>().unwrap().read();
        graph.make_live(&registry, None).unwrap();
    }
    insert(app.main_mut().world_mut(), graph)
}

struct Stage {
    app: App,
    character: Entity,
    hips: Entity,
}

impl Stage {
    fn new() -> Self {
        let mut app = App::new();
        app.register_plugin(AssetManagerPlugin);
        app.insert_resource(Time::new());
        app.insert_resource(HeardStood::default());
        app.register_plugin(AnimationPlugin);
        let world = app.main_mut().world_mut();
        world.register_component::<Transform>();
        let skeleton = insert(world, skeleton());
        let clip = insert(world, get_up_clip());
        let mut getting_up = AnimationGraph::new();
        getting_up
            .result_node()
            .input(
                StandingNode::new("Hips")
                    .with_upper("chest")
                    .with_max_speed(0.3),
            )
            .input(AnimationClipNode::new(clip));
        let getting_up = graph(&mut app, getting_up);
        let standing = graph(&mut app, AnimationGraph::new());
        let machine =
            AnimationStateMachine::from_initial_state(rising(), getting_up, |transition| {
                transition.to(stood(), AnimationFSMTrigger::on_message::<Stood>(), 0.0);
            })
            .state(stood(), standing, |_| {})
            .build();
        let machine = graph(&mut app, AnimationGraph::from_node(machine));
        let world = app.main_mut().world_mut();
        let root = world.spawn((Transform::IDENTITY, AnimationRootBone::default()));
        let hips = world.spawn(Transform::IDENTITY);
        let chest = world.spawn(Transform::IDENTITY);
        let character = world.spawn((
            AnimationPlayer::new(1),
            AnimationHandleComponent::new(machine),
            SkeletonComponent::new(
                skeleton,
                vec![
                    SceneEntityRef::Entity(root),
                    SceneEntityRef::Entity(hips),
                    SceneEntityRef::Entity(chest),
                ],
                None,
            ),
            hear_stood.into_listener(),
        ));
        let mut stage = Self {
            app,
            character,
            hips,
        };
        let world = stage.world();
        let schedules = world.remove_resource::<Schedules>().unwrap();
        let compiled = schedules.compile::<SingleThreadedExecutor>(world);
        world.insert_resource(compiled);
        stage.advance(0.0);
        stage.advance(0.0);
        stage
    }

    fn world(&mut self) -> &mut World {
        self.app.main_mut().world_mut()
    }

    fn advance(&mut self, seconds: f32) {
        let world = self.world();
        let time = world.get_resource_mut::<Time>().unwrap();
        time.set_time_scale(seconds / LONGEST_FRAME.as_secs_f32());
        if seconds > 0.0 {
            thread::sleep(LONGEST_FRAME + Duration::from_millis(10));
        }
        time.update();
        world.run_schedule(LateUpdate);
    }

    fn in_state(&mut self, state: Name) -> bool {
        let character = self.character;
        let world = self.world();
        let graphs = world.get_resource::<AssetStore<AnimationGraph>>().unwrap();
        world
            .get_component_for_entity::<AnimationPlayer>(character)
            .unwrap()
            .in_state(graphs, &state)
    }

    fn hips_height(&mut self) -> f32 {
        let hips = self.hips;
        self.world()
            .get_component_for_entity::<Transform>(hips)
            .unwrap()
            .translation
            .y
    }

    fn heard(&mut self) -> u32 {
        self.world().get_resource::<HeardStood>().unwrap().0
    }
}

#[test]
fn a_standing_node_passes_its_pose_through_and_raises_stood_once_the_joint_stands_still() {
    let mut stage = Stage::new();

    stage.advance(0.5);
    assert!(
        (stage.hips_height() - 0.2).abs() < 1e-3,
        "the node passes its input's pose through, the hips are at {}",
        stage.hips_height()
    );
    stage.advance(0.45);
    assert!(
        stage.hips_height() > 0.85,
        "the hips are above standing height, at {}",
        stage.hips_height()
    );
    stage.advance(0.0);
    stage.advance(0.0);
    assert!(
        stage.in_state(rising()),
        "hips still rising through standing height have not stood"
    );
    assert_eq!(stage.heard(), 0);

    stage.advance(0.25);
    stage.advance(0.25);
    stage.advance(0.0);
    stage.advance(0.0);
    assert!(
        stage.in_state(rising()),
        "hips still at standing height under a trunk that leans have not stood"
    );
    assert_eq!(stage.heard(), 0);

    stage.advance(0.3);
    stage.advance(0.3);
    stage.advance(0.0);
    stage.advance(0.0);
    assert!(
        stage.in_state(rising()),
        "a pose standing upright while its root still travels has not stood"
    );
    assert_eq!(stage.heard(), 0);

    stage.advance(0.3);
    stage.advance(0.3);
    stage.advance(0.2);
    stage.advance(0.0);
    stage.advance(0.0);
    assert!(
        stage.in_state(stood()),
        "Stood leaves the state once the pose stands still at standing height under an upright trunk"
    );
    assert_eq!(
        stage.heard(),
        1,
        "Stood is raised once and triggered on the character"
    );
}
