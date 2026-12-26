# 7. Animation

A skinned model imported from glTF comes with two things:

- a **skeleton** asset, in `concerto::mesh`: bone names, parents, the rest
  pose, inverse bind poses and bone ids;
- its **animation clips**, one `AnimationClip` asset each.

When the model's scene spawns, the skinned entity gets an `AnimationPlayer`.
You give the player an **animation graph**, which decides which clips play and
how they blend, and you steer the graph with **parameters**.

This chapter starts with one clip, builds up to blends, state machines and
procedural nodes, and ends with what a crate needs to write its own nodes.

## Playing a clip

The smallest graph plays one clip on a loop. Build it once the player exists,
add it to the asset server, and hand the player its handle with an
`AnimationHandleComponent`:

```rust
use concerto::animation::{
    clip::AnimationClip,
    graph::AnimationGraph,
    node::AnimationClipNode,
    player::{AnimationHandleComponent, AnimationPlayer},
};

const IDLE: AssetId = asset_id!("content/hero/scene.gasset#animation/Idle");

#[derive(Component)]
struct Animated;

fn play_idle(
    players: Query<Entity, (With<AnimationPlayer>, Without<Animated>)>,
    assets: Res<AssetServer>,
    mut cmd: CommandQueue,
) {
    for entity in players.iter() {
        let idle = assets.load::<AnimationClip>(IDLE);
        let graph = AnimationGraph::from_node(AnimationClipNode::new(idle));

        cmd.insert(AnimationHandleComponent::new(assets.add(graph)), entity);
        cmd.insert(Animated, entity);
    }
}
```

- `asset_id!` names the clip inside the imported file: `#animation/<name>`,
  with the clip's name from the source (see chapter 5 and
  [asset importing](../asset-importing.md)).
- `AnimationGraph::from_node(node)` is a graph whose result is that one node.
- The `Animated` marker keeps the system from building a second graph for the
  same player on the next frame.

To play the clip once and hold its last pose, or at another speed, set it on
the node:

```rust
use concerto::animation::node::AnimationPlayMode;

AnimationClipNode::new(wave)
    .with_play_mode(AnimationPlayMode::PlayOnce)
    .with_play_rate(1.5);
```

## Blending with a parameter

Most characters blend several clips by a value the game sets every frame. A
**2D blend space** places clips at points and blends between them by a `Vec2`
parameter, the classic locomotion setup:

```rust
use concerto::name::name;

fn setup_locomotion(
    players: Query<Entity, (With<AnimationPlayer>, Without<Animated>)>,
    assets: Res<AssetServer>,
    mut cmd: CommandQueue,
) {
    let Some(entity) = players.iter().next() else {
        return;
    };
    let idle = assets.load::<AnimationClip>(IDLE);
    let walk = assets.load::<AnimationClip>(WALK);
    let run = assets.load::<AnimationClip>(RUN);

    let mut graph = AnimationGraph::new();
    graph.result_node().add_blend_space_2d_input_with(name!("movement"), |space| {
        space
            .animation_clip_input(idle, Vec2::ZERO)
            .animation_clip_input(walk, Vec2::new(0.0, 0.5))
            .animation_clip_input(run, Vec2::new(0.0, 1.0));
    });

    cmd.insert(AnimationHandleComponent::new(assets.add(graph)), entity);
    cmd.insert(Animated, entity);
}

fn drive(mut players: Query<&mut AnimationPlayer>) {
    for mut player in players.iter_mut() {
        player.set_vec2_param(name!("movement"), Vec2::new(0.0, 0.8));
    }
}
```

At `(0.0, 0.8)` the character is between a walk and a run, nearer the run.
Points that don't lie on one line are triangulated, so a full set of strafes,
backward walks and runs blends in two dimensions.

## Building a graph

A graph is a tree of nodes under a result node. You add nodes through the
context `result_node()` returns, and the context's methods mirror
`EntityCommandQueue`'s:

| Method | Adds | Returns |
|---|---|---|
| `add_input(node)` | a node with no inputs | the same context, so siblings chain |
| `add_input_with(node, \|node\| { .. })` | a node, handing its context to the closure | the same context |
| `input(node)` | a node | the new node's context, so a line of single inputs reads flat |

```rust
graph
    .result_node()
    .input(FootLockNode::new())
    .input(AdditiveNode::new(cold))
    .add_input(AnimationClipNode::new(walk));
```

Read a line like this from the bottom up: the walk plays, a cold shiver is
added over it, and foot locking keeps the feet planted last. `AnimationGraph::add_node(node,
parent)` does the same from a parent's index and returns the new node's
context, whose `index()` you keep when you need to reach the node later, as a
blend's weights do.

## Graph nodes

Each node below says what it does, shows how to build it, and then lists the
details. The ones in `concerto::animation::node` come with `AnimationPlugin`;
the procedural ones in `concerto::procedural_animation` are registered by
`ProceduralAnimationPlugin`. Both are in `DefaultPlugins`.

### Clip

`AnimationClipNode` plays one `AnimationClip`, looping or once.

```rust
AnimationClipNode::new(walk)
    .with_play_mode(AnimationPlayMode::PlayOnce)
    .with_play_rate(1.2)
    .with_play_rate_param(name!("walk_speed"));
```

- The rate is `with_play_rate` times the float parameter named by
  `with_play_rate_param`. Root motion scales with the rate.
