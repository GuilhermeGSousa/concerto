# A skill for authoring a level with the editor and Meshy

Status: approved by the owner on 2026-12-19.

Companion to `.agents/specs/2026-12-19-level-blockout-tools-design.md`, which
adds the editor tools and collider components this workflow leans on. This
spec is Markdown only: a skill, its templates and a reviewer role. Its stages
can be tried before the tools land, with the fallbacks in
[Before the tools land](#before-the-tools-land).

## Problem

An agent asked to build a level with the editor's MCP tools and Meshy produces
a level whose style is incoherent, whose architecture makes no sense, whose
lighting is poor and whose art direction drifts from asset to asset. The
causes, agreed with the owner:

- It places geometry before anything fixes the player's path, the sight lines
  or what each space is for.
- It prompts each asset on its own, so each comes back in its own style.
- It asks Meshy for architecture, which Meshy does worst.
- It leaves light, sky and fog at their defaults. The engine has shadow
  cascades, a sky, fog, ambient occlusion, bloom, auto exposure and
  tonemapping; none of them is planned.
- It grades its own screenshots, from whatever camera it happens to hold.
- It measures nothing against the character.

## Goal

A session that follows the skill produces a level that reads as one place in
one style, that a character can walk as designed, and that the owner has
approved at four cheap points before the expensive work behind each. The
level's layout is fixed at the greybox and is not touched by the art pass.

## Decisions taken with the owner

| Question | Decision |
|---|---|
| Kinds of level | Any: interior, exterior, mixed. The skill is general. |
| Existing art direction | None. Each game writes its own, once. |
| Choosing the style | The agent proposes three distinct directions, each a paragraph and a few concept images; the owner picks one. |
| Scope of style and mood | Style is fixed per game. Mood varies per level, in the level's brief. |
| Sources of geometry | Meshy and the engine's own shapes. No third-party kits. |
| Structure | Greybox boxes stay as the final walls, floors and ground. Meshy makes a trim set, heroes and props. |
| Structure materials | Set aside. Materials made in the editor are tracked in #897, and where tiling textures come from is undecided. Until then the structure stays grey and that pass is skipped. |
| Greybox to art | Every replaceable piece is its own scene from the start; the art pass edits that scene, never the level. Unique heroes too. |
| Collision | The greybox is the collision of the finished level. |
| Fit | Uniform scale, aligned by bounds, bottom centre. An asset whose proportions differ from its box by more than 15% on any axis is never stretched: it is regenerated, or its box is fitted to it in place, keeping the piece's centre and wall and clear of the route and sight lines, and recorded for the owner at the next gate (owner, 2026-12-21). The tool reports this as the share of the box the asset fills, so the rule reads: under 85% on any axis. |
| Gates | Four: paper, lit greybox, one finished corner, final contact sheet. |
| Review | A separate agent that sees the brief, the art direction and the captures, never the builder's reasoning. It blocks, for at most three rounds per pass, then hands the disagreement to the owner. |
| Greybox playtest | The agent walks the route with `play` and `send_input` and reports; the owner plays it at the gate. |
| Meshy budget | Three attempts per asset. |
| `MeshCollider` | Uneven ground only, each use listed by name in the brief. |
| No collider | Anything the character steps over, by the step height in the brief, and anything out of reach. |
| Boxes per piece | At most six. Past that the collision is simplified to what the route needs. |
| Where it lives | A skill in `.agents/skills/`; the art direction and the briefs in each game's repository. |
| Trial | One small level in the tech demo: a building's interior and its exterior approach, about 30 m across. |
| Where a session works | In the game's repository, on a branch, writing only the level's own paths. The one exception to the rule against saving into a game. |
| Design documents | `design/`, beside `content/`. |
| Greybox grid | 0.5 m for structure, 0.25 m for pieces. |
| Committed captures | Through Git LFS. |

## What ships

```
.agents/skills/level-authoring/
  SKILL.md                     the stages, the gates and the rules
  art-direction-template.md
  brief-template.md
  asset-generation.md          the Meshy procedure for one asset
  collision.md                 the collider rules
  rubric.md                    what the reviewer checks
.agents/agents/level-reviewer.md
```

`SKILL.md` opens with the front matter every skill has:

```
---
name: level-authoring
description: Use when building or dressing a game level with the editor's MCP tools and Meshy - a brief, a greybox, generated assets, lighting - or when a level built that way reads as incoherent
---
```

It stays short enough to hold in mind, about 200 lines, and points at the
other files at the stage that needs each. It is the first skill with files
beside `SKILL.md`.

`AGENTS.md` names the skill in its skills sentence and `level-reviewer` in its
roles sentence. Both directories are already linked into `.claude/`.

## What a game holds

Design documents sit outside `content/` and `assets/`, so the importer never
reads them. A source imported from `assets/<path>/<name>.glb` writes its
outputs to `content/<path>/<name>/` (`crates/import/src/config.rs:16`), so
sources go under `assets/`.

```
<game>/design/
  art-direction.md                 one per game
  art-direction/                   the chosen direction's concept images
  levels/<level>/
    brief.md
    layout.svg                     the metric plan, top down
    shots.toml                     the shot list
    assets.md                      the asset list
    walk.md                        the agent's playtest report
    captures/<gate>/<shot>.png     the captures the owner approved
    captures/<gate>/sheet.md       the contact sheet of that gate
    review/<pass>.md               the reviewer's reports
<game>/assets/levels/<level>/art/<piece>.glb     Meshy sources, with sidecars
<game>/content/levels/<level>/
  <level>.gasset                   the level scene
  pieces/<piece>.gasset            one scene per replaceable piece
  art/<piece>/                     what each source imported to
<game>/content/levels/calibration.gasset         the calibration scene
```

Only the captures of a passed gate are committed, through Git LFS: the game's
`.gitattributes` gains a line for `design/**/captures/*.png`. Captures between
gates stay in the session's scratch directory.

The calibration scene is made once per game, the first time the skill runs
there: grey ground, the game's character standing on it, one neutral light.

## The two anchors

### `art-direction.md`, per game

Written once, at the first level, and read by every later one. Its sections:

- **Statement.** One paragraph a stranger could build to.
- **Pillars.** Three, each with one image that shows it and one that breaks it.
- **Palette.** Named colours with roles (dominant, secondary, accent) and the
  albedo range every surface stays inside, so lighting set on grey holds when
  textures land.
- **Shape language.** Proportions, edges, silhouettes.
- **Materials.** Allowed finishes, roughness ranges, how worn.
- **Density.** Texel density in pixels per metre and a triangle target for
  each role: trim, hero, prop, scatter. The target is what the session asks
  Meshy for.
- **Light.** How this game lights a space, as rules.
- **Prompt prefix and negative prompt.** Verbatim text that opens every Meshy
  prompt.
- **References.** The chosen direction's concept images.

### `brief.md`, per level

- **Purpose.** What the player does here and for how long.
- **Program.** What the place is in its world: who built it, for what, what
  has happened since. Then every space, with its function. A space with no
  function is not built.
- **Metrics.** Character height and radius, step height, jump height and
  length where the game has a jump, minimum door and corridor size, stair rise
  and run, cover heights. Taken from the game's character, not invented.
- **Camera.** Kind and field of view.
- **Mood.** Three adjectives, time of day, weather.
- **Lighting plan.** Key direction, where the picture is dark and where
  bright, fog, and each light with the visible thing that emits it.
- **Landmarks and sight lines.** What the player sees from where, and what
  pulls them on.
- **Mesh colliders.** The uneven ground that takes one, by name. Usually
  empty.

## Stages

### 1. Paper

1. Write the brief with the owner's intent. Ask for anything the brief needs
   and the request does not say.
2. If the game has no `art-direction.md`: generate three directions, each a
   paragraph and three or four concept images, and stop for the owner's pick.
   Write the document from the chosen one.
3. Draw the layout in two steps. First a graph: spaces as nodes, connections as
   edges, each edge a door, an opening or a stair. Then `layout.svg`: a metric
   plan to scale, with wall thickness, the route, landmarks, sight lines and
   every light's source.
4. Write `shots.toml`: four to six vantage points at the camera's height, each
   with its name, its position, what it looks at and what it must show. One is
   marked the main shot.

**Gate 1.** The owner reads the brief, the art direction and the plan.

### 2. Lit greybox

1. Build the plan in the editor at true size, on a grid of 0.5 m for
   structure and 0.25 m for pieces. The level scene holds five groups:
   `Structure`, `Pieces`, `Zones`, `Lights`, `Gameplay`.
   - Structure: boxes, planes and ramps for walls, floors, ground and stairs,
     placed with `place_shape` from the plan's coordinates. A `plan_view`
     capture is checked against `layout.svg`.
   - Pieces: for each distinct piece, a piece scene holding one box of the
     piece's size, placed in the level wherever the piece appears. A light's
     source, a lamp or a window, is a piece like any other.
   - Zones: boxes without colliders that mark where scatter will go.
   - Gameplay: the game's spawn point, and the level's `MainCamera`.
2. Set the light from the lighting plan. The sun is a directional `Light` with
   `Sun`. The `MainCamera` carries `Sky`, `CameraEnvironment` for fog and
   ambient, `Exposure` or `AutoExposure`, `Bloom` and
   `ScreenSpaceAmbientOcclusion`. Then the lights with a source, each beside
   its source's piece.
3. Walk the route with `play` and `send_input`. Write `walk.md`: the time of
   each leg, anywhere the character sticks, and whether each sight line holds.
4. Capture every shot (see [Captures](#captures)).
5. Review, against the rubric's program, composition, lighting, scale and
   collision sections.

**Gate 2.** The owner plays the greybox and reads the contact sheet. After
this gate the level scene's layout does not change; a change to it is a return
to this stage.

### 3. One finished corner

1. Write `assets.md` from the boxes, measured with `measure`: one row per
   piece with its role, its box size, how many times the level uses it, its
   concept image, its Meshy task, the triangles Meshy reported, its attempts
   and its status.
2. Take the main shot to final quality: its trim, its hero, its props. Each
   asset follows `asset-generation.md`.
3. Capture the main shot. Review, against the whole rubric.

**Gate 3.** The owner judges the style under the real light, before the rest
of the asset list is spent.

### 4. Passes

In this order, each over the whole level, each ending in captures of every
shot and a review:

1. Structure materials. Skipped until #897: the structure stays grey.
2. Trim. Retune exposure and light intensity once after this pass, and not
   again.
3. Heroes, at each shot's focal point.
4. Props.
5. Scatter, into the zones; then delete the zone boxes.

The reviewer compares each pass with the greybox captures: silhouettes and the
pattern of dark and bright hold.

**Gate 4.** The owner reads the final contact sheet: every shot, greybox
beside final, with the reviewer's last report and the list of anything
`blocked`.

## Captures

A capture is mechanical, so that every pass is seen from the same places.

For each shot in `shots.toml`, with the scene open and not playing:
`set_camera` to the shot's position and target, then `screenshot` of the
viewport, written to a file at 1600 pixels on its long edge. Three pictures
per shot:

| Picture | How | Used for |
|---|---|---|
| Lit | As the viewport draws it. | Composition, lighting, scale |
| Unlit | `viewport_shading` with `unlit`. | Palette and albedo range |
| Colliders | `gizmos` with `Collider` set to always. | Collision |

The lit picture is only true to the game if the viewport shows the level's
exposure, bloom and ambient occlusion and the brief's field of view. Today the
editor's camera copies the `MainCamera`'s `Sky` and `CameraEnvironment` and
nothing else (`crates/editor/src/tools/environment.rs:65`), and `screenshot`
answers a picture without writing a file. The tools spec closes both.

`sheet.md` is a Markdown table of the pictures, one row per shot, greybox
beside the current pass. Nothing builds it but the session writing the table.

## One asset, start to finish

`asset-generation.md` holds this procedure. It names Meshy's tools as the
session lists them; it is written in a local session that has the Meshy
server, since this spec was written without sight of its tool names.

1. **Concept image.** The prompt is the art direction's prefix, the piece, its
   box size and proportions, and "single object, plain background,
   three-quarter view". Check the image against the art direction before
   spending a 3D generation on it. Up to three images per piece.
2. **Image to 3D**, with PBR textures, at the triangle target of the piece's
   role. Remesh if it comes back over. Each generation is an attempt; a remesh
   is not.
3. **Import** `assets/levels/<level>/art/<piece>.glb` with `import_source`. A
   regenerated asset imports over the same file, so the piece has one import
   whatever its attempts.
4. **Fit.** In the piece scene, `place_asset` the import with `fit_to` naming
   the box. The answer says how much of the box the asset fills on each axis.
   Under 85% on any axis: delete the placed entity and regenerate, or fit
   the box to the model in place and record it for the next gate. Otherwise
   remove the box's mesh and material and keep its collider.
5. **Check** in the calibration scene: the asset beside the character.
   Capture it; the reviewer reads the capture with the pass.
6. **An outlier in style** gets one retexture against the reference images,
   which counts as an attempt.

After three attempts the piece is marked `blocked` in `assets.md`, keeps its
grey box, and is reported at the next gate. Its last import stays on disk and
is named in `assets.md`: no tool deletes an asset yet (#1184, #239). The
session goes on.

## Collision

`collision.md` holds the table.

| Geometry | Collider |
|---|---|
| Structure boxes | A `BoxCollider` equal to the box |
| Stairs | One rotated box, as a ramp |
| A piece | Its greybox box, or up to six boxes on child entities |
| Round pieces | `CapsuleCollider` or `SphereCollider` once the tools spec lands; a box until then |
| Props under the step height | None |
| Anything out of reach | None |
| Triggers | `BoxCollider` with `Sensor` |
| Uneven ground | `MeshCollider`, listed in the brief |

Two open issues bear on this. The navmesh bake does not follow links (#1204),
so until it does, a piece whose collider must shape the navmesh repeats a
`BoxCollider` on the level's own node beside the link. Cylinders and convex
hulls do not exist yet (#1226).

## Light

- The light is set on the greybox and approved at gate 2.
- Every light has a visible source. At gate 2 the source is a grey piece; from
  the props pass on it is the piece's art. A light with no source is removed
  or given one.
- The key comes from one direction, the one in the brief.
- The art direction's albedo range keeps the one retune small.

## Review

`level-reviewer` is a role in `.agents/agents/`. Its front matter gives it
these tools and no others:

```
tools: Read, Grep, Glob, mcp__concerto__status, mcp__concerto__scene_tree, mcp__concerto__find_entities, mcp__concerto__inspect
```

It runs as a subagent of the builder's session, on the builder's editor. The
four editor tools look and change nothing. It cannot move the camera or take a
picture; it reads the pictures the capture procedure wrote.

Its caller gives it the brief, the art direction, `layout.svg`, `shots.toml`,
`walk.md`, `assets.md`, the pictures of the pass and the greybox pictures. It
is not given the builder's notes.

It answers `PASS` or `CHANGES`. `CHANGES` is a numbered list, each item naming
the shot, the piece or space, the rubric line it fails and what would pass.
The builder answers every item, then asks again. After three rounds on one
pass the open items go to the owner with both positions.

`rubric.md`, by section, with what each line is read from:

- **Program**, from the brief, the plan, the walk report and `scene_tree`.
  Every space has the function the brief gives it. Every opening leads
  somewhere. The walk reached every space. Walls have thickness, roofs and
  upper floors are held up, stairs meet the metrics.
- **Composition**, per shot, from the lit pictures. One focal point. The
  picture reads in greyscale. It has a foreground, a middle and a distance.
  Density varies; nothing is spread evenly.
- **Style**, from the unlit pictures and the calibration captures. Every
  surface is inside the palette and the albedo range. No asset is out of
  family; outliers are named.
- **Lighting**, from the lit pictures and `scene_tree`. The key matches the
  plan. Every light sits beside its source. Nothing is black or blown out that
  the plan did not say.
- **Scale**, from the lit pictures and the calibration captures. Doors,
  stairs, furniture and props are right against the character.
- **Collision**, from `find_entities` and the collider pictures.
  `find_entities` for `MeshCollider` lists exactly the brief's entries. The
  collider picture of each shot matches its lit picture. No piece has more
  than six boxes.

## Where a session works

`AGENTS.md` forbids any flow that saves or imports against a sibling game
repository, and `crates/editor/README.md`, `docs/asset-importing.md` and the
`editor-selftest` skill repeat it. A level is meant to be committed to its
game, so this skill is the one exception, and all four say so in the commit
that adds the skill:

- The session works in the game's repository on a branch. If the game is on
  `master`, it creates `level/<level>` first. It never pushes.
- It writes only under `design/`, `assets/levels/<level>/`,
  `content/levels/<level>/` and `content/levels/calibration.gasset`.
- Before each commit it runs `git status --porcelain` and stops if anything
  outside those paths changed. It stages by name, from the paths
  `import_source` and `create_asset` answered.
- Anything else still goes through a scratch copy.

The editor quits without saving when its client disconnects, so the session
calls `save` at the end of each step that changes a scene.

The session starts in the engine's repository, where `.mcp.json` registers
the editor and `.claude/` links the skill, and opens the game's project with
`open_project`.

## Before the tools land

| Need | Fallback with today's tools |
|---|---|
| A box to place | The session writes a unit cube as `cube.obj` with a `cube.mtl`, since an OBJ without a material is not drawn, and imports it once. Only a scene can be placed, so each box is a link to the cube's scene: its size is the link entity's `Transform` scale, and its collider a `BoxCollider` of half extents 0.5 added to the link entity. |
| Materials on structure | None, with or without the tools: no material can be made or edited in the editor until #897. The structure keeps the cube's. |
| Size of an entity | Read from the `Bounds` gizmo in a picture, by eye. The fit check is approximate. |
| Fit on placement | Scale and offset set by hand with `set_property`. |
| Top-down picture | `set_camera` high above, pitched down; perspective, not a plan. |
| Round colliders | Boxes. |
| Pictures as files | The session saves each `screenshot` reply itself, if its client can. |
| The level's look in the viewport | Lit pictures show the sky and fog but not the exposure, bloom or ambient occlusion. |

The trial level waits for the tools spec; the fallbacks are for trying a
stage early.

## How the skill is checked

A skill has no tests. It is checked by the trial level: the tech demo's small
building and its approach, taken through all four gates in a local session
with a GPU and the Meshy server. What the trial teaches goes back into the
skill before it is called done: every place the session had to guess becomes a
line in the skill, and every rule it could not follow is changed or removed.

## Not in this spec

- Gameplay scripting, encounters, enemies and navigation agents.
- Dynamic props. `RigidBody` is not reflected, so no scene can hold one yet.
- Characters and animation.
- Audio.
- Terrain sculpting. Uneven ground is a Meshy mesh or boxes and ramps.
- Materials for the structure, and where tiling textures come from.
- Any change to the editor or the engine; that is the companion spec.

## To read before the trial

The tech demo was not checked out where this was written. How a new level
scene gets its character and spawn point, and what the game's own `AGENTS.md`
asks of a session, are read there before the trial starts.
