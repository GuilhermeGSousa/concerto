# Networking

`concerto-net` keeps a set of entities equal across machines. One machine
hosts and simulates; the others join and copy it. It is built for small co-op
sessions on a good connection: there is no client prediction, so a joiner's
own character moves when the host's answer arrives.

Not built yet: matching the entities of a scene file between machines, and
smoothing of received transforms.

## Setting up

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

## The in-memory transport

```rust
use concerto_net::memory::MemoryTransport;

let listener = MemoryTransport::listen();
host_session.host(Box::new(listener.transport), 3)?;
joiner_session.join(Box::new(listener.address.connect()))?;
```

`MemoryAddress::set_faults` makes the connection lose and delay unreliable
messages, to test a game against a poor network.