- It raises `ClipEnded { clip }` each time the clip wraps or, played once,
  stops (see [Messages and signals](#messages-and-signals)).

### Blend

`BlendNode` mixes its inputs, each in proportion to its node weight.

```rust
use concerto::animation::node::BlendNode;

let mut graph = AnimationGraph::new();
let result = graph.result_node().index();
let blend = graph.add_node(BlendNode {}, result).index();
graph.add_node(AnimationClipNode::new(walk), blend);
let limp = graph.add_node(AnimationClipNode::new(limp_walk), blend).index();

player.set_node_weight(&limp, 0.3);
```

- Set a weight with `AnimationPlayer::set_node_weight(node, weight)`.
- Every weight starts at 1.0, so inputs mix equally.
- An input at weight 0 is left out, and with none left the node gives the rest
  pose.

### 2D blend space

A blend space places its inputs at points and blends them by a `Vec2`
parameter; see [Blending with a parameter](#blending-with-a-parameter) for a
full example. `space.input(node, point)` places any node, and
`animation_clip_input(clip, point)` is the shortcut for a clip.

### State machine

`AnimationStateMachine` switches between states, each its own graph, on
triggers. A character that idles, walks, and jumps when the game says so:

```rust
use concerto::animation::{
    message::ClipEnded,
    node::state_machine::{AnimationFSMTrigger, AnimationStateMachine},
};

let idle = assets.add(AnimationGraph::from_node(AnimationClipNode::new(idle_clip)));
let walk = assets.add(AnimationGraph::from_node(AnimationClipNode::new(walk_clip)));
let jump = assets.add(AnimationGraph::from_node(
    AnimationClipNode::new(jump_clip).with_play_mode(AnimationPlayMode::PlayOnce),
));

let machine = AnimationStateMachine::from_initial_state(name!("idle"), idle, |to| {
    to.to(name!("walk"), AnimationFSMTrigger::on_bool(name!("moving"), true), 0.2)
        .to(name!("jump"), AnimationFSMTrigger::on_bool(name!("jumping"), true), 0.1);
})
.state(name!("walk"), walk, |to| {
    to.to(name!("idle"), AnimationFSMTrigger::on_bool(name!("moving"), false), 0.2);
})
.state(name!("jump"), jump, |to| {
    to.to(name!("idle"), AnimationFSMTrigger::on_message::<ClipEnded>(), 0.15);
})
.build();

let mut graph = AnimationGraph::new();
graph.result_node().add_input(machine);
```

The game then sets `moving` and `jumping` with `set_bool_param`, and
`AnimationPlayer::in_state(graphs, name)` says which state is playing.

**Triggers:**

| Trigger | Fires |
|---|---|
| `AnimationFSMTrigger::Instant` | at once, on the first update in the state |
| `on_bool(param, value)` | while a `bool` parameter holds `value` |
| `on_non_zero_vec(param)` | while a `Vec2` parameter is not zero |
| `on_message::<M>()` | on a message of type `M` the game sent the player this frame, or the current state raised |
| `on_message_value(&message)` | on a message equal to that one, such as `&ClipEnded { clip }` once that clip ends |

`on_message::<ClipEnded>()` leaves a state once any clip in it ends. See
[Messages and signals](#messages-and-signals) for how messages reach a
machine.

**Blending between states.** Each transition takes a `blend_time`, and the
machine's `TransitionBlender`, set with `.blender(..)` on the builder, decides
what it means:

- `CrossFade`, the default, fades the old state out over `blend_time` seconds.
  A transition back into a state that is still fading freezes the blend as it
  stands, pose and attributes, and fades that out instead, so nothing jumps.
- `Inertialization` plays only the new state and decays the pose difference to
  the old one with `blend_time` as the halflife.

**Editing a built machine.** Read it with `states()`, `initial_state()` and
`transitions(from)`, and edit it by state name with `add_state`,
`remove_state`, `rename_state`, `set_state_graph`, `set_initial`,
`add_transition`, `remove_transition` and `set_transition`.

- A transition is named by its source state and its index among that state's
  transitions.
- Each edit returns a `StateMachineEditError` for an unknown state, a duplicate
  name or an index out of range.
- Removing a state removes every transition to or from it.

### Additive

`AdditiveNode` plays an additive clip's delta (see
[Additive clips](#additive-clips)) over its one input, the base. A cold
shiver over a walk, faded in by a parameter:

```rust
use concerto::animation::node::AdditiveNode;

graph
    .result_node()
    .input(AdditiveNode::new(cold).with_weight_param(name!("cold")))
    .add_input(AnimationClipNode::new(walk));
```

`AdditiveNode::new(clip)` starts at weight 1, looping from 0 at rate 1, and
every other field has a `with_<field>`.

- **Inputs:** with no input it goes over the rest pose; inputs after the first
  are ignored with a warning.
- **Clock:** the node owns its clip and a clock over the delta, in delta time:
  seconds from the start of the clip's `range`. So `start_time` is where the
  delta starts and where `Loop` returns to, and `PlayOnce` holds at its end.
  The rate is `play_rate` times the float under `play_rate_param`, as on
  **Clip**. The clock runs at weight 0 too, so an overlay fading in doesn't
  start over.
- **Weight:** `weight` times the float under `weight_param`, with NaN as 0,
  clamped to [0, 1]. A missing param leaves `weight` alone, and the input's
  node weight is ignored. Nothing eases it, so smooth the param in the game. At
  weight 0 the output is the base exactly.
- **Root bone:** on the player's root bone the delta adds no twist about up and
  no horizontal move, so a lean stays but the heading and the ground position
  are the base's. Root motion is always the base's.
- **Events:** the base's events keep their weights, and the clip's are added at
  the node's weight.
- **Plain clips:** a plain clip passes the base through with one warning; an
  additive clip whose delta isn't built, such as one added in code, passes it
  through with none.
- **Restarting:** `AnimationPlayer::play(node, graphs)` restarts the delta. The
  node raises no `ClipEnded`: a state that waits on one leaves when its base's
  clip ends.
- **No mask:** it layers the delta on every bone the delta covers.

### Layer

`LayerNode` lays its second input, the overlay, over its first, the base, on
the bones a `BoneMask` asset names. Aiming with the upper body while the legs
run:

```rust
use concerto::animation::{
    mask::{BoneMask, BoneMaskBranch},
    node::LayerNode,
};

let upper_body = assets.add(
    BoneMask::new()
        .with_branch(BoneMaskBranch::new("Spine1").with_depth(2))
        .with_branch(BoneMaskBranch::new("Neck").with_weight(0.0)),
);
graph.result_node().add_layer_input(
    LayerNode::new(upper_body).with_weight_param(name!("aim_weight")),
    AnimationClipNode::new(run),
    AnimationClipNode::new(aim),
);
```

**Building it.** `add_layer_input(node, base, overlay)` takes the base node and
then the overlay node, so the order can't come out wrong. When either has
inputs of its own, `add_layer_input_with(node, base, overlay)` adds the base
through its first closure and the overlay through its second; it panics unless
each closure adds exactly one input. Layers stack by chaining: one layer can
be the base of the next.

- With no overlay the node passes the base through, with no input at all it
  gives the rest pose, and inputs after the second are ignored with a warning.

**The mask.** A `BoneMask` is made from the content browser's New menu, or in
code. Its `branches` are `BoneMaskBranch`es, each a `bone` by name, a
`weight`, a `depth` and `descendants`.

- A branch covers its bone and, with `descendants` on (the default), the bones
  under it.
- Each bone takes the nearest branch at or above it that covers it, so a
  branch on a child overrides its ancestor's, and a branch at weight 0 cuts a
  sub-branch out, as `Neck` does above.
- With `descendants` off, a branch changes its own bone alone, and the bones
  under it keep what covered its parent.
- `depth` ramps the weight in over that many levels below the bone:
  `depth: 2` gives ⅓, ⅔ and then the full weight.
- A bone no branch covers keeps the base.
- A mask names bones, so one mask serves every skeleton with those names; a
  name the skeleton lacks is skipped with a warning.
- `preview_skeleton` is read only by the editor, whose bone picker lists that
  skeleton's bones; a game never loads it.

**Space.** `space` sets where rotations blend:

- `LayerSpace::Mesh`, the default, blends each masked bone's model-space
  rotation, so a masked arm keeps the overlay's orientation whatever the base's
  spine does. Use it for aiming and for a held prop.
- `LayerSpace::Local` blends each joint's local rotation, as **Blend** does,
  so the masked bones ride on the base's body. Use it when the overlay was made
  over the same body motion as the base, such as a wave over an idle.
- Translation and scale blend locally in both.

**Weight, root and events.**

- The layer weight is `weight` times the float under `weight_param`, with NaN
  as 0, clamped to [0, 1]; a missing param leaves `weight` alone. The inputs'
  node weights are ignored, and nothing eases the weight, so smooth the param
  in the game.
- Root motion is always the base's. When the player has a root bone (one
  marked with `AnimationRootBone`), its joint is the base's too, even under a
  mask that names it, which warns; without one, a mask may cover bone 0 like
  any other.
- The base's events keep their weights, and the overlay's are added at their
  weight times the layer weight, whatever the mask.

### Slot

`SlotNode` plays authored entries over its one input, the base, when messages
call for them, like a montage slot. A wave on the upper body over a walk:

```rust
use concerto::animation::node::{PlayInSlot, SlotEntry, SlotNode};

let slot = SlotNode::new().with_entry(
    SlotEntry::new(
        name!("wave"),
        AnimationClipNode::new(wave).with_play_mode(AnimationPlayMode::PlayOnce),
    )
    .with_mask(upper_body)
    .with_fade_in(0.15)
    .with_fade_out(0.2),
);
graph.result_node().input(slot).add_input(AnimationClipNode::new(walk));

player.send(PlayInSlot { entry: name!("wave") });
```

**An entry** is built with `SlotEntry::new(name, node)` and `with_mask`,
`with_fade_in`, `with_fade_out`, `with_on` and `with_out`. It holds:

- a `name`;
- one node of any registered type, stored and made live with the graph, so
  nothing is built at run time;
- an optional `BoneMask`;
- `fade_in` and `fade_out` seconds, 0 for at once;
- the message types `on` that start it, and the message types `out` that end
  it, `ClipEnded` by default.

**Playing.**

- An entry plays when a queued message matches one of its `on` types or a
  `PlayInSlot { entry }` message names it.
- A message that arrives while it plays starts it again from the beginning;
  two in one frame start it once.
- The entry's node takes the slot's base as its input and is layered over it
  in the order the entries started, by its fade weight times its mask: in the
  pose, in the attributes of the drive pass and in root motion. An entry with
  a mask leaves the root motion to the base.
- A slot reacts only while it is in a playing graph, so one inside a state's
  graph plays its entries only while that state plays.

**Ending.**

- An entry fades out once its node raises one of its `out` types in an update,
  and stops at weight 0.
- An `out` type matches any message of that type, whatever its fields, so the
  default `ClipEnded` ends the entry when any clip its node plays ends.
- What an entry's node raises, in `update` or in `drive`, also goes on up to
  the slot's own containers, and its drive weight is the slot's times the
  entry's fade weight.

### Two-bone IK

`TwoBoneIkNode` bends a limb so its tip reaches a goal. A hand that reaches
for a point the game sets:

```rust
use concerto::animation::node::{IkGoal, IkTarget, TwoBoneIkNode};

graph
    .result_node()
    .input(TwoBoneIkNode {
        tip: "RightHand".into(),
        target: IkGoal::Param { param: name!("reach").into() },
        softness: 0.02,
        ..TwoBoneIkNode::default()
    })
    .add_input(AnimationClipNode::new(idle));

player.set_param(name!("reach"), IkTarget { position: door_handle, rotation: None });
```

**The chain.** The `tip` bone names it: its parent is the elbow or knee and
its grandparent the shoulder or hip, all under bone 0.

**Goals.** The `target` is an `IkGoal`:

- `Bone` fixes it to a bone of the input pose, with a translation and rotation
  in that bone's space;
- `Param` reads an `IkTarget` the game set on the blackboard, in world space.
  A target param the game has not set yet leaves the pose as it is.

An optional `pole`, another `IkGoal`, picks the side the elbow or knee bends
toward.

**Settings.**

- `softness` eases the last stretch before full extension.
- `tip_rotation` keeps the input's hand or foot rotation (`KeepInput`) or
  takes the goal's (`FromTarget`).
- `weight`, times the float under `weight_param`, blends the solve over the
  input.
- `hinge` is `Off` by default; see below.

Wire it after the nodes whose pose it corrects.

**The hinge.** In a graph, the node's `Hinge` (`concerto::animation::ik`) is
one of:

- `Off`: the bend plane comes from the chain's own bend;
- `Rest`, which takes the hinge from the skeleton's rest pose when that pose
  bends the joint at least 5°; a rest pose bent less gives no hinge, so `Rest`
  acts as `Off`;
- `Axis { axis }`, which names it in the mid bone's own frame.

With a hinge, a chain that comes in straight, or bent backward or sideways,
bends about the hinge instead of an arbitrary plane. A chain bent more than 5°
keeps its own bend plane where it agrees with the hinge, and turns toward the
hinge where they disagree, so a hinged knee never folds backward. A pole still
decides the final side. The solve also lands the tip on a reachable goal for
any bend plane.

**Outside a graph.** The same solve is
`concerto_animation::ik::TwoBoneChain::solve`: it takes the three joint
positions in any one space and returns rotations in that space. A
`TwoBoneChain` may also carry a `hinge`, a chain-space axis the lower bone
turns about, positively by the right-hand rule, relative to the upper bone as
the mid joint bends. It is `unit(upper × lower)` of a bent chain; with no
hinge (`None`) the bend plane comes from the chain's own bend.

### Aim offset

`AimOffsetNode` lays captured aim poses over its first input, chosen by where a
target is. Aiming up and down from the spine:

```rust
use concerto::animation::node::{AimOffsetNode, AimPoint};

AimOffsetNode::new(name!("aim_target"), "Spine2")
    .with_point(AimPoint::new(aim_down, 0.0, -0.8))
    .with_point(AimPoint::new(aim_level, 0.0, 0.0))
    .with_point(AimPoint::new(aim_up, 0.0, 0.8))
    .with_weight_param(name!("aim_weight"))
```

`AimOffsetNode::new(target_param, frame_bone)` starts from the defaults,
`with_point` adds a point, and each other field has a `with_<field>`.

**Points.** Each `AimPoint` is an additive clip and the yaw and pitch, in
radians, it aims at.

- One point takes everything.
- Points on one line, such as the pitch-only set above, interpolate along it
  and clamp at its ends.
- Any other set is triangulated as a 2D blend space is.
- A point closer than 1e-4 rad to an earlier one is left out.

**The target.** A world-space `Vec3` the game set under `target_param`.

- The node measures its yaw and pitch from `frame_bone`, under bone 0, along
  `forward` with `up`: model-space axes read in that bone's rest pose, +Z and
  +Y by default.
- A yaw toward the side `up × forward` is positive, and a pitch toward `up`.
- The angles ease toward the target over `angle_halflife` (0 snaps), and a
  target crossing behind the character turns the short way.
- The first evaluate after the node starts, resets, or has eased its weight
  out to 0 takes the target's angles at once.

**Applying.**

- The chosen deltas combine bone by bone and are applied with
  `apply_additive` at the node's weight, root bone included, so a captured
  lean of the whole body comes through. Root motion and events pass through.
- Every clip plays on one clock, each looping over its own delta, so a held
  pose and a breathing aim loop both work.
- `weight`, times the float under `weight_param`, eases in and out over
  `weight_halflife`. A missing target eases it out, and at weight 0 the input
  passes through untouched.
- A clip not loaded yet counts as no change, as does a plain clip, which warns
  once.

Wire it after the base and the layers, and before `AimNode` and look-at.

### Aim

`AimNode`, in `concerto::procedural_animation`, closes what an aim offset
misses: it turns a chain of bones so a weapon's barrel points at a world-space
`Vec3` the game set under `target_param`.

```rust
use concerto::procedural_animation::{AimBone, AimNode, Muzzle};

AimNode::new(
    name!("aim_target"),
    Muzzle::new("RightHand").with_offset(Vec3::new(0.0, 0.05, 0.25)),
)
.with_bone(AimBone::new("Spine1").with_share(1.0))
.with_bone(AimBone::new("Spine2").with_share(2.0).with_limits(0.8, 0.5))
.with_reacquire_halflife(0.12)
```

`AimNode::new(target_param, muzzle)` starts from the defaults, `with_bone`
adds a bone, and each other field has a `with_<field>`.

- **The chain** lists `AimBone`s from the root up, each under the one before,
  all under bone 0; the root bone may be one. Each bone turns by its `share`
  of the angle left to it, within its `yaw_limit` and `pitch_limit` in
  radians, about the model-space `up`.
- **The muzzle** is a point (`offset`) and a direction (`direction`, +Z by
  default) in its bone's space, and its bone is the last chain bone or under
  it.
- **The solve** runs three passes over the chain, each reading the barrel
  afresh, so the parallax of a muzzle in front of the spine is taken out: a
  target four or more muzzle-distances away is hit within millimetres. A
  target behind the muzzle, or nearer the first chain bone than the muzzle is,
  holds the last turn.
- **Easing:** each bone eases from its turn to a new solve over
  `reacquire_halflife`, times the float under `reacquire_param`; 0, the
  default, applies the solve at once.
- **Weight:** `weight`, times the float under `weight_param`, eases in and out
  over `weight_halflife`. A missing target eases it out holding the last turn,
  and at weight 0 the input passes through untouched. Root motion and events
  pass through.

**Order.** Wire a character that aims as base, layers, `AimOffsetNode`,
`AimNode`, look-at, sway and tremor, then two-bone IK for the support hand.
Where a shot's additive clip goes picks the recoil:

- before `AimNode`, the kick is corrected away at a `reacquire_halflife` of 0,
  or recovers over that halflife above 0;
- after it, through an **Additive** node, the kick plays as captured over a
  barrel that stays on the target.

### Look-at

`LookAtNode`, in `concerto::procedural_animation`, turns a character's spine,
neck, head and eyes toward a point while the body plays its input. A head that
follows the player:

```rust
use concerto::procedural_animation::{LookAtBone, LookAtEye, LookAtNode};

let look = LookAtNode {
    chain: vec![
        LookAtBone { bone: "Spine2".into(), share: 0.5, ..LookAtBone::default() },
        LookAtBone { bone: "Neck".into(), ..LookAtBone::default() },
        LookAtBone { bone: "Head".into(), ..LookAtBone::default() },
    ],
    eyes: vec![
        LookAtEye { bone: "LeftEye".into(), ..LookAtEye::default() },
        LookAtEye { bone: "RightEye".into(), ..LookAtEye::default() },
    ],
    target_param: name!("look_target").into(),
    ..LookAtNode::default()
};
graph.result_node().input(look).add_input(AnimationClipNode::new(idle));

player.set_param(name!("look_target"), player_head_position);
```

- **The chain** lists `LookAtBone`s from the spine to the head, each under the
  one before, all under bone 0. Each bone turns by its `share` of the angle
  left to it, within its `yaw_limit` and `pitch_limit` in radians, so a bone
  held at a limit leaves the rest to the bones after it.
- **The eyes**, `LookAtEye`s under the last chain bone, then each aim on their
  own from their own position, within their limits.
- **Axes:** `forward` and `up` are model-space axes, +Z and +Y by default,
  read in each bone's rest pose.
- **The target** is a world-space `Vec3` the game set under `target_param`.
- **Weight:** `weight`, times the float under `weight_param`, blends the look
  in. A target that is missing, or more than `max_angle` (at most 170°) off the
  first bone's animated gaze, eases it out over `weight_halflife`.
- **Easing:** each bone eases toward its turn with its own `halflife`, so fast
  eyes reach the target while a slower head is still turning. The look starts
  from the input's pose when the node starts or resets.

Wire it after the nodes whose pose it turns, and before two-bone IK. The yaw
and pitch maths are `concerto_animation::look_at` for code outside a graph.

### Procedural motion

`ProceduralMotionNode`, in `concerto::procedural_animation`, adds small
rotations that wave or wander over time to its input's pose: aim sway, hand
tremor, breathing in the chest.

```rust
use concerto::procedural_animation::{ProceduralMotionChannel, ProceduralMotionNode};

ProceduralMotionNode::new()
    .with_channel(ProceduralMotionChannel::breathing(chest_mask))
    .with_channel(
        ProceduralMotionChannel::sway(arms_mask)
            .with_magnitude_param(name!("wounded"))
            .with_magnitude_halflife(0.5),
    )
    .with_channel(
        ProceduralMotionChannel::tremor(hands_mask)
            .with_magnitude_param(name!("fear")),
    )
    .with_seed(7)
    .with_seed_param(name!("character_seed"))
```

`ProceduralMotionNode::new()` has no channels, `with_channel` adds one, and
each channel field has a `with_<field>`. The presets
`ProceduralMotionChannel::breathing`, `sway` and `tremor` start from numbers
that suit those uses.

**Channels.** Each of its `channels`, a `ProceduralMotionChannel`, moves the
bones of its `BoneMask`, each by its mask weight, so a `depth` ramp turns the
spine by a third, the chest by two thirds and the bones above by the full
amount.

- A masked bone turns about the skeleton's model axes at its own pivot, from
  where its input put it, so a bone covered at its parent's weight simply
  follows the parent. +X is the character's side, +Y up and +Z forward, the
  same on every skeleton.
- The `waveform` is `Waveform::Sine`, one sine shared by the three axes, for
  breathing, or `Waveform::Noise { octaves }`, fractal gradient noise of its
  own on each axis, for sway and tremor.
- `frequency` is in hertz and `amplitude` is the peak rotation in radians
  about each model axis.
- Channels compose in list order, a later one's on the left.

**Magnitude.** The rotation is scaled by the float under `magnitude_param`:

- 1 when there is none, or the param is missing or holds another type;
- 0 when it is negative or not finite.

The scale eases toward that value with `magnitude_halflife`, and snaps to it
when the node starts or resets, so a character spawned wounded sways at full
strength from its first frame.

**Seeds.** Each channel's phase and noise come from the node's `seed` mixed
with the seed the game set on the blackboard under `seed_param`, a `u64`
param, 0 when there is none. Players with the same seeds move in step, so set
each character's from something stable across runs, such as its spawn index.
Resetting the node keeps its phases, so re-entering a state does not replay
the same stretch of motion.

- Root motion, events, translations, scales and every bone outside the masks
  are the input's, and a mask may name the root bone, for hip sway.

Wire it after aim and look-at and before hand IK, so the off hand stays on a
swaying gun.

### Foot placement

`FootPlacementNode`, in `concerto::procedural_animation`, puts each foot on the
ground under it.

```rust
use concerto::procedural_animation::{FootPlacementLeg, FootPlacementNode};

FootPlacementNode::new("Hips")
    .with_leg(FootPlacementLeg::new("LeftFoot").with_toe("LeftToe"))
    .with_leg(FootPlacementLeg::new("RightFoot").with_toe("RightToe"))
    .with_max_step_up(0.4)
    .with_weight_param(name!("foot_placement_weight"))
    .with_ignore_param(name!("foot_placement_ignore"))
```

`FootPlacementNode::new(pelvis)` starts from the defaults, `with_leg` adds a
leg, and each other field has a `with_<field>`.

- **Legs:** each `FootPlacementLeg` names a foot bone, whose parent is the knee
  and grandparent the hip, under the `pelvis` bone, and an optional toe bone.
- **Rays:** the node casts physics rays straight down at the ankle and the
  toe, from `max_step_up` above the floor, the model origin's world height, to
  `max_step_down` below it. A missing `PhysicsState` counts as every ray
  missing. Under `ignore_param` the game sets an `IgnoredBody` naming the
  character's own capsule, which the rays then skip.
- **Feet:** it lifts or lowers each foot by the ground under it, keeping the
  clip's lift above its floor, pitches it to the line from ankle to toe hit and
  rolls it to the ankle hit's normal, within `max_foot_angle`.
- **Pelvis:** it lowers the pelvis by the lowest foot, at most
  `max_pelvis_drop`.
- **Legs bend** to their feet with the two-bone solve, with `softness` and
  `hinge` as in two-bone IK, the hinge `Off` by default and set with
  `FootPlacementLeg::with_hinge`. The toe keeps its local rotation.
- **Easing:** the pelvis, the foot heights and the foot tilts ease toward
  their targets with `pelvis_halflife`, `foot_halflife` and
  `rotation_halflife`, and snap on the first evaluate.
- **Weight:** `weight`, times the float under `weight_param`, eases in and out
  with `weight_halflife`. A game sets that param to 0 while the character is in
  the air.

Wire it after the layers, aim and look-at nodes and before hand IK.

### Foot locking

`FootLockNode`, in `concerto::procedural_animation`, holds each planted foot
where it was planted, so it doesn't slide when the clip's foot motion and the
character's movement disagree.

```rust
use concerto::procedural_animation::{FootLockLeg, FootLockNode};

FootLockNode::new()
    .with_leg(FootLockLeg::new("LeftFoot").with_toe("LeftToe"))
    .with_leg(FootLockLeg::new("RightFoot").with_toe("RightToe"))
    .with_unlock_radius(0.2)
    .with_weight_param(name!("foot_lock_weight"))
```

`FootLockNode::new()` starts from the defaults, `with_leg` adds a leg, and each
other field has a `with_<field>`.

- **Legs:** each `FootLockLeg` names a foot bone, whose parent is the knee and
  grandparent the hip, and an optional toe bone, the contact point a plant is
  read from and held at.
- **Planting:** a contact point is planted while its horizontal speed is under
  `plant_speed` and its height above the model origin under `plant_height`.
  The speed is measured in the animation's own frame, the contact point's
  model-space motion plus the input's root motion, turning about the root
  bone, so a foot under a walking or turning root plants and a foot carried by
  a running root does not.
- **Locking:** a planted foot is locked in world space, and only its
  horizontal position is held: its height stays the input's.
- **Releasing:** the lock is released when the plant ends, or when the
  animated foot moves more than `unlock_radius` from it, and the foot then
  eases back to the animated one over `release_halflife`. After the radius
  releases a lock, the foot waits for its next plant.
- **Legs bend** to their held feet with the two-bone solve, with `softness`
  and `hinge` as in two-bone IK, the hinge `Off` by default and set with
  `FootLockLeg::with_hinge`. The foot keeps its input rotation.
- **Weight:** `weight`, times the float under `weight_param`, eases in and out
  with `weight_halflife`, and a weight of 0 plants nothing.

Wire it before `FootPlacementNode`, which then adds the ground's height.
`concerto-procedural-animation-gizmos` draws each lock.

### Putting procedural nodes together

Each procedural node says where it goes. Together, for a character that walks,
aims, looks at what it aims at, keeps its feet on the ground, sways, and holds
its gun with both hands, the chain reads from the bottom up, each variable a
node built as in its section above:

```rust
graph
    .result_node()
    .input(support_hand_ik)
    .input(sway_and_tremor)
    .input(foot_placement)
    .input(foot_lock)
    .input(look_at)
    .input(aim)
    .input(aim_offset)
    .add_input(locomotion);
```

### Learned motion matching

`LearnedMotionMatchingNode`, in `concerto::lmm`, plays a
`LearnedMotionModel`: three small networks trained from a `MotionDatabase`,
which play its motion without the database or its clips in memory. You iterate
with a `MotionMatchingNode` on the database, and when the motion is right you
train a model from it and put the learned node in the graph where the classic
one was, by hand. It reads the same trajectory and gives a pose and root
motion, and the fields the two share mean the same.

```rust
use concerto::lmm::LearnedMotionMatchingNode;

LearnedMotionMatchingNode::new(model)
    .with_search_period(0.1)
    .with_play_rate_param(name!("speed"))
```

- **The feature:** the crate comes with concerto's `learned-motion-matching`
  feature, off by default so a game that doesn't use it doesn't compile
  `tract`, the ONNX runtime the networks run on, natively and on the web.
- **Training:** `cargo concerto train training/hero.toml` reads a settings file
  that names the database and the model, builds the game, exports the database,
  trains the networks with a Python script, and writes them and the model into
  `content/`. It needs Python with PyTorch, and takes hours on a real database.
  Nothing says that a model is older than its database: train again when the
  database, its clips or its weights change.
- **In the editor:** add the node in the graph tab and set its `model`. The model
  names its networks.
- **What it doesn't do:** it fires no clip events, and it has no `MatchMode`,
  so a get-up matched from the drawn pose stays a `MotionMatchingNode` with
  `FromDrawnPose`. It has no frame or clip time, and it plays each bone's scale
  from the rest pose.

The
[learned motion matching README](../../crates/lmm/README.md)
covers the model, the node's update, training and the report it prints.

## GPU skeletons

A `GpuSkeleton`, in `concerto::lmm_gpu`, plays a `LearnedMotionModel` for a
crowd. It is a component and not a graph node: the character is one entity,
with no `AnimationPlayer`, no graph and no bone entities, and its networks run
in compute shaders, for every character of the model at once. It plays the
model as a `LearnedMotionMatchingNode` does, with the same searches, jumps and
blend. Reach for it when there are many characters and nothing on the CPU
needs to know where their bones are.

```rust
use concerto::lmm_gpu::GpuSkeleton;
use concerto::motion_matching::{DesiredMotion, KinematicSimulation};

let mut simulation = KinematicSimulation::new();
simulation.restart(Vec3::ZERO, facing);

cmd.spawn((
    GpuSkeleton::new(model).with_part(body, skin),
    simulation,
    DesiredMotion {
        velocity: facing * Vec3::new(0.0, 0.0, 1.4),
        rotation: facing,
    },
    Transform::from_translation(position),
));
```

- **Parts:** `with_part(mesh, material)` adds a skinned mesh and the
  `StandardMaterial` it is drawn with. The mesh is skinned to the model's
  skeleton, bone for bone, and the material is opaque. The entity carries no
  `MeshComponent` and no `MaterialComponent`. Parts that share a mesh and a
  material are one draw call for each camera, however many characters wear
  them, and none is culled.
- **Fields:** those after `parts` are the node's and mean the same, each with
  a `with_<field>`. There is no `play_rate_param`, since there is no
  blackboard: the game sets `play_rate` on the component.
- **Nothing is read back:** the pose is written on the GPU and stays there. No
  system can read a bone, nothing can be parented to one, and the character
  gives no root motion and no clip event. It does not blend with other
  animation. A character whose bones the game needs plays its model on the
  node.
- **The feature:** the crate comes with the same `learned-motion-matching`
  feature as the node, and `DefaultPlugins` then registers its
  `GpuSkeletonPlugin`.
- **In the editor:** `GpuSkeleton` is a scene component, so it is placed and
  saved with a scene like any other.

### What moves it

A GPU skeleton is drawn where its entity stands, and its model's root motion
is not used: the game moves the entity.

- A `KinematicSimulation`, in `concerto::motion_matching`, moves it with
  springs and no physics body. Each `Update` the springs follow the entity's
  `DesiredMotion`, a world velocity and a facing, and the simulation moves and
  turns the `Transform` and writes the path it predicts to the entity's
  `PredictedTrajectory`.
- A search reads `PredictedTrajectory` where the node reads the trajectory on
  the blackboard. A game that moves its characters itself leaves the
  simulation out, puts a `PredictedTrajectory` on the entity and writes it in
  `Update`. With none on the entity, a search uses the character's own
  features as its query, and nothing steers the motion.
- A system that writes `DesiredMotion` is ordered
  `.before(move_kinematic_characters)`, from
  `concerto::motion_matching::systems`, so the character follows it in the
  same frame.
- A new simulation faces `Quat::IDENTITY` whatever its `Transform` holds, which
  is why the example calls `restart`. Its `sample_dt` and `sample_count` must
  be the model's `trajectory` settings, and the defaults of both are the same.

[Kinematic characters](../../crates/motion-matching/README.md#kinematic-characters)
has the simulation's fields and what it does each frame.

### The status

Every `GpuSkeleton` comes with a `GpuSkeletonStatus`. The plugin keeps it up
to date, while editing too, and writes it only when it differs:

| Status | When |
|---|---|
| `Waiting` | `model` is unset, or the model, one of its networks, its skeleton, or the mesh or the material of a part is not loaded |
| `Playing` | everything the character names is loaded and fits together |
| `Refused { reason }` | everything is loaded and the character cannot be played |

A character is refused when a network of its model is not the chain of dense
layers the training writes, when the networks do not fit the model or its
skeleton, when a part's mesh weights a vertex to a bone the skeleton does not
have, or when a part's material is blended or alpha-masked. Each refusal logs
one warning that names the character and the reason.

### The fallback

A character that waits or is refused is still drawn: each part at the entity's
`Transform`, in its mesh's bind pose. So is every GPU skeleton on an adapter
without compute shaders or without storage buffers in vertex shaders, where
`RenderCapabilities::gpu_skinning` is `false`. WebGL2 has neither, so a web
build loads a scene that holds GPU skeletons and draws them standing in their
bind pose, and one warning names the adapter. The node is never played in a
GPU skeleton's place.
[Characters skinned on the GPU](06-rendering.md#characters-skinned-on-the-gpu)
describes both ways of drawing, and how to see the fallback on a machine that
has GPU skinning.

The [GPU skeleton README](../../crates/lmm-gpu/README.md) covers every field,
what one frame does, the searches, how many characters fit, editing, what a
GPU skeleton does not do, and a crowd spawned over the frames of one search
period.

## Parameters

Parameters are how the game steers a graph. They are set on the
`AnimationPlayer`, each keyed by a `Name`:

```rust
player.set_bool_param(name!("moving"), true);
player.set_int_param(name!("combo"), 2);
player.set_float_param(name!("walk_speed"), 1.2);
player.set_vec2_param(name!("movement"), Vec2::new(0.0, 0.8));
player.set_param(name!("look_target"), Vec3::new(0.0, 1.7, 3.0));

let speed: Option<&f32> = player.get_param(name!("walk_speed"));
```

**Names.** A `Name` (`concerto::name`) is an interned string that compares as
one integer, written `name!("movement")` for a literal or `Name::new(text)`
otherwise.

**The blackboard.** Parameters live on a blackboard that stores each value as
a boxed `Reflect`.

- `set_param(key, value)` takes any `Reflect` type, and `get_param::<T>(key)`
  returns `None` when the key is missing or holds another type. The typed
  methods are wrappers over those two.
- `AnimationPlayer::set_boxed_param(key, value)` sets a parameter to a
  `Box<dyn Reflect>`.

**How a node names its parameter.** A node names the parameter it reads with a
`Param<T>` (`concerto::animation::param`): a `Name` that carries the type of
the value the node reads. So `weight_param` is an `Option<Param<f32>>` and a
look-at's `target_param` a `Param<Vec3>`.

- Every `with_*_param` builder, the state machine's `on_bool` and
  `on_non_zero_vec`, and `add_blend_space_2d_input_with` take a `Name` or a
  `Param<T>`; a struct literal writes `name!("aim_weight").into()`.
- `AnimationBlackboard::read(&param)` returns the value as that type, and
  `None` when it is missing or holds another.
- A `Param<T>` is stored as its `Name`, and a plugin registers each `Param<T>`
  its nodes hold with the type registry, as it registers their asset handles.
  `T` is `Default`: the registration carries `ReflectParam`, which gives an
  editor the parameter's name, the value's type and its name, and a `Default`
  value of that type to edit. The graph tab lists a parameter only through it.

**Playback rate from a parameter.** A node can read its playback rate from a
float parameter: the rate is the node's own rate times the parameter.

- No parameter (`None`, the default), or one that is missing or holds another
  type, leaves the node's rate alone.
- A product that is negative or not finite holds the node at rate 0.

**More examples.** `crates/animation/tests/animation/graph_serialization.rs`
builds a graph with a blend space and a state machine. The tech demo's
character plays no authored graph: `src/character.rs` in the tech demo's
repository gives it one `MotionMatchingNode`, which plays a motion database,
and the
[motion matching README](../../crates/motion-matching/README.md#playing-a-database)
covers that node.

## Root motion

A clip whose root bone moves gives **root motion**: a `RootMotion` that says
how the root moved this frame, with a `translation` and a `rotation` that read
as "forward, as the character faced last frame".

### Where it lands

Each frame, after the graph's `update` and before any pose is evaluated, a pass
over the graph gathers it and the result lands on the root bone, in
`AnimationRootBone::root_motion`. You can read it there:

```rust
use concerto::animation::root::AnimationRootBone;

fn log_root_motion(roots: Query<&AnimationRootBone>) {
    for root in roots.iter() {
        log::info!("moved {:?} this frame", root.root_motion.translation);
    }
}
```

- Every source in a graph produces one from its `root_motion` method, and
  blends and transitions combine their inputs', so it works for any graph.
- A paused player, an unloaded skeleton or graph, or a clip with no channels
  for the root gives `RootMotion::IDENTITY`.

### What stays in the bone

The root bone's `Transform` is written like any other bone's, net of what root
motion took: its yaw, measured from the rest pose, and its ground translation.

- Its height, pitch, roll and scale stay in the bone.
- That split assumes the root's rest pose stands upright. On a skeleton whose
  rest doesn't, such as a BVH's, lean can read as yaw.
- Yaw and ground translation are always removed, with or without a
  `CharacterDisplacement`, so a clip that turns or walks stays on the spot in a
  game that applies nothing.
- A joint a clip has no channels for shows the skeleton's rest pose.

### Moving a character with it

Nothing applies it on its own. To have it move a character, make the visible
character a separate entity from the capsule, with the skeleton under it, and
give it a `CharacterDisplacement` and a `CharacterLink` naming the capsule and
the skeleton. The link's fields are `SceneEntityRef`s: pick both in the
editor's inspector and the link is saved with the scene, or build it in code:

```rust
use concerto::ecs::component::scene::SceneEntityRef;
use concerto::motion_matching::{CharacterDisplacement, CharacterLink, Clamp};

cmd.spawn((
    CharacterDisplacement::Clamp(Clamp::default()),
    CharacterLink {
        capsule: SceneEntityRef::Entity(capsule),
        skeleton: SceneEntityRef::Entity(skeleton),
    },
    Transform::default(),
));
```

Each frame the character moves by its root motion before its pose is evaluated,
so the pose is evaluated where the character moved to, and is then reconciled with
the capsule by one of three methods, which are mutually exclusive:

| Method | What it does |
|---|---|
| `Synchronization` | places both at a weighted average each frame, set by `data_factor`: 0 is code-driven, 1 is data-driven. The capsule is pulled through its velocity, so physics still stops it at a wall. |
| `Adjustment`, the default | damps the character towards the capsule, by no more than a ratio of this frame's root motion, so a standing character is not dragged. |
| `Clamp` | keeps the character within a distance and an angle of the capsule. |


Height is always the capsule's. Do not parent the character to its capsule: it
would move twice. The [crate's README](../../crates/motion-matching/README.md)
has the fields, what the skeleton has to be, and what each method promises at a
wall.

## Clip events

A clip can mark times where something happens: a footstep, the fire frame of a
gun. When playback crosses one, the player's entity receives an
`AnimationSignal<S>` (`concerto::animation::event`), where `S` is the event's
type. The importers write `AnimationEvent { name }`, the generic event, from a
clip's import settings ([asset importing](../asset-importing.md)), and code can
add any registered event with `AnimationClip::add_event(time, event)`.

### Your own event types

A game defines its own event type by deriving `Reflect`, `Clone` and `Default`,
marking it `#[reflect(ClipEvent)]`, implementing `ClipEvent`, and registering
it with `app.register_clip_event::<Footstep>()` (from `AnimationAppExt`).
`AnimationPlugin` registers `AnimationEvent`. The derive names the type data by
its bare identifier, so import `ReflectClipEvent` wherever you write
`#[reflect(ClipEvent)]`:

```rust
use concerto::animation::event::{ClipEvent, ReflectClipEvent};

#[derive(Clone, Default, Reflect)]
#[reflect(ClipEvent)]
struct Footstep {
    left: bool,
}

impl ClipEvent for Footstep {}
```

Register it, mark a time on a clip, and listen for its own signal,
`AnimationSignal<Footstep>`, with a listener on the player's entity (see
[Listening for events](#listening-for-events)):

```rust
app.register_clip_event::<Footstep>();

clip.add_event(0.42, Footstep { left: true });

fn footstep(on: On<AnimationSignal<Footstep>>) {
    let fired = on.signal();
    log::info!("left foot: {}, at weight {}", fired.signal.left, fired.weight);
}
```

A clip that loads an event whose type is not registered logs a warning naming
the clip and the type, and drops it.

### Listening for events

`AnimationSignal<S>` holds:

- `signal`, the event;
- `time`, the clip time it sits at;
- `weight`, the weight of its source in the final frame;
- `mirrored`, set when a motion matching entry plays the clip mirrored.

It is an entity signal,
triggered on the player's entity, the one with the `AnimationPlayer` and
`SkeletonComponent`, so only a `Listener` on that entity hears it; a global
listener from `app.add_listener` never does. Put one there when you spawn the
character, or from a listener on `Add<AnimationPlayer>`:

```rust
use concerto::animation::event::{AnimationEvent, AnimationSignal};
use concerto::ecs::signal::{lifecycle::Add, listener::IntoListener};

fn hear_events(on: On<AnimationSignal<AnimationEvent>>, mut steps: EventWriter<Step>) {
    let fired = on.signal();
    if fired.signal.name == name!("footstep_left") {
        steps.write(Step { loudness: fired.weight });
    }
}

fn listen_for_events(on: On<Add<AnimationPlayer>>, mut cmd: CommandQueue) {
    cmd.insert(hear_events.into_listener(), on.signal().entity);
}

app.add_listener(listen_for_events.at_preview_time());
```

- **One listener per type.** An entity carries one listener per signal type,
  and every imported event is an `AnimationSignal<AnimationEvent>`, so all of a
  player's named events go through one closure, which dispatches on `name`.
  Two features that both want them, audio and effects say, share that closure,
  or the game gives each its own event type.
- **Timing.** The signals run when `animate_targets`' commands are applied,
  after the bones' local `Transform`s are posed for the frame; their
  `GlobalTransform`s may still be last frame's.
- **Previews.** Events fire in editor previews that run an `AnimationPlayer`,
  such as scene previews, but a preview keeps only listeners marked
  `.at_preview_time()`, as above. The clip editor's preview samples the clip
  directly and fires nothing.

### Weights

Every playing source fires, with its effective weight:

- a blend gives each input its share;
- a blend space gives each corner its barycentric weight;
- a cross-fade gives the fading states theirs;
- an **Additive** node fires its clip's events at the node's weight.

A state entered with `CrossFade` fires its start
event on the first frame of the fade, at that frame's weight, about
`dt / blend_time`: 0.07 for a 0.25 s blend at 60 Hz. With `Inertialization` the
new state plays alone, so its start event fires at weight 1.
`AnimationPlayer::set_event_threshold(threshold)` drops every event whose
weight is at or below the threshold; the default, 0, drops only sources a blend
left out.

### Events in state machines

The clip node also raises each event its clock crosses as a message to the
state machines and slots above it, whatever its weight, so a transition can
wait for one with `on_message_value` (see [Messages and
signals](#messages-and-signals)). A game's event type that a transition waits for, or that `send_animation_message`
sends, also implements `AnimationMessage` and is registered with
`register_animation_message`, as `AnimationEvent` is. The raised copy stops at
the graph's root; the game hears the event only as its `AnimationSignal`.

### When an event fires

- A clip fires the events after its previous time up to and including its new
  one.
- The first update after it starts, plays again or is reset also fires its
  start time.
- A loop that wraps fires up to the clip's end and then its start time; a
  `PlayOnce` clip that ends fires up to its end.
- A paused clip, one that has not loaded, and one at rate 0 fire nothing, and a
  clip that has not yet moved still fires its start time once it does.
- Nothing else fires a span it skipped: a state machine entering a state
  restarts it, so a clip state fires its start time, but no other jump fires
  what lies between.
- A motion matching state fires nothing on its first frame: entering it resets
  the state, and it fires only once it has started playing an entry.

## Additive clips

An additive clip is layered over another pose instead of replacing it: an
overlay such as cold, wounded or fear is recorded as a full take next to a
matched neutral take, its base, and what is layered is the difference between
the two. `AnimationClip::additive()` says whether a clip is additive, as an
`Additive` (`concerto::animation::clip`):

- `Additive::None`, the default: a plain clip.
- `Additive::LocalSpace(AdditiveBase)`: additive in each bone's local space
  against `AdditiveBase::clip`, the base clip, kept by asset id.

### Making a clip additive

The importers set it from a source's import settings, a
`[settings.additive.<clip>]` table naming the base clip
([asset importing](../asset-importing.md#additive-clips)). Code can with
`set_additive`, building the base with `AdditiveBase::new(clip)` and
`with_range`, `with_base_range` and `with_root`:

```rust
use concerto::animation::clip::{Additive, AdditiveBase, ClipRange};

cold_walk.set_additive(Additive::LocalSpace(
    AdditiveBase::new(neutral_walk).with_range(ClipRange::new(0.1, 4.3)),
));
```

`set_additive` drops any delta the clip already holds, so a clip made plain, or
given a new base, samples no delta until it is built again. Then play it over
a base with an [Additive](#additive) node.

### How the delta is built

- The clip keeps its full-pose keys, so `AnimationClipNode` and the clip editor
  play it as any other clip.
- The difference, the delta, is derived data: it is built when the clip loads,
  kept in the derived data cache, and written into the clip by a cook, so a
  cooked build doesn't read the base.
- A clip whose base is missing, unset, itself additive, or whose ranges don't
  fit fails to load, with an error naming the clip and the reason.
- A clip added in code with `AssetServer::add` derives nothing, and has no
  delta.

For each frame, the delta of a bone is the clip's rotation times the inverse of
the base's, and the clip's translation minus the base's. Applied with
`apply_additive(&mut pose, &delta, weight)` (`concerto::animation::pose`), it
turns the pose's rotation by the delta, slerped from identity by `weight`, and
moves its translation by the weighted delta. At weight 1 over the base it gives
the clip back. `AnimationClip::sample_additive(time, &bone)` gives the delta at
a time, clamped to the delta, and `additive_duration()` its length.

The base is aligned by normalized time: `range` and `base_range`, in seconds,
trim each clip, the whole clip when unset, and the base's span is stretched to
the clip's, so a base twice as long is read at twice the clip's time. Keys are
taken at the clip's frame rate, its detected rate when it has none stored, or
30 frames a second, and land on both ends of `range`.

What the delta covers:

- A delta exists only for a bone and component that both clips animate; any
  other reads as identity.
- The bones in `roots`, the roots of the skeleton the source emits, keep their
  rotation delta but no translation, so an overlay adds a lean of the whole
  body but no root motion.
- Scale is never layered, and a clip's events stay on the clip, fired by the
  **Additive** node at its weight.

The graph node that plays an additive clip over a pose is **Additive**, in
[Graph nodes](#graph-nodes), and **Aim offset** plays additive aim
clips chosen by a target's yaw and pitch. Mesh-space deltas and a single-frame
or rest-pose base are not there yet.

## Messages and signals

A message is a value a graph reacts to: a type that derives `Reflect` and
`Clone`, implements the marker trait `AnimationMessage`, and is registered
with `app.register_animation_message::<M>()`, which registers the type as a
message. Call it before anything else registers `M`; a type registered
earlier is not marked as a message, which the call warns about. A message a
node raises also implements `Signal` and `EntitySignal`, because what a graph
raises reaches the character as one.

```rust
use concerto::animation::message::AnimationMessage;
use concerto::ecs::signal::{EntitySignal, Signal};

#[derive(Clone, Default, Reflect)]
struct Hit {
    strength: f32,
}

impl Signal for Hit {}
impl EntitySignal for Hit {}
impl AnimationMessage for Hit {}

app.register_animation_message::<Hit>();
```

### Sending a message

Send one to a player, and a state machine can move on it. A flinch on a hit:

```rust
use concerto::animation::message::SendAnimationMessage;

fn hurt(mut players: Query<&mut AnimationPlayer, With<Enemy>>) {
    for mut player in players.iter_mut() {
        player.send(Hit { strength: 0.8 });
    }
}

let machine = AnimationStateMachine::from_initial_state(name!("idle"), idle, |to| {
    to.to(name!("flinch"), AnimationFSMTrigger::on_message::<Hit>(), 0.1);
})
.state(name!("flinch"), flinch, |to| {
    to.to(name!("idle"), AnimationFSMTrigger::on_message::<ClipEnded>(), 0.2);
})
.build();

cmd.trigger(SendAnimationMessage { character: enemy, message: Hit { strength: 0.8 } });
```

**Ways to send.**

- `AnimationPlayer::send(message)` queues it.
- The signal `SendAnimationMessage { character, message }` does the same for
  code that holds no player: a listener the registration adds queues it on the
  character's player, and does nothing when the character has none.
- `SendReflectedMessage` does the same for a message given by its type path
  and stored value, as the editor's `send_animation_message` tool sends it.

A sent message reaches the graph only: it is not triggered on the character,
and triggering a message on the character yourself, with `cmd.trigger`, does
not reach the graph.

**How nodes read it.** The player's next update walks its graph with the whole
queue in the context:

- `context.messages()` gives every queued message in the order sent, then
  every message the drive pass raised since the last update in the order
  raised, and `context.message::<M>()` those of type `M`.
- Every node that updates reads them there: in the graph, in a state machine's
  playing states, in a slot's playing entries and in a retarget's inner graph.
- In `evaluate` and `root_motion` the list is empty, so a node that acts on a
  message later keeps what it needs in its state.
- The queue empties after the update. A paused player keeps its queue until it
  resumes.

**Stored triggers.** An `OnMessage` trigger stores the message's full type path
and finds the type by that exact path when its graph is made live, with no
fallback to a short name.

- A path that names no type registered as a message leaves a load warning, and
  that trigger never fires.
- A stored state machine that names a trigger the engine no longer has, such
  as `OnAnimationEnd`, does not apply: it loads as a `Placeholder` with a
  warning naming the unknown variant, and plays as a `PlaceholderNode`, so none
  of its states play. Re-author each such transition's trigger, usually as
  `OnMessage` of `ClipEnded`, and save the graph again.

### Raising a message from a node

A node tells the containers above it, and through them the character, what
happened with `context.raise(message)`, in `update` or in `drive`, the two
walks that hand a node a mutable context. `evaluate` and `root_motion` have no
`raise`, so a raise from them does not compile. In a node's `update`, raising
once when a condition turns true:

```rust
if health_low && !state.warned {
    context.raise(Hit { strength: 1.0 });
    state.warned = true;
}
```

- **Once.** A node raises once, on the frame or step its condition becomes
  true, not on every one it holds.
- **Up the tree.** Each state machine, slot and retarget the node plays in
  reads what each of its states, entries or inner graph raised in this update
  and passes it on to its own container, so the message reaches every ancestor
  and is never consumed. A node never sees a message raised in `update` in
  `context.messages()`.
- **To the character.** At the root, `animate_targets` triggers each message
  the graph raised in its last update on the player's entity, as its own type,
  in the order raised and after the clip events, so a `Listener<M>` on the
  character hears what the state machines heard. `animate_targets` takes the
  list as it triggers it, so each message is triggered once, and it does so
  for every player, one paused or without a `SkeletonComponent` included.
- **What stops at the root.** The clip events a clip raises reach the game
  once, as their weighted `AnimationSignal`. `ClipEnded` stops there too and is
  not a signal, so nothing on the character hears it: game code follows the
  machine's states, with `in_state`, rather than the ends of its clips.
- **Graph only.** A node that wants a message only the graph's transitions
  see, never triggered on the entity, raises it with
  `AnimationGraphContext::raise_in_graph`, as the clip node does with
  `ClipEnded`.

### Messages from the drive pass

What a node raises in `drive` waits on the player, in the order raised, across
the physics steps until its next update. That update sees it as it sees what
the game sent: every node reads it in `context.messages()`, and every state
machine matches it in its check before the update, so a transition it moves
begins at the start of that update and the next physics step drives the new
state. The same update hands it to `animate_targets`, ahead of what the update
raised, which triggers it once on the player's entity. A paused player does
not drive, so it raises nothing from `drive`.

### When a state machine moves

A state machine checks its transitions twice in each update:

1. **Before it updates its states**, it tries every transition of its current
   state, its `OnMessage` transitions first, with `OnMessage` matching only
   what the game sent this frame and what the drive pass raised since the last
   update, and takes at most one. The state it enters then updates in the same
   walk and reads the message on that frame.
2. **After the update**, it tries the current state's `OnMessage` transitions
   against what that state raised in it, and keeps the one that matches
   without taking it, so the frame is sampled from the state that raised.

The next update starts with the check before: a transition the game drives
that fires there is taken and the kept one is dropped; otherwise the kept one
is taken. So:

- a raise moves its machine at the start of the next update, and a machine
  takes at most one transition per update;
- what the game drives, a sent message, a param or `Instant`, and a message
  raised in `drive`, win over what the state raised in the same frame,
  whatever the list order;
- within one check, the matching transition that comes first in the state's
  list wins;
- a state that is fading out still raises to the machine's container, but not
  to the machine's own triggers.

**Resetting.** Resetting a state machine, which entering the state that holds
it does, puts it back in its entry state and resets every one of its states,
nested machines included. A machine inside a state starts from its entry
state, with its clips from the start, each time that state is entered.

**Waiting for a clip to end.** `AnimationClipNode` raises `ClipEnded { clip }`,
naming the clip it plays, on each frame that clip wraps, or, played once,
stops.

- `on_message::<ClipEnded>()` leaves a state when any clip below it ends, a
  looping clip's wrap or a clip at weight 0 included, which suits a state that
  plays one clip.
- A state that plays several waits on the one that matters with
  `on_message_value(&ClipEnded { clip: attack.clone() })`: a state that plays a
  one-shot attack beside a looping breath then stays through every wrap of the
  breath and leaves when the attack ends.
- The clip is matched by its asset id, so a strong or weak handle to it does
  the same.

```rust
.state(name!("attack"), attack_state, |to| {
    to.to(
        name!("idle"),
        AnimationFSMTrigger::on_message_value(&ClipEnded { clip: attack.clone() })?,
        0.2,
    );
})
```

### Standing up

`StandingNode` passes its input's pose through and raises `Stood` once that
pose stands: its `joint`, usually the hips, at `height_share` (0.85) of its
rest-pose height or higher, measured in model space, and rising slower than
`rise_speed` (0.15 m/s). With `upper` set, usually the chest, the line from
`joint` up to it must also lean no more than `max_lean` (0.3 rad) from vertical,
the same pelvis-to-chest lean a body's `BodySense` measures. Without it, a
get-up whose hips have reached their height while the trunk still bends forward
counts as standing, and a `BalanceNode` that takes over that body gives up at
once. It measures each evaluate and raises from the update
after, once per entry into its state; `Stood` is also triggered on the
character. A state over a get-up in a long take leaves on
`on_message::<Stood>()` when the body has stood up, where `ClipEnded` would wait
for the take's end.

### Waiting for a clip event

`AnimationClipNode` also raises each clip event its clock crosses, in key
order, whatever the clip's weight; the value is the one that later reaches the
game as an `AnimationSignal`. `AnimationEvent` is an animation message, so a
transition can wait for one:

```rust
.state(name!("jump"), jump, |to| {
    to.to(
        name!("fall"),
        AnimationFSMTrigger::on_message_value(&AnimationEvent { name: name!("jump_apex") })?,
        0.1,
    );
})
```

- `AnimationFSMTrigger::on_message::<M>()` fires on any message of type `M`.
- `on_message_value(&message)`, which returns an error when the message cannot
  be encoded, encodes every field of the message it is given, defaults
  included, so it fires only on a message whose fields all equal that one's.
  Above, the machine moves on `jump_apex` and ignores other names.
- To match on some fields only, build
  `AnimationFSMTrigger::OnMessage { message, value: Some(ReflectedValue::Struct(..)) }`
  by hand with just those fields; the match uses `ReflectedValue::contains`. A
  value naming a field its type lacks leaves a load warning.

### Which state is playing

`AnimationPlayer::in_state(graphs, name)` says whether a state machine playing
in the player's graph, at any depth, is in the state `name`:

```rust
fn can_attack(players: Query<&AnimationPlayer>, graphs: Res<AssetStore<AnimationGraph>>) {
    for player in players.iter() {
        if player.in_state(&graphs, &name!("idle")) {
            log::info!("ready");
        }
    }
}
```

## Reading node state

Gizmos, overlays and tools read a node's state from the player:

```rust
fn log_gains(players: Query<&AnimationPlayer>, graphs: Res<AssetStore<AnimationGraph>>) {
    for player in players.iter() {
        player.for_each_state::<Gain>(&graphs, |gain, _state, _blackboard| {
            println!("gain {}", gain.amount);
        });
    }
}
```

`for_each_state::<N>` calls the closure with each live node of type `N` in the
player's graph, nodes inside state machines and retarget nodes included, its
state and the player's blackboard. It takes the player by shared reference, so a
system that only draws takes `Query<&AnimationPlayer>` and does not mark the
player changed. `for_each_state_mut` hands out the state mutably for tests that
set a node up; it exists only under `cfg(test)` or the crate's `test-support`
feature, which a dependent crate enables in its dev-dependencies. A player whose
graph is not loaded or not yet initialized visits nothing. Order the system after
`animate_targets` to read what the last evaluation left in the state.

`for_each_node` visits every playing node whatever its type, in node order,
with the nodes of the graphs a node plays inside itself right after it. Each
`NodeVisit` holds the node's `weight`, its `report` (`clip_time` for a clip
node; for a state machine, `state_machine` with the `current` state and the
`transition` in flight as `from`, `to` and a `progress` from 0 to 1, which
under the inertialization blender is the share of the offset decayed so far)
and its `path` from the player's graph: one `NodePathStep` per graph on the
way, each the `node` index in that graph and, when the next step is inside a
state machine's state, that `state`. The last step is the node itself. An
editor shows a playing graph from it; `AnimationGraphState::for_each_node` is
the same walk from a graph state.

```rust
player.for_each_node(&graphs, |visit| {
    if let Some(machine) = &visit.report.state_machine {
        log::info!("{:?} is in {:?}", visit.path, machine.current);
    }
});
```

## Your own nodes

The node set is open: any crate can define a node.

### Defining a node

1. Derive `Reflect` and `Default`, and mark it `#[reflect(AnimationNode)]`.
2. Implement `AnimationNode` and `EditorAnimationNode`.
3. Register it in your plugin with `app.register_animation_node::<MyNode>()`
   (from `AnimationAppExt`), which registers the type and its inputs.

```rust
#[derive(Default, Reflect)]
#[reflect(AnimationNode)]
struct Gain {
    amount: f32,
}

impl AnimationNode for Gain {
    type State = ();
    type CreateInput = ();
    type UpdateInput = Res<'static, Tuning>;
    type EvaluateInput = ();
    type DriveInput = ();
    // create_state, update, evaluate, reset; root_motion and drive have defaults
}

impl EditorAnimationNode for Gain {}
```

Then register it and add it to a graph like any other node, on the result node
or on another node's context, or start a graph with
`AnimationGraph::from_node`:

```rust
app.register_animation_node::<Gain>();

graph
    .result_node()
    .input(Gain { amount: 2.0 })
    .add_input(AnimationClipNode::new(walk));
```

### State and reset

The node's fields are its data and are stored with the graph. `State` is the
per-player runtime state (a playhead, say): `create_state` makes one for each
player that uses the graph, and `update`, `evaluate` and `reset` receive it.
A node that comes to an end says so by raising a message (see [Messages and
signals](#messages-and-signals)). `AnimationPlayer::play(node, graphs)` calls the node's `reset`, so
a node restarts on `play` by resetting its state there. A node that plays graphs
inside itself, as the state machine and the retarget node do, reports them
through `inner_graphs` and their states through `inner_states`, each with the
state that plays it when the node is a state machine, and, under `cfg(test)` or
the `test-support` feature, mutably through `inner_states_mut`.

### Editor support

What a tool asks of a node beyond running it lives on `EditorAnimationNode`, which
`register_animation_node` requires; a node with nothing to add writes
`impl EditorAnimationNode for X {}`. Its `describe` returns one line saying what
the node does now, shown by the editor; it is none unless the node overrides it,
as a clip does with its time and the state machine with its current state and
transition.

`input_slots`, on `EditorAnimationNode`, says which inputs the node takes, in the order `evaluate`
receives them in `evaluated_inputs`: `InputSlots::None` for a node that reads
none, as a clip does; `InputSlots::Fixed` with a name for each, as a layer's
`base` and `overlay`; or `InputSlots::Variable` for any number, as a blend
takes. A node that keeps data for each input, as the blend space keeps a point,
also implements `input_added(index)` and `input_removed(index)`, which an
editor calls when it gives the node an input or takes one away.

### What a node reads

Four associated types say what the node reads in each walk of the graph, and
each walk hands it the data already fetched (`&Res<Tuning>` above):

| Walk | Method | Input type |
|---|---|---|
| create | `create_state` | `CreateInput` |
| update | `update` | `UpdateInput` |
| evaluate | `evaluate` | `EvaluateInput` |
| drive | `drive` | `DriveInput` |

- Each is a read-only system input: `Res`, `Option<Res>`, a read-only `Query`,
  or a tuple of them; `()` reads nothing. The clip node reads
  `AssetStore<AnimationClip>` and the state machine
  `AssetStore<AnimationGraph>` this way.
- The systems that walk graphs, `initialize_animation_players`,
  `update_animation_players`, `animate_targets` and
  `drive_animation_players`, each declare the union of their walk's inputs over
  every registered node, and nothing else, so `animate_targets` never declares
  what only an update reads.
- A node whose input is missing, or whose type was registered without
  `register_animation_node`, is skipped in that walk with a warning. A node
  skipped in the create walk has no state: it is never updated, and in
  `evaluate` it gives its parent the rest pose at full weight, with one warning
  until the player's graph is initialized again.

**The context.** `AnimationGraphContext` carries only the player's own data:

- its blackboard, its skeleton, and its root bone in `evaluate`;
- in `evaluate`, `model_to_world`: the transform of bone 0's parent, or
  identity when it has none. It is this frame's: the character has already
  moved by this frame's root motion when `evaluate` runs, so a node that reads
  the world reads where the character is now;
- `entity()`, the entity of the player being walked, which a node passes to a
  typed input, such as a `Query`, to read the character's other components;
- in `update`, the messages the game sent the player, and the messages the
  node raises (see [Messages and signals](#messages-and-signals)).

### Evaluating a pose

`evaluate` writes an `AnimationFrame`: a `Pose`, the joints in bone order, with
the clip events its sources fired this frame. Its inputs
arrive as `EvaluatedFrame`s, each a frame and the weight its node carries.
A frame carries no root motion; that has its own method, below.
The frame carries the clip events its sources fired this frame
(`AnimationFrame::events`), and `copy_from` and `blend` carry them along,
weighted as the joints are. A node that builds its output without `copy_from`
or `blend` must forward its inputs' events itself, with
`AnimationFrame::push_event`, or they never reach the player.

### Pose attributes

A frame also carries typed per-bone attributes beside its joints, in
`AnimationFrame::attributes`. An attribute is a type that implements
`PoseAttribute`: its `neutral` value, read on every bone of a frame no node set
it on, and how two values `blend` by weight. Nothing is registered:

```rust
use concerto::animation::attribute::PoseAttribute;

#[derive(Clone)]
struct Stiffness(f32);

impl PoseAttribute for Stiffness {
    fn neutral() -> Self {
        Stiffness(0.0)
    }

    fn blend(&mut self, self_weight: f32, other: &Self, other_weight: f32) {
        let total = self_weight + other_weight;
        if total > 0.0 {
            self.0 = (self.0 * self_weight + other.0 * other_weight) / total;
        }
    }
}

output.attributes_mut().channel_mut::<Stiffness>(bone_count)[spine] = Stiffness(0.8);
let stiffness: Stiffness = frame.attribute::<Stiffness>(spine);
```

**How combiners treat them.** Every combiner blends them with the joints:

- `copy_from` and `blend` carry them, so the blend node, blend spaces and the
  cross-fade blend them by weight;
- a layer blends them per bone by its mask weight times its layer weight, in
  either space;
- additive and aim offset nodes keep their base's;
- the inertialization blender keeps the source's attributes and blends them
  over the destination's as the destination changes, the source's share
  halving every halflife;
- a retarget node drops them, since they belong to the skeleton that set them.

**Held values.** A transition that holds attributes after their source stopped
playing, the snapshot of a cross-fade interrupted mid-fade and the source
attributes an inertialization fades out, holds each value's
`PoseAttribute::frozen`. The default is the value unchanged, which suits a
target. An attribute carrying closed-loop output, such as a force a balance
controller computed for the body as it was, returns it with that output
dropped to neutral, so the held value stops pushing.

The player keeps the last evaluated frame's, read with
`AnimationPlayer::attributes`, and none once its graph gives no frame.

### The drive pass

A second walk of the graph, the drive pass, gives the attributes a physics step
reads. Only attributes are read and written, and the graph does not advance.

**Who runs it.** `drive_animation_players`, the animation crate's system, runs
it each fixed step in `LateFixedUpdate` inside `AnimationDriveSet`, which a
system orders itself against. It is the only caller: a game does not call
`drive` from its own system.

- For each player with a skeleton, paused or not, it walks the graph with the
  player's entity, its skeleton and its `InputSet<DriveNodeInputs>`, calling
  each node's `drive(state, input, context, bone_ids, inputs, pool, output)`
  from the leaves up.
- It keeps the attributes of the result, read with
  `AnimationPlayer::drive_attributes`. A paused player, or one whose graph
  gives no frame, keeps none.

**What a node does in it.** The default copies the first input's, so only a
node that asks something of physics or combines inputs overrides it:

- the blend node, blend spaces and the cross-fade blend by weight;
- a layer blends by the mask it resolved in its last `evaluate`;
- a state machine drives the states it plays without advancing. Under
  inertialization the drive frame is the destination's alone.

**The drive context.**

- A node advances its physics-side state in `drive` at the step's
  `DriveContext::delta_time`.
- The context also gives the player's `blackboard()`, `root()`, `skeleton()`
  and `entity()`, and `bone_ids` are the skeleton's, as in `evaluate`.
- A `DriveInput` may not name what the drive writes, the `AnimationPlayer`; one
  that does panics when `drive_animation_players` is initialized.
- The context is mutable, and a controller that decides something in the
  physics step, such as giving up on a balance it cannot hold, says so with
  `context.raise(message)`: the graph acts on it at the player's next update,
  as on a sent message, and the character hears it once (see
  [Messages and signals](#messages-and-signals)).

**Drive weight.** `DriveContext::weight` is how much of the node's drive frame
reaches the player's: the product of the shares every combiner above it gives
it, 1 at the root.

- A blend gives each input its weight over the sum of the positive ones, a
  blend space each corner its barycentric share, a layer its overlay the
  layer's weight and its base 1, and a cross-fade each state its share of the
  stack, so a state fading out drives at the weight it has left.
- A node that drives at less than full weight can scale what it asks of
  physics, stop planning what it cannot carry out, or wind down as its state
  fades.
- The walk works the weights out from the root down before any node drives,
  asking each node for `drive_shares(state, context, shares)`: `shares` holds
  its inputs' node weights in slot order, and the node overwrites them with
  each input's share of its drive frame.
- The default gives each input with a positive weight its weight over their
  sum, as the default `drive` blends them, so a node that overrides `drive` to
  compute its own blend, like a blend space or a layer, overrides
  `drive_shares` with it.
- A retarget node does not drive the graph it plays.

**Which attributes to read.** Whatever acts on physics reads
`drive_attributes`, written each fixed step, and not `attributes`, written by
the frame's `evaluate`. The two passes run at different rates, and during a
transition, a layer change or a fade they can come from different blends, so
reading both could pair one part's decision with another blend's command.
`attributes` is for consumers that run at frame rate, such as effects and
sounds that follow the drawn pose.

### Root motion from a node

A node gives root motion with `root_motion(state, input, context, bone_ids,
inputs)`, which returns a `RootMotion`. `update_animation_players` calls it for
every node after the whole graph's `update`, from the leaves up, with the node's `UpdateInput`, so `inputs` holds
each input's root motion and the weight its node carries, and the state is the
one `update` just left. The default returns the first input's, or
`RootMotion::IDENTITY` for a node with none, so a node that only changes the pose
overrides nothing. A node that makes motion overrides it, as a clip does with the
delta of its root since the last frame, and a node that combines inputs weights
them, as a blend does. It runs before `evaluate`, so it reads what `update`
decided and never the pose.

### Editing a graph from a tool

A tool that edits a graph reads it and puts it together without the builder.
`node_indices()` lists every node, `node(index)` gives its `AnimationNodeData`,
`result_index()` names the result node, and `inputs(index)` gives a node's
inputs in slot order, the order they were added and the order `evaluate`
receives them in. `insert_node(data)` adds a node with no parent, from
`AnimationNodeData::of(&node)` or `AnimationNodeData::from_live(boxed)`, and
`connect(parent, child)` appends `child` as `parent`'s next input. It answers
a `ConnectError` and changes nothing when `child` already has a parent, is the
result node, would close a cycle, or either index is not a node of the graph.
`node_mut(index)` and `AnimationNodeData::live_mut()` reach a live node to edit
it through `as_reflect_mut`.

### Stored and live nodes

A graph holds each node as an `AnimationNodeData`, written to a `.gasset` file
as its registry `type_name` plus its reflected value. A node added in code or
read from disk is `Stored`; `make_live` builds it `Live`, and the asset server
runs `make_live` in `on_load`, so a graph loaded from disk and a graph built in
code both go live when they reach the asset server: `assets.add(graph)` runs it
before the handle resolves. A player skips a graph that is not live. A node
whose type is not registered, or whose stored value does not apply, becomes a
`Placeholder` that plays as a `PlaceholderNode`, passing its first input
through, and a warning is logged and kept in `AnimationGraph::load_warnings()`.
The placeholder keeps the stored value, so saving the graph does not lose the
node, and a later `make_live` with the type registered builds it.

Handles inside a node (the clip of an `AnimationClipNode`, the state graphs of
an `AnimationStateMachine`) are stored as asset ids and loaded again by
`make_live`. Keep the clip and state graph handles you give to a builder alive
until `assets.add(graph)` has run.

## Retargeting

Motion recorded on one skeleton can play on another. A **retarget rig** describes
each skeleton in shared terms, a **pose retarget** maps one pose across, and the
**retarget node** does it every frame inside a graph.

### Retarget rigs

A `RetargetRig` (`concerto::animation::retarget`) describes one skeleton in
terms another skeleton's rig can match, so that motion recorded on one can be
played on the other. It holds:

- `skeleton`, the skeleton it describes;
- `root`, the retarget root: the pelvis, `Hips` on LAFAN1 and `pelvis` on UAL1;
- `motion_root`, optional, a bone above the root that carries the character's
  ground motion, such as UAL1's `root`. Without one the retarget root carries
  it, as on LAFAN1;
- `chains`, named runs of bones;
- `reference`, the pose the rig is aligned in, and `corrections` on top of it;
- `goals`, named IK goals on bones such as the feet and hands.

A `RetargetChain` is a `name`, a `start` bone and an `end` bone below it, and
its bones run from `start` down to `end`; a single-bone chain has
`start == end`. Chains are matched across rigs by name alone. Names are free
text, but rigs written apart match only when they agree, so use these:

| Chain | From | To |
|---|---|---|
| `spine` | first spine bone | last spine bone |
| `neck` | first neck bone | last neck bone |
| `head` | head | head |
| `clavicle_l`, `clavicle_r` | clavicle / shoulder | clavicle / shoulder |
| `arm_l`, `arm_r` | upper arm | hand |
| `leg_l`, `leg_r` | thigh | foot or ball |
| `thumb_l` … `pinky_l`, `thumb_r` … `pinky_r` | first finger bone | last finger bone |

Nothing checks a rig's names against the table, and chains may share bones.

A `RetargetGoal` is a `name` and a `bone`, the tip of a two-bone limb: the
goal bends the bone's parent, the mid, and the mid's parent, the root, so a
goal on the ankle bends the knee and the thigh. Goals, like chains, are
matched across rigs by name alone, and these names are recommended:

| Goal | Bone |
|---|---|
| `foot_l`, `foot_r` | foot / ankle |
| `hand_l`, `hand_r` | hand / wrist |

A goal never bends the pelvis: its mid and root may not be the rig's root or
motion root, or above either.

The reference pose is `ReferencePose::Rest`, the skeleton's rest pose, or
`ReferencePose::ClipFrame { clip, time }`, the rest pose with every channel of
the clip sampled at `time`; a bone the clip has no channels for keeps its rest
pose, and a one-key channel writes nothing, as in the player. Each
`BoneCorrection` then turns its `bone` by `rotation` in the bone's own space,
after the pose's rotation: the local rotation becomes `rotation * correction`.
Two corrections on one bone both apply, in list order. There is no absolute
per-bone override.

A rig is made from the content browser's New menu and edited in the editor, or
in code. With `concerto-animation-editor` installed it opens in the rig tab: a
bone tree to assign chains and roots, a preview of a second rig's character
beside it, and the inspector, whose bone fields pick from the named skeleton's
bones (see that crate's README). Without it, the rig opens in the generic
inspector:

```rust
use concerto::animation::retarget::{BoneCorrection, RetargetChain, RetargetGoal, RetargetRig};

let rig = RetargetRig::new()
    .with_skeleton(skeleton)
    .with_root("pelvis")
    .with_motion_root("root")
    .with_chain(RetargetChain::new("spine", "spine_01", "spine_03"))
    .with_chain(RetargetChain::new("head", "Head", "Head"))
    .with_correction(BoneCorrection::new("upperarm_l", Quat::from_rotation_z(0.5)))
    .with_goal(RetargetGoal::new("foot_l", "foot_l"));
```

**Resolving.** `rig.resolve(&skeleton, clip)` turns it into a `ResolvedRig`,
holding:

- the bone indices of the root, the motion root and each chain
  (`chain(name)` finds one);
- the tip, mid and root indices of each goal, in list order (`goal(name)`
  finds one);
- the reference pose in local and model space;
- `root_height`, the root's height above the model origin with model +Y up.

It takes the skeleton and, for a `ClipFrame`, the clip. A rig loaded through
the `AssetServer` loads both through its own handles when it loads, so they
arrive without the caller asking.

It fails with a `RigError` naming the bone or chain:

- an invalid skeleton, an empty or unknown bone;
- a motion root that is not above the root;
- an unnamed or duplicate chain, or a chain end not below its start;
- an unnamed or duplicate goal (`UnnamedGoal`, `DuplicateGoal`), a goal bone
  with no parent and grandparent (`GoalTooHigh`), or a goal that would bend
  the root or the motion root (`GoalBendsRoot`);
- a missing clip, a time that is not finite, or a clip with no channels for
  the skeleton;
- a root height that is not finite or not above 0.1 mm.

The solve that plays one rig's motion on another is `PoseRetarget`, below, and
`RetargetNode` runs it in a graph every frame. Clips derived from it are coming
(#589).

### Retargeting a pose

A `PoseRetarget` (`concerto::animation::retarget`) plays a pose of one
skeleton, the source, on another, the target. It is built once from the two
sides' resolved rigs, each beside the skeleton it was resolved against, and
applied as often as needed without allocating:

```rust
use concerto::animation::retarget::PoseRetarget;

let source_rig = lafan_rig.resolve(&lafan_skeleton, None)?;
let target_rig = ual_rig.resolve(&ual_skeleton, None)?;
let mut retarget = PoseRetarget::new(&source_rig, &lafan_skeleton, &target_rig, &ual_skeleton)?;

let mut pose = ual_skeleton.rest_pose.to_vec();
retarget.retarget_into(&source_pose, &mut pose)?;
```

`retarget_into(source, out)` takes a full pose of the source skeleton, in bone
order, and writes a full pose of the target into `out`. Full means with the
root motion still in it, as a clip holds it. A graph pose, net of root motion,
is not one, with one exception: the root is measured from the source rig's
reference, so a pose netted against the source reference's root joint gives a
target pose netted against the target reference, with no ground offset. That
is the pose `RetargetNode`, below, hands the solve.

**Chains.** Each target bone in a chain the source also has turns in model space as the
source chain turns: its model rotation's change from the target's reference
pose is the source bone's change from the source's reference pose. The rigs'
reference poses are what is compared, so each bone's local axes do not matter,
and LAFAN1's `Hips` and UAL1's `root` need no correction for theirs. What
does matter is that the two reference poses are the same pose in model space:
the same up, the same facing and the same stance, such as both in a T-pose. When
they differ, align them with a `ClipFrame` reference or `BoneCorrection`s. Chains
with different bone counts are mapped by normalised length along the chain, the
source's change slerped between the two source bones around each target bone;
a single-bone target chain takes the source chain's start.

**Everything else.** The target keeps the rest from its reference pose. Before goals are solved, a
bone in no shared chain keeps its reference local rotation, a chain only the target has keeps its
reference pose, and a chain only the source has is ignored. Every bone but the
root and the motion root keeps its reference local translation and scale.

**The root.** The target root turns as the source root does and moves by the source root's
offset from its reference, scaled on all three axes by `scale()`, the target
root's reference height over the source's. A target motion root takes the
source motion root's turn and scaled offset when the source rig has one. When
it has none, the target motion root takes the ground part of the root's motion:
its turn about +Y and its scaled offset along X and Z. The root, below it,
still reaches its full position and turn. A target without a motion root
carries all of the motion on its root. `scale()` is also the factor for
mapping root motion by hand.

**Goals.** After this FK pass, each goal both rigs name moves the target limb with the
two-bone IK of `concerto::animation::ik`. The pairs run in the target rig's
goal order, and a goal on one rig only is not solved. A pair's full goal is the
target tip's reference position plus the source tip's movement from its
reference, relative to the source root and scaled by `scale()`, measured from
the target root. The part that comes from the reference poses, the target
tip's reference offset from its root less the scaled source one, turns with
the root's turn about +Y, so the spacing of the feet follows the character's
facing and the result is the same whether the pose still holds its root motion
or not. A source ankle at its reference height therefore puts the
target ankle at the target's own reference height, a planted source foot gives
a fixed target goal, and a stride scales as root motion does. The goal is the
FK tip position moved toward the full goal by the pair's `weight`, and
`softness` eases the reach near full extension. The solve turns the limb's root
and mid; the tip keeps the model rotation the FK pass gave it, and the bones
below it, such as toes and fingers, follow. With `Hinge::Off` the knee or elbow stays on the side
the FK pass bent it to, and with a hinge it bends about the hinge; a goal out of reach straightens the limb toward it, and
no bone changes length. Each pair sees the pose the pairs before it left.

**Goal settings.** Every pair starts at weight 1 and softness 0.
`set_goal(&settings)` replaces one pair's, from a `RetargetGoalSettings { goal, weight, softness, hinge }`
built with `RetargetGoalSettings::new(goal)`, `with_weight`, `with_softness` and
`with_hinge`. The `hinge` is `Off` by default and, as in two-bone IK, bends the
target limb about an axis in the target mid bone's frame. The
weight is clamped to [0, 1], and a weight of 0, or NaN, leaves the FK result
exactly. A name the two rigs do not both
have fails with `RetargetError::UnknownGoal { goal }` and changes nothing:

```rust
use concerto::animation::retarget::RetargetGoalSettings;

retarget.set_goal(&RetargetGoalSettings::new("foot_l").with_softness(0.05))?;
retarget.set_goal(&RetargetGoalSettings::new("hand_r").with_weight(0.0))?;
```

**Errors.** `new` and `retarget_into` fail with a `RetargetError`:

- `RigNotForSkeleton { side }` from `new`, when a rig's pose lengths, bone
  indices, goal bones, motion root or root height do not fit the skeleton
  beside it, or the skeleton is invalid;
- `NoSharedChain` from `new`, when the rigs share no chain name;
- `PoseLength { side, .. }` from `retarget_into`, when the source pose or `out`
  has the wrong number of bones; it then writes nothing.

**Limits.** Bone scale is assumed uniform: rotations are composed without it, so under a
non-uniform scale a chain bone's turn and the root's position are solved in
slightly different frames. A source pose with non-finite values gives
non-finite values in `out`.

### The retarget node

`RetargetNode` (`concerto::animation::retarget`) plays motion made for one
skeleton on another, every frame. It owns an inner graph, evaluated on the
source rig's skeleton, and retargets each frame of it onto the player's
skeleton with a `PoseRetarget`. `RetargetNode::new(graph, source, target)`
takes the inner graph and the two rigs; the target rig's skeleton must be the
player's. The node is a leaf, with no inputs, and anything can sit above it:

```rust
use concerto::animation::retarget::RetargetNode;

let inner = assets.add(AnimationGraph::from_node(AnimationClipNode::new(walk)));
let lafan_rig = assets.add(lafan_rig);
let ual_rig = assets.add(ual_rig);

let mut graph = AnimationGraph::new();
graph
    .result_node()
    .add_input(RetargetNode::new(inner, lafan_rig, ual_rig));
cmd.insert(AnimationHandleComponent::new(assets.add(graph)), entity);
```

**Inside the node.** The inner graph shares the player's blackboard, so its parameters are the
player's, and the player's `AnimationRootBone` reaches it as the source
skeleton's root, netted against the source rig's reference root joint (see
[Retargeting a pose](#retargeting-a-pose)). The output pose is then net of
root motion against the target reference, and the node's root motion is the
inner graph's, with its translation multiplied by `scale()` and its rotation
unchanged. The inner frame's attributes are dropped, since the two skeletons
share no bone indices; set them over the retarget node instead. Clip events fired in the inner graph reach the player as its own,
and what the inner graph raises, its clips' `ClipEnded` among it, goes on up
to the containers above the node. `AnimationPlayer::for_each_state` also visits
the nodes inside the inner graph, which is how motion matching's gizmos find a
matcher under a retarget node.

**The drawn pose.** In `update`, `AnimationGraphContext::drawn_pose` gives a node the local pose the
character's bones were last drawn with, read from their `Transform`s before the
frame's update, such as the pose a ragdoll left. Inside the inner graph it is
that pose run through a reverse `PoseRetarget`, from the target rig onto the
source, which the node builds when it starts; when the rigs do not retarget that
way the node warns once and its inner graph has no drawn pose, while it still
plays. The reverse solve gets none of
the node's `goals` settings, and scales the root by the two rigs' root heights.
This is how a motion matcher in `FromDrawnPose` mode, under the retarget node,
matches a pose drawn on the player's skeleton against a database on the
source's. Outside `update`, and for a player with no bones to read, there is no
drawn pose.

**Goal settings.** Every goal both rigs name is solved at weight 1 and softness 0 unless the
node's `goals` say otherwise. Each `RetargetGoalSettings` in that list,
added with `with_goal`, sets one goal's weight and softness, and a later entry
for the same goal wins. The list is set in code, as the editor does not edit a
graph's nodes:

```rust
use concerto::animation::retarget::{RetargetGoalSettings, RetargetNode};

let node = RetargetNode::new(inner, lafan_rig, ual_rig)
    .with_goal(RetargetGoalSettings::new("foot_l").with_softness(0.1))
    .with_goal(RetargetGoalSettings::new("foot_r").with_weight(0.0));
```

An entry naming a goal the two rigs do not both have logs one warning and is
ignored; the node still plays. The node reads its settings and both rigs'
goals when it starts, so an edit to a rig's goals reaches a node that is
already playing only once the node restarts.

**Before it plays.** Until the player's skeleton, both rigs, their skeletons, a `ClipFrame`
reference clip and the inner graph have loaded, the node gives the rest pose
and raises nothing. The inner graph also sees the player's
`model_to_world`, but at the source's scale, so nodes that read the world, such
as foot placement, IK and look-at, go above the retarget node, on the target
skeleton, not inside its inner graph.

**Refusals.** The node refuses:

- a rig that does not resolve, or a target rig whose skeleton is not the
  player's, and gives the player's rest pose;
- a retarget node in its inner graph, directly or in a loaded state of a
  state machine there, a solve that `PoseRetarget::new` refuses, or an inner node,
  in the inner graph or in a loaded state of a state machine there, whose
  `CreateInput` is not also an update input, which would get no state inside
  the node's update, and gives the target rig's reference pose.

Each refusal logs one warning naming it, and the node then raises nothing, so
a state that waits on `ClipEnded` above it never leaves on it. It stays refused until the player's graph changes: fixing or
reloading the inner graph or a rig does not bring it back. A player skeleton
whose bones change while the node plays fails it the same way, at the rest
pose. A pose the solve rejects while playing gives the rest pose with no root
motion, still passes the events, and warns once.

Next: [Physics and gameplay](08-physics-gameplay.md).
