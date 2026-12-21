---
name: level-authoring
description: Use when building or dressing a game level with the editor's MCP tools and Meshy - a brief, a greybox, generated assets, lighting - or when a level built that way reads as incoherent
---

# Level authoring

A level is designed on paper, built grey at true size, lit, and only then
dressed. The owner approves at four gates, each before the expensive work
behind it. Never place art before gate 2 has passed, and never change the
level's layout after it, but for fitting a piece's box to its model as
[asset-generation.md](asset-generation.md) allows.

Design: `.agents/specs/2026-12-19-level-authoring-skill-design.md`.

## Before you start

- Start the session in the engine's repository, where `.mcp.json` registers
  the editor, with `CONCERTO_GAME` naming the game's directory, such as
  `CONCERTO_GAME=../tech-demo claude`. The editor then opens that game; check
  with `status`, or open it with `open_project`.
- Read the game's `AGENTS.md`, and how its levels get a character and a spawn
  point. Run the game once and check the character moves: a spawn that
  builds the character but gives its player no input device leaves it
  standing still. That fix is game code, in a commit of its own.
- Name the level in kebab-case, such as `roadside-chapel`, and confirm the
  name with the owner. It is `<level>` in every path below.
- Work in the game's repository on a branch. If it is on `master`, create
  `level/<level>` first. Never push.
- Write only under `design/`, `assets/levels/<level>/`,
  `content/levels/<level>/` and `content/levels/calibration.gasset`. Before
  each commit run `git status --porcelain` and stop if anything else changed.
  Stage by name, from the paths `import_source` and `create_asset` answered.
- The editor drops unsaved edits when its client disconnects. Call `save` at
  the end of every step that changes a scene.
- Build the game's editor before the session starts, or the MCP server can
  time out while it compiles:
  `cargo build --manifest-path ../<game>/Cargo.toml -p <game>-editor`.
- `place_shape` needs `ShapesPlugin`, which `DefaultPlugins` brings. If the
  first `place_shape` is refused naming that plugin, stop: the game's recipe
  does not register it, and that is the owner's change to make.

## Where things go

```
<game>/design/
  art-direction.md                 one per game
  art-direction/                   its concept images
  levels/<level>/
    brief.md  layout.svg  shots.toml  assets.md  walk.md
    captures/<gate>/<shot>-lit.png, -unlit.png, -colliders.png
    captures/<gate>/sheet.md
    review/<pass>.md
<game>/assets/levels/<level>/art/<piece>.glb
<game>/content/levels/<level>/<level>.gasset
<game>/content/levels/<level>/pieces/<piece>.gasset
<game>/content/levels/calibration.gasset
```

A source at `assets/<path>/<name>.glb` imports to `content/<path>/<name>/`.
Commit only the captures of a passed gate; the rest stay in the scratch
directory. Captures, concept images and the Meshy GLBs go through Git LFS:
before the first commit, add these lines to the game's `.gitattributes`:

```
design/**/captures/**/*.png filter=lfs diff=lfs merge=lfs -text
design/**/concepts/*.png filter=lfs diff=lfs merge=lfs -text
design/art-direction/**/*.png filter=lfs diff=lfs merge=lfs -text
assets/**/*.glb filter=lfs diff=lfs merge=lfs -text
```

## Stage 1: paper

1. **Brief.** Fill [brief-template.md](brief-template.md) into `brief.md`. Take
   the metrics from the game's character as the game spawns it, not from
   memory. Ask the owner for anything the template needs and the request does
   not say; what is still unanswered goes under the brief's Open questions
   with the assumption you took, and the owner answers it at the gate. A space
   with no function is not in the brief, and neither is a piece with no
   reason.
2. **Art direction.** If the game has no `design/art-direction.md`, write
   `design/art-direction-options.md`: three directions that differ in kind,
   not in degree. Each has a name, a paragraph, and three or four concept
   images made with Meshy's text to image, saved under
   `design/art-direction/options/<direction>/`. Use the same subjects for all
   three so they compare: a building from outside, a room from inside, one
   prop, and if a fourth, a wall surface close up. Take the subjects from this
   level, but choose ones the game's other levels would share. Stop for the
   owner's pick, then fill
   [art-direction-template.md](art-direction-template.md) from it, and reread
   the brief's Mood and Lighting plan against its Light rules.
3. **Layout graph**, in the brief's Layout graph section. Every space is a
   node; a corridor is a space. Every connection is an edge: a door, an
   opening, a stair, a ramp or a path. Check it against the brief: each space
   reachable, each edge with a reason.
