use std::{thread, time::Duration};

use concerto_animation::{
    clip::{AnimationChanelOutput, AnimationChannel, AnimationClip},
    graph::AnimationGraph,
    message::ClipEnded,
    node::{
        state_machine::{AnimationFSMTrigger, AnimationStateMachine},
        AnimationClipNode,
    },
    player::{AnimationHandleComponent, AnimationPlayer},
    plugin::AnimationPlugin,
    pose::RootMotion,
    retarget::{PoseRetarget, RetargetChain, RetargetNode, RetargetRig},
    root::AnimationRootBone,
};
use concerto_app::{plugins::AssetManagerPlugin, schedule_groups::LateUpdate, App};
use concerto_ecs::{
    component::scene::SceneEntityRef,
    reflect::AppTypeRegistry,
    system::{executor::single_thread::SingleThreadedExecutor, schedule::Schedules},
    world::World,
    Entity,
};
use concerto_foundation::{
    assets::{asset_store::AssetStore, handle::AssetHandle, Asset, AssetId},
    time::Time,
    transform::Transform,
};
use concerto_mesh::{skeleton::SkeletonComponent, JointPose, Skeleton};
use concerto_motion_matching::{
    DataFactor, MatchMode, MotionDatabase, MotionMatchingNode, MotionMatchingPlugin,
};
use concerto_name::{name, Name};
use glam::{Mat4, Vec3};

use crate::lying::{lying_clip, lying_database, lying_skeleton, tall_lying_skeleton, LYING_RATE};

const LONGEST_FRAME: Duration = Duration::from_millis(250);

const NEAR: f32 = 0.05;

const ENTRY_FADE: f32 = 0.5;

const NEAR_ANGLE: f32 = 5.0 * std::f32::consts::PI / 180.0;

fn idle() -> Name {
    name!("idle")
}

fn getting_up() -> Name {
    name!("getting_up")
}

