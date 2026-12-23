# Networking

`concerto-net` keeps a set of entities equal across machines. One machine
hosts and simulates; the others join and copy it. It is built for small co-op
sessions on a good connection: there is no client prediction, so a joiner's
own character moves when the host's answer arrives.

## Setting up

A game built on the root crate turns on the `net-renet` feature (or `net`
alone, without the UDP transport) and registers `concerto::NetworkPlugins`
after `DefaultPlugins`. That adds `NetPlugin` and `RenetPlugin`, registers
`DesiredMotion` as owner-written, orders `NetSet::Send` after the physics step
and `NetSet::Interpolate` before `interpolate_body_transforms`. The crates are
re-exported as `concerto::net` and `concerto::net_renet`. Built by hand:

```rust
use concerto_net::plugin::{NetPlugin, ReplicateApp};

app.register_plugin(NetPlugin);
app.replicate::<Health>();
app.replicate_from_owner::<DesiredMotion>();
```

`NetPlugin` needs `TimePlugin`. A replicated type derives `Component`,
`Reflect` and `Default`. Every machine registers the same types: the host
refuses a joiner whose types, their layouts, or content registry differ, and
the joiner's `SessionEnded` event says which.

## What is replicated

An entity is replicated when it carries `Replicated`, and only its components
of registered types are sent. Fields marked `#[reflect(skip)]` stay local. An
entity reference inside a component (`SceneEntityRef`) arrives pointing at the
joiner's copy of that entity, or at nothing when the target is not replicated.
A `ChildOf` whose parent is replicated is carried too.

A joiner's `Replicated` entities are exactly the host's. Each is a `Mirror`
(`concerto_foundation::mirror`): simulation systems skip it with
`Without<Mirror>`, and a `Replicated` entity a joiner made itself is despawned
when it goes live. A joiner changes values, never structure.

## Shared scenes

A scene is shared by replicating its link. The host spawns
`(SceneLink::new(scene), Replicated)`; each joiner receives the link, loads the
scene from its own content and spawns the nodes itself. A node marked
`Replicated` in the scene file is then matched to the host's by its node id,
through nested links too, and from there follows the host like any other
replicated entity. Nodes without `Replicated` are local on every machine.

- Nothing is shared by default: the startup scene's link is not `Replicated`.
  A `Replicated` node under a link that is not is logged once and not sent.
- A run-time entity arrives with its registered components only, so no mesh
  or collider. Spawn run-time things that need more as links to scenes.
- `Owner` on a replicated link covers every replicated node the link spawns.
- A joiner stays `Syncing` until every shared scene has loaded and matched,
  and a late joiner drops the nodes the host has already despawned.
- The host changes scene by despawning one link and spawning another; joiners
  follow, with no separate path.
- A shared scene that is refused on a joiner ends its session with
  `SessionEnd::Content`. A scene edited on one machine without changing its
  ids passes the connect check; a node the joiner's copy lacks is logged and
  skipped.

## Sessions

`Session` is a resource that is always there, `Offline` outside a session.

| State | Meaning |
|---|---|
| `Offline` | No session. |
| `Connecting` | A joiner is reaching the host. |
| `Syncing` | A joiner was welcomed and is receiving the host's state. |
| `Live` | Running. A host is live as soon as it starts. |

A session starts when a transport is handed to `Session::host` or
`Session::join`, and ends with the `LeaveSession` signal, a refusal or a lost
connection; each ending writes a `SessionEnded` event. When a joiner's session
ends its mirrors are despawned. When the host leaves, its entities stay.

A player can join at any time: a late joiner first receives every replicated
entity as it is now.

## Peers and ownership

Each connection is an entity with a `Peer` component: one per joiner on the
host, one for the host on a joiner. React to `On<Add<Peer>>` and
`On<Remove<Peer>>`.

```rust
fn welcome(on: On<Add<Peer>>, session: Res<Session>, mut cmd: CommandQueue) {
    if session.is_host() {
        cmd.spawn((Replicated, Hero, DesiredMotion::default(), Owner(on.signal().entity)));
    }
}
```

`Owner(peer)` on the host hands an entity's owner-written components to that
joiner: the types registered with `replicate_from_owner`. The joiner's copy
carries `Owned`; what it writes there goes to the host, which accepts it and
sends it on to the other joiners. A joiner's input never crosses the wire,
only its result. The host ignores a value for an entity the sender does not
own.

When a joiner drops, its `Peer` is despawned first, so `On<Remove<Peer>>`
still finds its entities by `Owner`; the engine removes `Owner` from them on
the next fixed step, and what happens to them is the game's choice.

## Physics and characters on a joiner

A mirror with a `RigidBody` has a kinematic body that follows its `Transform`,
which the session writes; the joiner's physics world still answers ground
probes and ray tests. Motion matching runs on each machine: its springs
advance from the replicated `DesiredMotion`, so each machine animates the
character itself and poses can differ slightly between players. Mark the
capsule `Replicated`, not the skeleton, whose `Transform` each machine's
animation writes. A ragdolled character is simulated on each machine and can
land differently.

## Not built

Client prediction, web clients, relays and invites, encryption, playing as
host plus joiners in the editor, replicated resources, network signals,
replicated bone or ragdoll poses, leaving one component of a replicated entity
out, re-parenting a replicated entity after it spawned, and host migration.

## Delivery

The host sends once per fixed step, in `NetSet::Send` (`LateFixedUpdate`), and
both ends receive in `NetSet::Receive` (`First`). Spawns, despawns, inserted
and removed components travel reliably and in order. Changed values travel
unreliably: each is sent again every step until the other end acknowledges a
step that carried it, so a lost packet never holds back newer data. A system
ordered after `NetSet::Send` writes values the next step carries.

## Over the network: `concerto-net-renet`

```rust
use concerto_net_renet::{HostSession, JoinSession, RenetPlugin};

app.register_plugin(RenetPlugin);

cmd.trigger(HostSession { port: 7777, max_joiners: 3 });
cmd.trigger(JoinSession { address: "192.168.1.20:7777".parse()? });
```

`HostSession` listens on a UDP port on every interface; port 0 takes any free
one, and a `Hosting` event gives the address bound. `JoinSession` connects to
a host's address and port. A socket that cannot be opened ends in a
`SessionEnded` with the reason. The host must be reachable at that address: a
LAN, a VPN or a forwarded port. There is no lobby, invite or relay.

Connections are neither encrypted nor authenticated. Anyone who can reach the
port and runs the same build can join.

## Smoothing

Values arrive at most once per fixed step and unevenly, so a type registered
with `replicate_interpolated` is not written as it arrives on a joiner. The
joiner keeps the last few received values with the host step each belongs to,
and in `NetSet::Interpolate` (`Update`) writes the blend between the two
around its playback time, which runs two fixed steps, 66 ms, behind the newest
step received. Playback never runs ahead of what was received, and jumps
forward when it falls more than four steps behind. A teleport blends across
one step.

`NetPlugin` registers `Transform` this way; any `Blendable` component can be.
A system that reads a mirror's `Transform` in `Update` is ordered after
`NetSet::Interpolate`.

## The in-memory transport

```rust
use concerto_net::memory::MemoryTransport;

let listener = MemoryTransport::listen();
host_session.host(Box::new(listener.transport), 3)?;
joiner_session.join(Box::new(listener.address.connect()))?;
```

`MemoryAddress::set_faults` makes the connection lose and delay unreliable
messages, to test a game against a poor network.
