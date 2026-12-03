use std::{thread, time::Duration};

use concerto_animation::{
    attribute::{PoseAttribute, PoseAttributes},
    clip::{AnimationChanelOutput, AnimationChannel, AnimationClip},
    drive::drive_animation_players,
    evaluation::{AnimationGraphContext, DriveContext},
    event::{AnimationEvent, AnimationSignal},
    graph::{AnimationGraph, AnimationNodeIndex},
    mask::{BoneMask, BoneMaskBranch},
    node::{
        AdditiveNode, AnimationClipNode, AnimationNode, BlendNode, EditorAnimationNode, InputSlots,
        LayerNode, ReflectAnimationNode,
        state_machine::{AnimationFSMTrigger, AnimationStateMachine},
    },
    player::{AnimationHandleComponent, AnimationPlayer},
    plugin::{AnimationAppExt, AnimationPlugin},
    pose::{AnimationFrame, EvaluatedFrame, FramePool},
    transition::TransitionBlender,
};
use concerto_app::{App, plugins::AssetManagerPlugin, schedule_groups::LateUpdate};
use concerto_ecs::{
    Entity, IntoSystem, System,
    component::scene::SceneEntityRef,
    reflect::AppTypeRegistry,
    resource::{ResMut, Resource},
    signal::{
        On,
        listener::{IntoListener, Listener},
    },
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
use concerto_reflect::Reflect;
use glam::{Mat4, Quat, Vec3};
use uuid::Uuid;

#[derive(Resource, Default)]
struct Heard(usize);

const BONES: usize = 3;
const ALL_BONES: [usize; BONES] = [0, 1, 2];
const LONGEST_FRAME: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Amount(pub(crate) f32);

impl PoseAttribute for Amount {
    fn neutral() -> Self {
        Amount(0.0)
    }

    fn blend(&mut self, self_weight: f32, other: &Self, other_weight: f32) {
        let total = self_weight + other_weight;
        if total > 0.0 {
            self.0 = (self.0 * self_weight + other.0 * other_weight) / total;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SeenBones(f32);

impl PoseAttribute for SeenBones {
    fn neutral() -> Self {
        SeenBones(0.0)
    }

    fn blend(&mut self, self_weight: f32, other: &Self, other_weight: f32) {
        let total = self_weight + other_weight;
        if total > 0.0 {
            self.0 = (self.0 * self_weight + other.0 * other_weight) / total;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct DriveWeight(f32);

impl PoseAttribute for DriveWeight {
    fn neutral() -> Self {
        DriveWeight(0.0)
    }

    fn blend(&mut self, _: f32, other: &Self, _: f32) {
        self.0 = self.0.max(other.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct UpdateWeight(f32);

impl PoseAttribute for UpdateWeight {
    fn neutral() -> Self {
        UpdateWeight(0.0)
    }

    fn blend(&mut self, _: f32, other: &Self, _: f32) {
        self.0 = self.0.max(other.0);
    }
}

#[derive(Default)]
struct Played {
    elapsed: f32,
    weight: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Push {
    target: f32,
    force: f32,
}

impl PoseAttribute for Push {
    fn neutral() -> Self {
        Push {
            target: 0.0,
            force: 0.0,
        }
    }

    fn blend(&mut self, self_weight: f32, other: &Self, other_weight: f32) {
        let total = self_weight + other_weight;
        if total > 0.0 {
            self.target = (self.target * self_weight + other.target * other_weight) / total;
            self.force = (self.force * self_weight + other.force * other_weight) / total;
        }
    }

    fn frozen(&self) -> Self {
        Push {
            target: self.target,
            force: 0.0,
        }
    }
}

#[derive(Default, Reflect)]
#[reflect(AnimationNode)]
struct SetAmount {
    value: f32,
    rate: f32,
    bones: Vec<usize>,
    weight_on: Option<usize>,
}

impl SetAmount {
    fn on(value: f32, bones: &[usize]) -> Self {
        Self {
            value,
            rate: 0.0,
            bones: bones.to_vec(),
            weight_on: None,
        }
    }

    fn rising(mut self, rate: f32) -> Self {
        self.rate = rate;
        self
    }

    fn reporting_weight_on(mut self, bone: usize) -> Self {
        self.weight_on = Some(bone);
        self
    }

    fn write(&self, elapsed: f32, output: &mut AnimationFrame) {
        let bone_count = output.len();
        let value = self.value + self.rate * elapsed;
        let amounts = output.attributes_mut().channel_mut::<Amount>(bone_count);
        for bone in &self.bones {
            amounts[*bone] = Amount(value);
        }
        let pushes = output.attributes_mut().channel_mut::<Push>(bone_count);
        for bone in &self.bones {
            pushes[*bone] = Push {
                target: value,
                force: value,
            };
        }
    }
}

impl AnimationNode for SetAmount {
    type State = Played;
    type CreateInput = ();
    type UpdateInput = ();
    type EvaluateInput = ();
    type DriveInput = ();

    fn create_state(&self, _: &(), _: &AnimationGraphContext<'_>) -> Played {
        Played::default()
    }

    fn update(
        &self,
        played: &mut Played,
        delta_time: f32,
        _: &(),
        context: &mut AnimationGraphContext<'_>,
    ) {
        played.elapsed += delta_time;
        played.weight = context.weight();
    }

    fn evaluate(
        &self,
        played: &mut Played,
        _: &(),
        _: &AnimationGraphContext<'_>,
        _: &[Uuid],
        evaluated_inputs: &[EvaluatedFrame],
        _: &mut FramePool,
        output: &mut AnimationFrame,
    ) {
        if let Some(input) = evaluated_inputs.first() {
            output.copy_from(&input.frame);
        }
        self.write(played.elapsed, output);
    }

    fn drive(
        &self,
        played: &mut Played,
        _: &(),
        context: &mut DriveContext<'_>,
        bone_ids: &[Uuid],
        inputs: &[EvaluatedFrame],
        _: &mut FramePool,
        output: &mut AnimationFrame,
    ) {
        if let Some(input) = inputs.first() {
            output.attributes_mut().copy_from(input.frame.attributes());
        }
        self.write(played.elapsed, output);
        let seen = context
            .skeleton()
            .filter(|skeleton| *skeleton.bone_ids == *bone_ids)
            .map_or(0.0, |_| bone_ids.len() as f32);
        let bone_count = output.len();
        output
            .attributes_mut()
            .channel_mut::<SeenBones>(bone_count)
            .fill(SeenBones(seen));
        if let Some(bone) = self.weight_on {
            output
                .attributes_mut()
                .channel_mut::<DriveWeight>(bone_count)[bone] = DriveWeight(context.weight());
            output
                .attributes_mut()
                .channel_mut::<UpdateWeight>(bone_count)[bone] = UpdateWeight(played.weight);
        }
    }

    fn reset(&self, played: &mut Played) {
        *played = Played::default();
    }
}

impl EditorAnimationNode for SetAmount {
    fn input_slots(&self) -> InputSlots {
        InputSlots::Fixed(vec![name!("pose")])
    }
}

fn standing(height: f32) -> JointPose {
    JointPose {
        translation: Vec3::new(0.0, height, 0.0),
        ..JointPose::IDENTITY
    }
}

fn skeleton() -> Skeleton {
    Skeleton::new(
        vec![Mat4::IDENTITY; BONES],
        vec![None, Some(0), Some(1)],
        vec!["root".into(), "spine".into(), "arm".into()],
        vec![standing(1.0), standing(0.5), standing(0.5)],
        (0..BONES as u128).map(Uuid::from_u128).collect(),
    )
    .unwrap()
}

fn moving_clip() -> AnimationClip {
    let mut clip = AnimationClip::default();
    clip.add_channel(
        Uuid::from_u128(1),
        AnimationChannel::new(
            vec![0.0, 10.0],
            AnimationChanelOutput::from_translation(
                [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]].into_iter(),
            ),
        ),
    );
    clip
}

struct Stage {
    app: App,
    skeleton: AssetHandle<Skeleton>,
    clip: AssetHandle<AnimationClip>,
}

impl Stage {
    fn new() -> Self {
        let mut app = App::new();
        app.register_plugin(AssetManagerPlugin);
        app.insert_resource(Time::new());
        app.register_plugin(AnimationPlugin);
        app.register_animation_node::<SetAmount>();
        app.main_mut().world_mut().register_component::<Transform>();
        let mut stage = Self {
            app,
            skeleton: AssetHandle::default(),
            clip: AssetHandle::default(),
        };
        stage.skeleton = stage.insert(skeleton());
        stage.clip = stage.insert(moving_clip());
        stage
    }

    fn world(&mut self) -> &mut World {
        self.app.main_mut().world_mut()
    }

    fn insert<T: Asset>(&mut self, asset: T) -> AssetHandle<T> {
        let id = AssetId::new();
        self.world()
            .get_resource_mut::<AssetStore<T>>()
            .unwrap()
            .insert(id, asset);
        AssetHandle::weak(id)
    }

    fn graph(&mut self, mut graph: AnimationGraph) -> AssetHandle<AnimationGraph> {
        {
            let registry = self.app.get_resource::<AppTypeRegistry>().unwrap().read();
            graph.make_live(&registry, None).unwrap();
        }
        self.insert(graph)
    }

    fn clip_node(&self) -> AnimationClipNode {
        AnimationClipNode::new(self.clip.clone())
    }

    fn player(&mut self, graph: AnimationGraph) -> Entity {
        let graph = self.graph(graph);
        let skeleton = self.skeleton.clone();
        let world = self.world();
        let bones = (0..BONES)
            .map(|_| SceneEntityRef::Entity(world.spawn(Transform::IDENTITY)))
            .collect();
        world.spawn((
            AnimationPlayer::new(BONES),
            AnimationHandleComponent::new(graph),
            SkeletonComponent::new(skeleton, bones, None),
        ))
    }

    fn machine(
        &mut self,
        from: AnimationGraph,
        to: AnimationGraph,
        blender: TransitionBlender,
        blend_time: f32,
    ) -> Entity {
        let from = self.graph(from);
        let to = self.graph(to);
        let machine =
            AnimationStateMachine::from_initial_state(name!("from"), from, |transition| {
                transition.to(
                    name!("to"),
                    AnimationFSMTrigger::on_bool(name!("go"), true),
                    blend_time,
                );
            })
            .state(name!("to"), to, |_| {})
            .blender(blender)
            .build();
        self.player(AnimationGraph::from_node(machine))
    }

    fn start(&mut self) {
        let world = self.world();
        let schedules = world.remove_resource::<Schedules>().unwrap();
        let compiled = schedules.compile::<SingleThreadedExecutor>(world);
        world.insert_resource(compiled);
        world.run_schedule(LateUpdate);
        world.run_schedule(LateUpdate);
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

    fn set_param(&mut self, player: Entity, key: Name, value: bool) {
        self.world()
            .get_component_for_entity_mut::<AnimationPlayer>(player)
            .unwrap()
            .set_bool_param(key, value);
    }

    fn set_weight(&mut self, player: Entity, node: AnimationNodeIndex, weight: f32) {
        self.world()
            .get_component_for_entity_mut::<AnimationPlayer>(player)
            .unwrap()
            .set_node_weight(&node, weight);
    }

    fn there_and_back(
        &mut self,
        there: AnimationGraph,
        back: AnimationGraph,
        blend_time: f32,
    ) -> Entity {
        let there = self.graph(there);
        let back = self.graph(back);
        let machine = AnimationStateMachine::from_initial_state(name!("a"), there, |transition| {
            transition.to(
                name!("b"),
                AnimationFSMTrigger::on_bool(name!("go"), true),
                blend_time,
            );
        })
        .state(name!("b"), back, |transition| {
            transition.to(
                name!("a"),
                AnimationFSMTrigger::on_bool(name!("go"), false),
                blend_time,
            );
        })
        .build();
        self.player(AnimationGraph::from_node(machine))
    }

    fn turned_clip(&mut self, angle: f32, event_at: Option<f32>) -> AssetHandle<AnimationClip> {
        let turn = Quat::from_rotation_z(angle).to_array();
        let mut clip = AnimationClip::default();
        clip.add_channel(
            Uuid::from_u128(2),
            AnimationChannel::new(
                vec![0.0, 1.0],
                AnimationChanelOutput::from_rotation([turn, turn].into_iter()),
            ),
        );
        if let Some(time) = event_at {
            clip.add_event(
                time,
                AnimationEvent {
                    name: name!("step"),
                },
            );
        }
        self.insert(clip)
    }

    fn hear_events(&mut self, player: Entity) {
        let world = self.world();
        world.insert_resource(Heard::default());
        world.register_component::<Listener<AnimationSignal<AnimationEvent>>>();
        let hear = (|_: On<AnimationSignal<AnimationEvent>>, mut heard: ResMut<Heard>| {
            heard.0 += 1;
        })
        .into_listener();
        world.insert(hear, player);
    }

    fn heard(&mut self) -> usize {
        self.world().get_resource::<Heard>().unwrap().0
    }

    fn rotation(&mut self, player: Entity, bone: usize) -> Quat {
        let world = self.world();
        let entity = world
            .get_component_for_entity::<SkeletonComponent>(player)
            .unwrap()
            .bones()[bone]
            .entity()
            .unwrap();
        world
            .get_component_for_entity::<Transform>(entity)
            .unwrap()
            .rotation
    }

    fn swap_to_unloaded(&mut self, player: Entity) {
        let unloaded = AnimationHandleComponent::new(AssetHandle::weak(AssetId::new()));
        self.world().insert(unloaded, player);
    }

    fn pause(&mut self, player: Entity) {
        self.world()
            .get_component_for_entity_mut::<AnimationPlayer>(player)
            .unwrap()
            .set_paused(true);
    }

    fn amounts(&mut self, player: Entity) -> Vec<f32> {
        let attributes = self
            .world()
            .get_component_for_entity::<AnimationPlayer>(player)
            .unwrap()
            .attributes();
        per_bone(attributes)
    }

    fn driven(&mut self, player: Entity) -> Vec<f32> {
        per_bone(self.drive(player))
    }

    fn drive(&mut self, player: Entity) -> &PoseAttributes {
        let world = self.world();
        let mut system = drive_animation_players.into_system();
        system.initialize(world);
        system.run_and_apply((), world);
        world
            .get_component_for_entity::<AnimationPlayer>(player)
            .unwrap()
            .drive_attributes()
    }
}

fn per_bone(attributes: &PoseAttributes) -> Vec<f32> {
    ALL_BONES
        .iter()
        .map(|bone| attributes.get::<Amount>(*bone).0)
        .collect()
}

fn single(node: impl AnimationNode) -> AnimationGraph {
    AnimationGraph::from_node(node)
}

#[test]
fn attributes_travel_with_the_pose_through_every_blend() {
    let mut stage = Stage::new();

    let mut blended = AnimationGraph::new();
    let blend = blended.result_node().input(BlendNode {}).index();
    let set = blended
        .add_node(SetAmount::on(1.0, &[1]).reporting_weight_on(1), blend)
        .index();
    let clip = blended.add_node(stage.clip_node(), blend).index();
    let blend_player = stage.player(blended);

    let mask = stage.insert(BoneMask::new().with_branch(BoneMaskBranch::new("arm")));
    let mut layered = AnimationGraph::new();
    let clip_node = stage.clip_node();
    layered.result_node().add_layer_input(
        LayerNode::new(mask).with_weight(0.5),
        clip_node,
        SetAmount::on(1.0, &ALL_BONES).reporting_weight_on(2),
    );
    let layer_player = stage.player(layered);

    let cross_fade = stage.machine(
        single(SetAmount::on(0.0, &[0]).reporting_weight_on(0)),
        single(SetAmount::on(1.0, &ALL_BONES)),
        TransitionBlender::CrossFade,
        1.0,
    );
    let clip_graph = single(stage.clip_node());
    let inertialized = stage.machine(
        single(SetAmount::on(1.0, &ALL_BONES)),
        clip_graph,
        TransitionBlender::Inertialization,
        0.1,
    );

    let mut additive = AnimationGraph::new();
    additive
        .result_node()
        .input(AdditiveNode::new(AssetHandle::weak(AssetId::new())))
        .add_input(SetAmount::on(1.0, &ALL_BONES));
    let additive_player = stage.player(additive);

    let rising = stage.machine(
        single(SetAmount::on(0.0, &ALL_BONES)),
        single(SetAmount::on(0.0, &ALL_BONES).rising(1.0)),
        TransitionBlender::Inertialization,
        0.2,
    );

    stage.start();
    stage.set_weight(blend_player, set, 0.25);
    stage.set_weight(blend_player, clip, 0.75);
    stage.advance(0.0);

    assert_eq!(stage.amounts(blend_player), [0.0, 0.25, 0.0]);
    assert_eq!(stage.amounts(layer_player), [0.0, 0.0, 0.5]);
    assert_eq!(stage.amounts(additive_player), [1.0; BONES]);
    assert_eq!(stage.driven(blend_player), [0.0, 0.25, 0.0]);
    assert_eq!(stage.driven(layer_player), [0.0, 0.0, 0.5]);
    assert_eq!(
        stage.drive(blend_player).get::<DriveWeight>(1),
        DriveWeight(0.25),
        "a node a blend gives a quarter of its frame drives at weight 0.25"
    );
    assert_eq!(
        stage.drive(blend_player).get::<UpdateWeight>(1),
        UpdateWeight(0.25),
        "and updates at that weight"
    );
    assert_eq!(
        stage.drive(layer_player).get::<DriveWeight>(2),
        DriveWeight(0.5),
        "a layer's overlay drives at the layer's weight"
    );
    assert_eq!(
        stage.drive(layer_player).get::<UpdateWeight>(2),
        UpdateWeight(0.5),
        "and updates at it"
    );
    assert_eq!(
        stage.drive(additive_player).get::<SeenBones>(0),
        SeenBones(BONES as f32),
        "a node's drive sees the player's skeleton and its bone ids"
    );

    stage.set_param(cross_fade, name!("go"), true);
    stage.set_param(inertialized, name!("go"), true);
    stage.set_param(rising, name!("go"), true);
    stage.advance(0.0);
    assert_eq!(stage.amounts(inertialized), [1.0; BONES]);

    stage.advance(0.01);
    let right_after = stage.amounts(inertialized)[0];
    assert!(
        right_after > 0.9 && right_after < 1.0,
        "right after the transition the source's amount is {right_after}"
    );
    assert_eq!(stage.driven(inertialized), [0.0; BONES]);

    stage.advance(0.49);
    let halfway = stage.amounts(cross_fade)[0];
    assert!(
        (halfway - 0.5).abs() < 0.02,
        "halfway through the cross-fade the amount is {halfway}"
    );
    assert_eq!(stage.driven(cross_fade), stage.amounts(cross_fade));
    let fading_out = stage.drive(cross_fade).get::<DriveWeight>(0).0;
    assert!(
        (fading_out + halfway - 1.0).abs() < 1e-5,
        "the state a cross-fade leaves drives at the weight it has left, {fading_out} with the fade at {halfway}"
    );
    let updated = stage.drive(cross_fade).get::<UpdateWeight>(0).0;
    assert!(
        (updated - fading_out).abs() < 1e-5,
        "and updates at it, {updated}"
    );

    stage.advance(0.5);
    let settled = stage.amounts(inertialized)[0];
    assert!(
        settled < 0.01,
        "a second after the transition the amount is {settled}"
    );
    let following = stage.amounts(rising)[0];
    assert!(
        (following - 0.96875).abs() < 0.01,
        "a second into a transition to an amount rising by 1 a second, with the source's share down to 1/32, the amount is {following}"
    );

    stage.swap_to_unloaded(blend_player);
    stage.advance(0.0);
    stage.advance(0.0);
    assert_eq!(
        stage.amounts(blend_player),
        [0.0; BONES],
        "a player swapped to a graph that is not loaded keeps no attributes"
    );
    assert_eq!(stage.driven(blend_player), [0.0; BONES]);
    stage.pause(layer_player);
    stage.advance(0.0);
    assert_eq!(
        stage.driven(layer_player),
        [0.0; BONES],
        "a paused player is not driven"
    );
    assert_eq!(
        stage.amounts(layer_player),
        [0.0, 0.0, 0.5],
        "a paused player keeps the attributes it last evaluated"
    );

    let blend_time = 2.0;
    let there = stage.turned_clip(0.8, Some(0.45));
    let back = stage.turned_clip(-0.8, None);
    let mut there_graph = AnimationGraph::new();
    there_graph
        .result_node()
        .input(SetAmount::on(1.0, &ALL_BONES))
        .add_input(AnimationClipNode::new(there));
    let mut back_graph = AnimationGraph::new();
    back_graph
        .result_node()
        .input(SetAmount::on(1.0, &ALL_BONES))
        .add_input(AnimationClipNode::new(back));
    let interrupted = stage.there_and_back(there_graph, back_graph, blend_time);
    stage.hear_events(interrupted);
    stage.advance(0.0);
    stage.set_param(interrupted, name!("go"), true);
    stage.advance(0.0);
    for _ in 0..5 {
        stage.advance(0.1);
    }
    stage.drive(interrupted);
    stage.set_param(interrupted, name!("go"), false);
    let mut before = stage.rotation(interrupted, 2);
    for _ in 0..3 {
        stage.advance(0.1);
        let now = stage.rotation(interrupted, 2);
        assert!(
            now.angle_between(before) <= 0.1 / blend_time * 1.6 + 0.01,
            "a cross-fade sent back to the state it left fades from where it was, the joint turned {} rad in a frame",
            now.angle_between(before)
        );
        before = now;
    }
    let push = stage.drive(interrupted).get::<Push>(0);
    assert!(
        (push.target - 1.0).abs() < 1e-5 && push.force < 0.2,
        "the snapshot of an interrupted fade drives with its frozen values, its target held and its force dropped to neutral: {push:?}"
    );
    assert_eq!(
        stage.heard(),
        1,
        "the clip event of the state left and re-entered fires once"
    );
}
