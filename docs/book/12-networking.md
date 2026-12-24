# 12. Networking

Concerto can run a small co-op game on several machines. One player hosts and
simulates the game; the others join, send what they want their characters to
do, and see the host's result. There is no client prediction: on a joiner,
your own character moves when the host's answer comes back, which suits a LAN
or a good connection. It runs natively only, not in the browser.

Networking is not in `DefaultPlugins`. Turn on the feature and add the plugin:

```toml
concerto = { path = "../concerto", features = ["net-renet"] }
```

```rust
use concerto::{DefaultPlugins, NetworkPlugins};

app.register_plugin(DefaultPlugins)
    .register_plugin(NetworkPlugins);
```

The `net` feature alone brings sessions without the UDP transport.

## What to replicate

Mark the entities every player should see, and register the component types
to carry:

```rust
use concerto::net::{plugin::ReplicateApp, replicated::Replicated};

app.replicate::<Health>();

cmd.spawn((Replicated, Health { points: 5 }, Transform::default()));
```

A replicated type derives `Component`, `Reflect` and `Default`. `Transform` is
registered for you, and smoothed on the joiners. Everything else on the entity
stays where it is, so a joiner needs another way to get a mesh or a collider:
make the thing a scene and replicate its link, or add those parts in a system
that runs on every machine.

```rust
use concerto::scene::link::SceneLink;

cmd.spawn((SceneLink::new(assets.load(LEVEL)), Replicated));
```

Each joiner loads that scene from its own content. Nodes marked `Replicated`
in the editor then follow the host's; the rest are local to each machine.

## Hosting and joining

```rust
use concerto::net_renet::{HostSession, JoinSession};

cmd.trigger(HostSession { port: 7777, max_joiners: 3 });
cmd.trigger(JoinSession { address: "192.168.1.20:7777".parse()? });
```

The `Session` resource says where you are: `Offline`, `Connecting`, `Syncing`
or `Live`. `LeaveSession` ends a session, and a `SessionEnded` event says why
one ended: you left, the connection was lost, or the host refused you because
your build or content differs from its own.

## The host simulates

On a joiner every replicated entity is a `Mirror`: it copies the host. Systems
that decide things, such as AI or damage, must leave mirrors alone, or a
joiner would fight the host:

```rust
use concerto::foundation::mirror::Mirror;

fn regenerate(mut wounded: Query<&mut Health, Without<Mirror>>) { /* … */ }
```

The engine's own simulation already does: a mirror's physics body follows its
`Transform`, and animation still runs on each machine from the replicated
state.

## Giving a joiner a character

Each connection is an entity with a `Peer` component. Spawn a character when
one appears, and name the peer as its `Owner`:

```rust
use concerto::net::{replicated::{Owner, Peer}, session::Session};

fn welcome(on: On<Add<Peer>>, session: Res<Session>, assets: Res<AssetServer>, mut cmd: CommandQueue) {
    if session.is_host() {
        cmd.spawn((SceneLink::new(assets.load(HERO)), Replicated, Owner(on.signal().entity)));
    }
}
```

The owner writes the owner-written components of that entity, and of the
nodes its scene spawns: `DesiredMotion`, and any type you register with
`replicate_from_owner`. On the owning machine those entities carry `Owned`, so
the system that turns input into intent runs there:

```rust
use concerto::net::replicated::Owned;

fn steer(input: Res<Input>, mut heroes: Query<&mut DesiredMotion, With<Owned>>) { /* … */ }
```

The host accepts those values and sends them to everyone else. A joiner's
keys and sticks never leave its machine, only what they amount to. For
something that happens once, such as "open this door", write it as a
component the owner sets and the host clears.

When a player drops, the host despawns its `Peer`; react to `On<Remove<Peer>>`
to remove, freeze or keep its character.

[docs/networking.md](../networking.md) has the rest: delivery, shared scenes
in detail, smoothing, the in-memory transport for tests, and what is not
built.