4. **Plan.** `layout.svg`, to scale: one SVG unit per metre, SVG x is world X
   and SVG y is world Z, the origin at the world's, so north (-Z) is up and
   east (+X) is right. Edges of structure sit on a 0.5 m grid and edges of
   pieces on a 0.25 m grid; heights need not. Label every level's height as
   `y 4`. The plan shows:
   - structure, with wall thickness, and ground and roofs by outline;
   - every piece, numbered, with a key;
   - the spawn point and the route;
   - landmarks and sight lines, drawn beside the route where they share its
     line;
   - the sun's direction and every light's source;
   - the zones where scatter will go.
5. **Shots.** `shots.toml`: four to six vantage points. A shot's height is the
   ground's height there plus the eye height.

   ```toml
   [[shot]]
   name = "approach"
   position = [0.0, 1.65, 14.0]
   look_at = [0.0, 3.0, 0.0]
   shows = "the door as the focal point, framed by the two trees"
   main = true
   ```

   Exactly one shot has `main = true`: the one that best shows what the level
   is for. The others leave `main` out. For each shot, check on the plan that
   nothing tall stands between the camera and what `shows` names, and that
   nothing casts the sun's shadow over what `shows` calls lit. Use the same
   words for a thing in `shows`, the brief and the plan.
6. **Review** (see [Review](#review)), the rubric's Paper row. There are no
   pictures yet: give the reviewer the brief, the plan and the shots.

**Gate 1.** Stop. The owner reads the brief, the art direction and the plan,
and answers the brief's open questions.

## Stage 2: lit greybox

1. Create the level scene with `create_asset` (kind `Scene`, folder
   `content/levels/<level>`), open it, and add five groups with
   `create_entity`: `Structure`, `Pieces`, `Zones`, `Lights`, `Gameplay`.
2. **Structure**, under `Structure`, with `place_shape` from the plan's
   coordinates. Walls, floors and ground are boxes and planes; stairs are
   ramps. Any other slope is a ramp too: a sloping path, a bank, each side of
   a pitched roof. A hill is terraces of boxes joined by ramps, unless the
   brief lists a ground mesh. What the character cannot reach, such as a
   roof, takes `collider: false`. `position` is the bottom centre. A ramp's
   `position` is the centre of its footprint at the height of its low end,
   and it climbs toward -Z before the `yaw`. A shape is never the `parent` of
   another entity.
3. **Pieces.** For each distinct piece, `create_asset` a scene in
   `content/levels/<level>/pieces`, open it, and `place_shape` one box of the
   piece's size at the origin. Save. In the level, `place_asset` it under
   `Pieces` wherever it appears, with `placements` for many. A light's source,
   a lamp or a window, is a piece. Trim pieces, the brief's Trim table, wait
   for the trim pass: the structure stands for them until then.
4. **Zones**, under `Zones`: boxes with `collider: false` where the plan
   marks scatter.
5. **Gameplay**: the game's spawn point, and a camera with `MainCamera`.
6. **Check the plan.** `plan_view`, `viewport_shading` unlit, `screenshot`.
   Compare with `layout.svg`. `measure` anything in doubt.
7. **Light**, from the brief's lighting plan. Follow [Light](#light).
8. **Collision.** Follow [collision.md](collision.md).
9. **Walk.** `save` first. `play`, then `send_input` along the route, then
   `stop`. Write `walk.md`: the time of each leg, anywhere the character
   sticks, each space reached, each sight line held or not. If `play` does
   not answer, the game does not start, or `stop` does not bring the scene
   back (#1209), say exactly that in `walk.md` and leave the walk to the
   owner at the gate. Never write a walk you did not make.
10. **Capture** every shot (see [Captures](#captures)) and write `sheet.md`.
11. **Review** (see [Review](#review)), against the rubric's program,
    composition, lighting, scale and collision sections.

**Gate 2.** Stop. The owner plays the greybox and reads the sheet. After this
gate a change to the level's layout is a return to this stage. The one
exception is a piece's box fitted to its model, which stays in place and is
recorded for the next gate.

## Stage 3: one finished corner

1. Write `assets.md` from the boxes, measured with `measure`: one row per
   piece.

   | Piece | Role | Box (m) | Uses | Concept | Meshy task | Triangles | Attempts | Status |
   |---|---|---|---|---|---|---|---|---|

   Roles are trim, hero, prop and scatter. Trim is the brief's Trim table:
   the modules that cover the structure's faces. Status is grey, placed or
   blocked.
2. Take the main shot to final quality: the trim, hero and props it shows.
   Each asset follows [asset-generation.md](asset-generation.md).
3. Capture the main shot. Review against the whole rubric.

**Gate 3.** Stop. The owner judges the style under the real light.

## Stage 4: passes

Each pass covers the whole level and ends in captures of every shot and a
review. The reviewer compares each with the greybox captures: silhouettes and
the pattern of dark and bright hold.

1. Structure materials. Skipped until issue #897: the structure stays grey.
2. Trim: every piece of the brief's Trim table, over every face a shot sees.
   Follow [asset-generation.md](asset-generation.md), and its Trim section
   for placing. Retune exposure and light intensity once after this pass,
   and not again.
3. Heroes, at each shot's focal point.
4. Props.
5. Scatter, into the zones with `place_asset` and `drop`; then delete the
   zone boxes.

**Gate 4.** Stop. The owner reads the final `sheet.md`: every shot, greybox
beside final, the reviewer's last report and every piece still `blocked`.

## Light

- The sun is an entity under `Lights` with a directional `Light` and `Sun`.
  Its rotation is the time of day.
- The `MainCamera` carries `Sky` (its `sun` names the sun's entity),
  `CameraEnvironment` for fog and ambient, `Exposure` or `AutoExposure`,
  `Bloom` and `ScreenSpaceAmbientOcclusion`, and may carry `Tonemapping` and
  `Msaa`. The viewport mirrors all of these. It leaves out `DepthOfField` on
  purpose, which shows only in Play, so do not rely on it for a capture.
- Every other light sits beside its source's piece and is named for it. A
  light with no visible source is removed or given one.
- The key comes from one direction, the brief's.
- Keep surfaces inside the art direction's albedo range, so the one retune
  stays small.

## Captures

Mechanical, so every pass is seen from the same places. Capture every shot
again after any change to the scene or a piece, not only the shot that
changed: a move in one room shows in another's picture. Make the folder
first; `screenshot` does not create it. With the scene open, not playing, and
`status` saying `busy: no`, for each shot in `shots.toml`:

1. `set_camera` with the shot's `position` and `look_at`, and `fovy` from the
   brief.
2. `screenshot` the viewport with `max_edge` 1600 and an absolute `path`,
   since a relative one is read from the editor's working directory, three
   times:

| Picture | Before it | Read for |
|---|---|---|
| `<shot>-lit.png` | nothing | Composition, lighting, scale |
| `<shot>-unlit.png` | `viewport_shading` with `unlit: true` | Palette |
| `<shot>-colliders.png` | `gizmos` with `kind: "Box collider"`, `always: true`, and the same for any other collider shape the level uses | Collision |

A shading or gizmo change draws a frame later: call `set_camera` again
between it and the `screenshot`, or the picture shows the frame before. The
`Collider` kind draws nothing in a scene being edited. The unlit picture is
base colour after exposure and tonemapping, about 1.5 times brighter at the
default exposure, so it shows the palette but does not measure albedo; see
[asset-generation.md](asset-generation.md) for that.

Put shading and gizmos back after each. `sheet.md` is a Markdown table, one
row per shot, the greybox picture beside the current pass.

## Review

Run `level-reviewer` as a subagent. Give it the paths of the brief, the art
direction, `layout.svg`, `shots.toml`, `walk.md`, `assets.md`, the pictures of
this pass and the greybox pictures, and the sections of
[rubric.md](rubric.md) that apply. Do not give it your notes or your reasons.

It answers `PASS` or `CHANGES`. Answer every item of `CHANGES`, capture again,
and ask again. After three rounds on one pass, stop and give the owner the
open items with both positions. Save each report as `review/<pass>.md`.

## Rules that are easy to break

- Nothing is built that the brief does not name.
- Meshy makes pieces, never walls, floors or ground. Trim pieces cover the
  walls, floors and ceilings; the boxes stay their collision.
- Every Meshy prompt opens with the art direction's prefix, verbatim.
- An asset is never stretched. One that fills under 85% of its box on any
  axis is regenerated, or its box is fitted to it in place, recorded for the
  owner.
- Three attempts per asset, then it is `blocked` and the session goes on.
- `MeshCollider` only on what the brief lists.
- The level scene is not edited during the art passes, except to dress zones.
- You do not grade your own captures. The reviewer does.