fn rig(skeleton: AssetHandle<Skeleton>) -> RetargetRig {
    RetargetRig::new()
        .with_skeleton(skeleton)
        .with_root("Hips")
        .with_chain(RetargetChain::new("head", "Head", "Head"))
        .with_chain(RetargetChain::new("left_hand", "LeftHand", "LeftHand"))
        .with_chain(RetargetChain::new("right_foot", "RightFoot", "RightFoot"))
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

fn model_hips(local: &[JointPose]) -> Mat4 {
    local[0].to_mat4() * local[1].to_mat4()
}

fn assert_near(played: Mat4, drawn: Mat4, what: &str) {
    let (_, played_rotation, played_position) = played.to_scale_rotation_translation();
    let (_, drawn_rotation, drawn_position) = drawn.to_scale_rotation_translation();
    assert!(
        played_position.distance(drawn_position) < NEAR,
        "{what}: the played hips sit at {played_position:?}, the drawn ones at {drawn_position:?}"
    );
    assert!(
        played_rotation.angle_between(drawn_rotation) < NEAR_ANGLE,
        "{what}: the played hips turn {:.1}° from the drawn ones",
        played_rotation.angle_between(drawn_rotation).to_degrees()
    );
}

struct Character {
    entity: Entity,
    bones: Vec<Entity>,
}

struct Played {
    frame: usize,
    cost: Option<f32>,
}

struct Stage {
    app: App,
    forward: PoseRetarget,
    source: Skeleton,
    database: MotionDatabase,
    clip: AssetHandle<AnimationClip>,
    machine: AssetHandle<AnimationGraph>,
    faded: AssetHandle<AnimationGraph>,
    target: AssetHandle<Skeleton>,
}

impl Stage {
    fn new() -> Self {
        let mut app = App::new();
        app.register_plugin(AssetManagerPlugin);
        app.insert_resource(Time::new());
        app.register_plugin(AnimationPlugin);
        app.register_plugin(MotionMatchingPlugin);
        let source = lying_skeleton();
        let target = tall_lying_skeleton();
        let world = app.main_mut().world_mut();
        world.register_component::<Transform>();
        let source_handle = insert(world, lying_skeleton());
        let target_handle = insert(world, tall_lying_skeleton());
        let clip = AssetHandle::<AnimationClip>::weak(AssetId::new());
        let mut database = lying_database();
        database.skeleton = source_handle.clone();
        database.entries[0].clip = clip.clone();
        let database_handle = insert(world, database.clone());
        let source_rig = rig(source_handle);
        let target_rig = rig(target_handle.clone());
        let forward = PoseRetarget::new(
            &source_rig.resolve(&source, None).unwrap(),
            &source,
            &target_rig.resolve(&target, None).unwrap(),
            &target,
        )
        .unwrap();
        let source_rig = insert(world, source_rig);
        let target_rig = insert(world, target_rig);
        let mut standing = AnimationClip::default();
        standing.add_channel(
            target.bone_ids[1],
            AnimationChannel::new(
                vec![0.0, 1.0],
                AnimationChanelOutput::Translation(vec![target.rest_pose[1].translation; 2]),
            ),
        );
        let standing = insert(world, standing);

        let matching = graph(
            &mut app,
            AnimationGraph::from_node(
                MotionMatchingNode::new(database_handle).with_mode(MatchMode::FromDrawnPose),
            ),
        );
        let retargeted = graph(
            &mut app,
            AnimationGraph::from_node(RetargetNode::new(matching, source_rig, target_rig)),
        );
        let standing = graph(
            &mut app,
            AnimationGraph::from_node(AnimationClipNode::new(standing)),
        );
        let machine = |fade: f32| {
            AnimationStateMachine::from_initial_state(idle(), standing.clone(), |transition| {
                transition.to(
                    getting_up(),
                    AnimationFSMTrigger::on_bool(name!("get_up"), true),
                    fade,
                );
            })
            .state(getting_up(), retargeted.clone(), |transition| {
                transition.to(idle(), AnimationFSMTrigger::on_message::<ClipEnded>(), 0.0);
            })
            .build()
        };
        let faded = graph(&mut app, AnimationGraph::from_node(machine(ENTRY_FADE)));
        let machine = graph(&mut app, AnimationGraph::from_node(machine(0.0)));
        Self {
            app,
            forward,
            source,
            database,
            clip,
            machine,
            faded,
            target: target_handle,
        }
    }

    fn world(&mut self) -> &mut World {
        self.app.main_mut().world_mut()
    }

    fn spawn(&mut self, bone_count: usize) -> Character {
        let machine = self.machine.clone();
        self.spawn_playing(machine, bone_count)
    }

    fn spawn_faded(&mut self, bone_count: usize) -> Character {
        let machine = self.faded.clone();
        self.spawn_playing(machine, bone_count)
    }

    fn spawn_playing(
        &mut self,
        machine: AssetHandle<AnimationGraph>,
        bone_count: usize,
    ) -> Character {
        let target = self.target.clone();
        let world = self.world();
        let bones: Vec<Entity> = (0..bone_count)
            .map(|_| world.spawn(Transform::IDENTITY))
            .collect();
        if let Some(root) = bones.first() {
            world.insert(AnimationRootBone::default(), *root);
        }
        let entity = world.spawn((
            AnimationPlayer::new(5),
            AnimationHandleComponent::new(machine),
            SkeletonComponent::new(
                target,
                bones.iter().copied().map(SceneEntityRef::Entity).collect(),
                None,
            ),
        ));
        Character { entity, bones }
    }

    fn add_clip(&mut self) {
        let id = self.clip.id();
        self.world()
            .get_resource_mut::<AssetStore<AnimationClip>>()
            .unwrap()
            .insert(id, lying_clip());
    }

    fn start(&mut self) {
        let world = self.world();
        let schedules = world.remove_resource::<Schedules>().unwrap();
        let compiled = schedules.compile::<SingleThreadedExecutor>(world);
        world.insert_resource(compiled);
        self.advance(0.0);
        self.advance(0.0);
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

    fn lay(&mut self, character: &Character, frame: usize) -> Mat4 {
        let local = self
            .database
            .pose(frame, &self.source, &[&lying_clip()])
            .unwrap();
        let mut drawn = vec![JointPose::IDENTITY; local.len()];
        self.forward.retarget_into(&local, &mut drawn).unwrap();
        let world = self.world();
        for (bone, joint) in character.bones.iter().zip(&drawn) {
            *world
                .get_component_for_entity_mut::<Transform>(*bone)
                .unwrap() = Transform::from_translation_rotation_scale(
                joint.translation,
                joint.rotation,
                joint.scale,
            );
        }
        model_hips(&drawn)
    }

    fn get_up(&mut self, character: &Character, value: bool) {
        self.world()
            .get_component_for_entity_mut::<AnimationPlayer>(character.entity)
            .unwrap()
            .set_bool_param(name!("get_up"), value);
    }

    fn in_state(&mut self, character: &Character, state: Name) -> bool {
        let world = self.world();
        let graphs = world.get_resource::<AssetStore<AnimationGraph>>().unwrap();
        world
            .get_component_for_entity::<AnimationPlayer>(character.entity)
            .unwrap()
            .in_state(graphs, &state)
    }

    fn played(&mut self, character: &Character) -> Played {
        let world = self.world();
        let graphs = world.get_resource::<AssetStore<AnimationGraph>>().unwrap();
        let mut played = None;
        world
            .get_component_for_entity::<AnimationPlayer>(character.entity)
            .unwrap()
            .for_each_state::<MotionMatchingNode>(graphs, |_, state, _| {
                played = state.drawn_match().map(|matched| Played {
                    frame: state.frame(),
                    cost: matched.cost,
                });
            });
        played.expect("the node matched")
    }

    fn data_factor(&mut self, character: &Character) -> f32 {
        self.world()
            .get_component_for_entity::<AnimationPlayer>(character.entity)
            .unwrap()
            .attributes()
            .get::<DataFactor>(0)
            .0
    }

    fn root_motion(&mut self, character: &Character) -> RootMotion {
        self.world()
            .get_component_for_entity::<AnimationRootBone>(character.bones[0])
            .unwrap()
            .root_motion
    }

    fn simulation_travel(&self, frame: usize, seconds: f32) -> Vec3 {
        let from = self.database.simulation_bone(frame).unwrap();
        let to = self.database.simulation_bone(frame + 1).unwrap();
        let velocity = (to.translation - from.translation) * LYING_RATE;
        from.rotation.inverse() * velocity * seconds * self.forward.scale()
    }

    fn played_hips(&mut self, character: &Character) -> Mat4 {
        let world = self.world();
        let local: Vec<JointPose> = character
            .bones
            .iter()
            .map(|bone| {
                let transform = world.get_component_for_entity::<Transform>(*bone).unwrap();
                JointPose {
                    translation: transform.translation,
                    rotation: transform.rotation,
                    scale: transform.scale,
                }
            })
            .collect();
        model_hips(&local)
    }

    fn seconds_to_end(&self, frame: usize) -> f32 {
        (self.database.frame_count().unwrap() - 1 - frame) as f32 / LYING_RATE
    }
}

#[test]
fn a_drawn_pose_is_matched_once_on_entering_and_its_entry_plays_to_its_end() {
    let mut stage = Stage::new();
    let late = stage.spawn(5);
    let lying = stage.spawn(5);
    let bodiless = stage.spawn(0);
    let faded = stage.spawn_faded(5);
    stage.start();

    stage.lay(&late, 30);
    stage.get_up(&late, true);
    stage.advance(0.0);
    stage.get_up(&late, false);
    assert!(stage.in_state(&late, getting_up()));
    let drawn = stage.lay(&late, 30);
    stage.add_clip();
    stage.advance(0.0);
    assert_near(
        stage.played_hips(&late),
        drawn,
        "with its clips loaded after it was entered",
    );

    let drawn = stage.lay(&lying, 30);
    stage.get_up(&lying, true);
    stage.advance(0.0);
    stage.get_up(&lying, false);
    assert!(stage.in_state(&lying, getting_up()));
    assert_near(stage.played_hips(&lying), drawn, "on entering");
    let matched = stage.played(&lying);
    assert!(matched.cost.is_some());
    assert_eq!(stage.data_factor(&lying), 1.0, "it asks for root motion");
    let to_end = stage.seconds_to_end(matched.frame);
    stage.advance(to_end - 0.05);
    assert!(
        stage.in_state(&lying, getting_up()),
        "the get-up plays until its entry's last frame"
    );
    let travel = stage.simulation_travel(matched.frame, to_end - 0.05);
    assert!(
        stage.root_motion(&lying).translation.distance(travel) < NEAR,
        "the get-up moves the root as its simulation bone travels, read from the way that bone faces: {:?} for {travel:?}",
        stage.root_motion(&lying).translation
    );
    stage.advance(0.1);
    assert_eq!(
        stage.data_factor(&lying),
        1.0,
        "it asks for root motion while it holds its last frame"
    );
    stage.advance(0.0);
    assert!(
        stage.in_state(&lying, idle()),
        "ClipEnded at the entry's end leaves the state"
    );
    assert_eq!(
        stage.data_factor(&lying),
        0.0,
        "back in idle it asks for none"
    );

    let drawn = stage.lay(&lying, 60);
    stage.get_up(&lying, true);
    stage.advance(0.0);
    stage.get_up(&lying, false);
    assert!(stage.in_state(&lying, getting_up()));
    assert_near(stage.played_hips(&lying), drawn, "on entering again");

    stage.get_up(&bodiless, true);
    stage.advance(0.0);
    stage.get_up(&bodiless, false);
    let first = stage.played(&bodiless);
    assert_eq!(
        first.frame, 0,
        "with no bones to read it plays the first frame"
    );
    assert!(first.cost.is_none());
    let to_end = stage.seconds_to_end(0);
    stage.advance(to_end + 0.1);
    stage.advance(0.0);
    assert!(stage.in_state(&bodiless, idle()), "and still ends");

    stage.lay(&faded, 30);
    stage.get_up(&faded, true);
    stage.advance(0.0);
    stage.get_up(&faded, false);
    let entered = stage.played(&faded).frame;
    stage.advance(0.3);
    assert_eq!(
        stage.played(&faded).frame,
        entered,
        "it holds the matched frame while its state fades in"
    );
    stage.advance(0.3);
    assert_eq!(
        stage.played(&faded).frame,
        entered,
        "up to the update its state reaches full weight"
    );
    stage.advance(0.2);
    assert!(
        stage.played(&faded).frame > entered,
        "then it plays, from frame {entered}"
    );
}
