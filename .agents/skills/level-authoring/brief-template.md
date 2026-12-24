# Brief: <level>

Game: <game>. Written <date>.

## Purpose

What the player does here, in two or three sentences, and for how long.

## Program

What the place is in its world: who built it, for what, and what has happened
to it since. One paragraph.

Then every space. A space with no function is not built. Size is width along
X by depth along Z, with a height where the space has a ceiling, and the
floor's height as `y n`.

| Space | Function in the world | What the player does there | Size (m) | Floor |
|---|---|---|---|---|

### Ground and roofs

Structure that is not a space, named so that it may be built: the ground, each
terrace or bank, each roof. Say what the player can walk on and where they can
fall.

| Structure | Extent (m) | Height | Walkable |
|---|---|---|---|

## Layout graph

Every space is a node; a corridor is a space. Every connection is an edge.

| From | To | Kind | Size (m) | Why it is there |
|---|---|---|---|---|

Kind is door, opening, stair, ramp or path. Size is width by height for a door
or an opening, and width, rise and run for a stair or a ramp.

## Pieces

Everything that is not structure: what Meshy will make, and what stays a grey
box until it does. A piece with no reason is not built. For a piece taller
than the character that stands near a sight line or between the sun and a
focal point, such as a tree, give its form and the height of its underside.

| Piece | Where | Box (m), X × Z × height | Count | Why it is there |
|---|---|---|---|---|

### Trim

The structure's boxes stay the walls, floors and ceilings and their
collision; trim pieces dress them. Every face of structure that a shot sees,
inside or out, is covered by one trim piece repeated along it: a wall panel,
a floor plate, a ceiling panel, and a frame for each door or window. Add a
run, such as cables or pipes, where the art direction asks for one. Choose
each module's size so it divides the spans it covers, from the structure
table and the plan; a module more than three times as long as it is wide
does not hold in Meshy. Ground the player only walks on outside, such as
moon dust or grass, takes scatter, not trim.

| Trim piece | Covers | Module (m), width × height × depth | Count | Why it is there |
|---|---|---|---|---|

## Metrics

From the game's character as the game spawns it: the values the game gives
it, and the component's defaults only where the game sets none. Name the
component and the file each number came from. Write `none` where the game or
the level has none.

| Metric | Value | Source |
|---|---|---|
| Character height | | |
| Character radius | | |
| Eye height | | |
| Step height | | |
| Steepest slope | | |
| Jump height and length | none, if the game has no jump | |
| Door, least width and height | | |
| Corridor, least width | | |
| Stair rise and run per step | | |
| Cover, low and high | | |

- A door is at least the character's height plus 0.3 m, and twice its radius
  plus 0.4 m.
- A corridor is at least the door's least width plus 0.2 m.
- A step rises 0.15 to 0.18 m and runs 0.28 to 0.32 m. A ramp that stands
  for stairs keeps that pitch, about 30°, and is never steeper than the
  steepest slope. A path is gentler: 1 in 4 at most.
- Cover is `none` unless the game has it.

## Camera

Kind (first person, third person, fixed) and vertical field of view in
radians, from the game's camera; the engine's `Camera::default()` where the
game sets none.

## Mood

Three adjectives. Time of day. Weather.

## Lighting plan

Colours are a name and an sRGB hex. Distances are metres.

- **Key.** Where it comes from, as a compass bearing and a height above the
  horizon in degrees, and its colour.
- **Values.** Where the picture is dark and where it is bright, space by
  space.
- **Fog.** Colour, the distance it starts at, and how thick in words; the
  number is set at the greybox.
- **Sources.** Every light the scene will hold other than the sun, with the
  visible piece that emits it. A window that only lets the sun in is not a
  light and is not listed.

| Light | Source piece | Space | Colour | Purpose |
|---|---|---|---|---|

## Landmarks and sight lines

What the player sees from where, and what pulls them on.

| From | Sees | Why it matters |
|---|---|---|

## Mesh colliders

Uneven ground that takes a `MeshCollider`, by entity name. Usually none.

## Not in this level

What a reader might expect and will not find.

## Open questions

What the owner has not answered, with the assumption taken. Empty after gate
1.

| Question | Assumption | Affects |
|---|---|---|
