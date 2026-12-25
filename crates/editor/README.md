# Concerto editor

The engine-native editor uses the engine's ECS, renderer, assets, scene, and UI
crates. It opens project content, edits scenes through the inspector, and saves
them. It also imports source files into the open project; see Importing.

The editor is a library with no binary of its own. It is built once per game,
by the game's `editor/` crate, which links the game's library so that every
scene is edited with the game's own systems and components. A game without an
`editor/` crate has no editor. `cargo concerto editor <dir>` generates one.

```sh
cd ../tech-demo
cargo run -p tech-demo-editor -- --project <scratch copy of the tech demo>
```

Add `--decorated` to use the window manager's title bar.

A game's `editor/` crate starts the editor with
`concerto_editor::run(recipe, project_root)`. `recipe` is the game's
`fn(&mut App)`, which builds the `App` of each scene being edited. `project_root`
is the project the editor opens. The editor opens, in order, the directory
`--project <directory>` names on the command line, `project_root` if that
directory exists, and otherwise no project, leaving the person to open one; an
editor run on a machine other than the one that built it, where the built-in
path is missing, starts that way. `--decorated` and `--help`/`-h` work as
above, and a bad argument prints the usage and exits with status 2. `run` sets
up logging with `env_logger`, ignoring a logger that is already installed.

The build stamps the editor with the compile-time environment variable
`CONCERTO_EDITOR_VERSION`, which the release workflow sets to the game's and
the engine's short SHAs. `--version` prints it, the window title reads
`Concerto — <version>`, and the MCP `status` reply has a `build:` line with
it. Without the variable, `--version` and the `build:` line say `dev` and the
title is `Concerto`. Rustc records the variable, so cargo rebuilds an editor
built from an engine checkout when it changes.

### Extension crates

An editor crate extends the editor with a public `fn(&mut App)`, conventionally
`install`, which registers its asset editors and anything else it needs. A game
never depends on such a crate: it lists it under
`[package.metadata.concerto.editor]` in its `Cargo.toml`, and `cargo concerto
editor <dir> --update` regenerates `editor/` to call
`concerto_editor::run_with(recipe, project_root, plugins)`, as the project
tool's [README](../project/README.md#editor-plugins) describes. `run_with` is
`run` with `plugins` added to the editor's `App` in order, after `EditorPlugin`
and everything else the editor registers. Under `--mcp` they come after
`McpPlugin` and before the editor's own tools. `run` is `run_with` with an
empty list.

An extension brings its MCP tools with it: its plugin depends on
`concerto-mcp` and calls `add_tool` like the editor does, with no check for
`--mcp`.

```rust
pub fn install(app: &mut App) {
    app.add_tool::<GraphNodes, _>(
        McpTool::read_only("graph_nodes").needs(Needs::Project),
        graph_nodes,
    );
}
```

`add_tool` does nothing in an `App` without `McpPlugin`, so the tool and its
system exist only when the editor serves an agent. `describe_need` still
panics without `McpPlugin`; it is the editor's to call. A tool's name is its
own: an extension tool named as an editor tool, or as another extension's, is
refused when the `App` is built under `--mcp`, with the panic
``MCP tool `<name>` is added twice``, so the editor never starts with it.

To make the editor import another kind of file, `install` calls
`app.register_importer::<MyImporter>()`
(`concerto_editor::import::ImporterAppExt`), and **Import…** and
`import_source` take it like the engine's own; [Writing a new
importer](../../docs/asset-importing.md#writing-a-new-importer) has the whole of
it.

`install` runs on the editor's `App`, and the scenes are edited and played in
`App`s of their own, built from the game's recipe and the scene tools. To add
to those, an extension calls
`app.add_scene_tools_plugin(plugin)` (`concerto_editor::scene::SceneToolsAppExt`)
with a `fn(&mut App)`. Every edit and play `App` opened afterwards runs each
such plugin, in the order they were added, after the scene tools, so it can
call `register_component_gizmo`. A preview does not run them. It panics in an
`App` without `ScenePlugin`, which `EditorPlugin` registers.

A game draws a component of its own the same way. The game crate implements
`ComponentGizmo` against `concerto-debug-gizmos`, since it never depends on the
editor. A small crate of the game's, which may depend on the editor, registers
it:

```rust
use concerto_editor::{scene::SceneToolsAppExt, tools::component_gizmos::ComponentGizmosAppExt};

pub fn install(app: &mut App) {
    app.add_scene_tools_plugin(|app| {
        app.register_component_gizmo::<my_game::DoorGizmo>();
    });
}
```

The game lists that crate with a `path` under
`[package.metadata.concerto.editor]`, as the project tool's
[README](../project/README.md#editor-plugins) describes, so `editor --update`
keeps it; a plugin written into `editor/src/main.rs` by hand is lost on the
next update.

An extension crate's tests can use the `testing` feature, which exposes
`hosted::testing` and its `SceneFixture` and `forwarding`, the system that
re-writes a hosted event for a fixture's delivery, `inspector::value_systems`, the
systems that show a document's values and send their edits, and
`inspector::commit_number`, which queues a number as a float row's whole value;
take it as a dev-dependency:

```toml
[dev-dependencies]
concerto-editor = { workspace = true, features = ["testing"] }
```

## Agents (MCP)

`--mcp` runs the editor for an agent: the whole editor, panels included, with
no window, served over [MCP](https://modelcontextprotocol.io) on stdin and
stdout. Logs stay on stderr.

```sh
cd ../tech-demo
cargo run -p tech-demo-editor -- --mcp --project <scratch copy of the tech demo>
```

A game made with `cargo concerto` has a `.mcp.json` that registers its editor
as the `concerto` server, so a Claude Code session started in the game's
directory can start that editor; see the project tool's
[README](../project/README.md#editor). The engine's own `.mcp.json` names no
game: it runs the `editor/` crate of the game directory in `CONCERTO_GAME`,
which a session in this repository is started with, such as
`CONCERTO_GAME=../tech-demo claude`. A relative path is read from this
repository's root. Without the variable Claude Code cannot start the server.
Either entry opens the game's own project; an agent that will change anything
opens a scratch copy with `open_project` first, unless it is authoring a level
with the `level-authoring` skill, which works in the game's own project on a
branch. The entry runs `cargo run`, which compiles the editor before it starts
and can outlast an MCP client's connect timeout, so build it first with
`cargo build --manifest-path $CONCERTO_GAME/editor/Cargo.toml`.

The editor draws into a 1600×900 picture unless `--mcp-size <width>x<height>`
names another size. `--decorated` is ignored there, and `--mcp-size` without
`--mcp` is a bad argument. Without a GPU adapter it exits with status 1 and a
message naming lavapipe.

The tools below are the editor's. An extension crate adds its own with
`add_tool` from its plugin, as [Extension crates](#extension-crates) shows, and
they are listed and called like these.

Frames run on demand, only while a call needs one or the editor is busy: a
project or scene opening, the assets of the edited scene or the preview in
front still loading, a game starting or running, a paused game with steps
left to run, a save under way, a document
holding `BackgroundWork`, or text in the panels changed in the last frame and
may not be drawn yet. A timeline's
readout and the badges and subtitles of a graph canvas do not count, so a clip
or a graph that is playing does not keep the editor busy and advances only
while frames run. An idle editor runs none, so once
`status` reports `busy: no` the viewport shows the scene with everything it
loads and the panels show what they hold. The tools that look answer between frames, without running one; the
tools that act run in frames, one at a time, and a second one waits until the
first has answered.

When the client disconnects, the editor quits and discards unsaved edits,
answering its own unsaved-changes prompt with Discard. An agent that wants its
edits keeps them by saving first, with `save`.

### Tools

`status` reports the editor's build (`build: <version>`, or `build: dev`
for an editor built without `CONCERTO_EDITOR_VERSION`), the project and its
status line, the open documents, the
active one, the selection in the edited scene, the panels' sizes, the
viewport's size, whether the editor is busy, and under `values:` the names of
the front document's inspected values, or `none`. The `layout:` line reads
`left 260 · right 320 · bottom 220 · browser fill`: the size each panel shows,
in logical pixels, or `hidden` or `fill` for one the front tab collapses or
lets take the space that is left. The `viewport:` line is the picture's size
in physical pixels; under `--mcp` the scale is 1, so the two agree. `list_assets` lists the project's assets as
`address · kind · id` lines, filtered by `query`, `kind` and `folder`, 50 at a
time unless `limit` says otherwise, from `offset`; a longer list ends with the
call that shows the rest. A line marked `· placeable` is an asset
`place_asset` takes; the marks appear once a scene has opened, since the
placeable kinds are the recipe's. An import is folded as the Asset Browser
folds it: its scene's line ends `· import of <source> with <n> parts`, and the
parts are left out. A part is listed, its line ending `· part of <the scene's
address>`, when `kind` or `query` asks for it, `query` matching a part by its
own file name and kind alone, or when `parts_of` names the import's scene by
address or id, which lists that import's parts and nothing else. A part stored
inside the import's scene file shows `<file>#<name>` where a loose asset shows
its address, such as `content/props/crate/scene.gasset#mesh/0`; `open_asset`
and `place_asset` take that text as they take an address. The engine's
built-in meshes are in no file, so each is listed by its name where an address
would be, after the project's assets and marked `· built in`, as
`engine/cube · Mesh · <id> · built in`: when `kind` is `Mesh`, or when `query`
matches the name or the kind, and never under `folder` or `parts_of`. The id
is what a mesh field takes; no tool takes the name. `scene_tree` shows the edited scene, or while a game
plays its top-level entities as the hierarchy does, one `id name [components]`
line per entity, indented, from `root` if given, `depth` levels deep (3) and at
most `limit` entities (200); a cut subtree or a cut list ends with the call that
continues it. `find_entities` lists the entities whose name contains `name`,
ignoring case, and that carry `component`, by short name or full path, each with
its path of names from the top, 50 unless `limit` says otherwise. `inspect`
answers `entity` as JSON: its id, its name, and each component the inspector
lists, or only those `components` names by short name, ignoring case, or full
path. Each component has its short `name`, its full `type`, its `value`, and
its `paths`: every property path, dot-separated, with `adapter` saying whether
an inspector widget edits it. A path that names an enum or an `Option`, such
as `light_type` above `light_type.cone_angle`, has `"enum": true` and no
adapter, even where the inspector shows a variant picker for it, because
`set_property` writes it whole (below). A list has `adapter` false for the same
reason, and each element follows it, by index from 0: `values.2`, or for an
element with fields only those fields, `strides.0.length`. A component without
reflection data has `"value": null, "unavailable": true` and no paths. A list
longer than 16 elements shows its first 16 in `value` and ends with a
`"… N more, M in all"` string, so a cut list is not a value to write back.
`paths` shows the same 16 elements and then, among its entries, a
`"… N more of values, M in all"` string naming the list; a cut element is still
addressed by its index. Ids are scene entities written as
`42v3`. `screenshot` answers a PNG: with `target` `viewport`, the picture the
viewport draws, the edited scene or the game while it plays, followed by the
camera's pose while editing; with `editor`, the whole editor, panels included,
at its window size. A picture longer than `max_edge` pixels (1024) on either
side is scaled down to it, keeping its shape; a smaller one keeps its size.
With `path` the PNG is written to that file instead, a relative path from the
editor's working directory, and the answer is one line with no picture,
`wrote <path> · <width> × <height>`; a path whose folder does not exist, or
that cannot be written, answers `invalid_arguments` and writes nothing. It
is the last frame drawn: the viewport's picture changes only when the edit
`App` steps. `measure` answers the world-space bounds of `entity` and
everything under it, in metres, as
`size 4.00 × 3.00 × 0.30 m · centre [2.00, 1.50, 0.00] · bottom centre [2.00, 0.00, 0.00]`;
without `entity`, of everything under the scene's root, which leaves out the
editor's own grid, or while a game plays of every entity of the game. The bounds are the boxes of the meshes there, each under its entity's
transform, merged into one box on the world's axes, so a shape that is turned
measures larger than its own size: a ramp reads its run by its rise, not its
slab. An entity has its box only once its mesh has loaded and a frame has run.
While a mesh there has none, the answer is `busy`, not a size that leaves the
mesh out: it counts the meshes without a box, names the first one's entity by
id and name, and says to try again after a call that runs a frame. A
`MeshComponent` whose handle is not set, or names a mesh that is neither
loaded nor loading, as one that failed to load is, never gets a box, so it
answers `mesh_not_loaded` instead, naming the entity and saying to set the
handle or remove the component or the entity. With no mesh there at all it
answers `nothing_to_measure`. `scene_tree`, `find_entities`, `inspect` of an entity,
`measure` and `screenshot`'s viewport need an open scene. These seven look.

`open_project` opens `path` and answers once the catalogue is read; the
project's default or first scene then opens, as it does when the editor opens
a project.
`open_asset` opens `asset`, an address or an id from `list_assets`, in its
editor: it answers once the asset has loaded, and at once if it is already
shown. A scene that fails to load answers `open_failed`; another kind answers
once its editor calls `EditorDocument::finish_request`, or `open_failed` with the
document's status if the load failed. A kind with no editor answers
`open_failed`. `create_asset` creates an empty asset of `kind`, one of the kinds
the Asset Browser's New lists, ignoring case, named `name` in `folder`, or in
the content root without one, by triggering the `CreateAsset` signal that New's
name field triggers. It answers `Created <address> · <kind> · <id>. Open it
with open_asset.` and does not open the asset. A kind that cannot be created
answers `unknown_kind`, listing the ones that can; a name New would refuse, a
name taken in that folder, or a folder outside the content root answers
`create_failed` with the reason. It needs an open project. `import_source`
imports the file at `source` through the queue the Import… dialog fills: it
copies the source to `destination` in the project, or to `assets/<file name>`
without one, or leaves it where it is when it already lies inside the project,
and answers once that import has finished, with `Imported <destination>: N
assets, M sibling files.` and one `address · kind · id` line per asset written.
A path with no file answers `unknown_source`; a destination outside the
project, without a file name, with another extension than the source's, or a
source no importer handles answers `import_refused` with the dialog's reason,
and so does a destination whose sidecar `[settings]` do not parse, with the
parse error; an import that fails answers `import_failed` with the status line's reason.
`settings` and `asset_settings` change the importer's settings and the
settings of the asset an image makes, as objects of the fields to change, such
as `{"scale": 0.5}` for a BVH or `{"compression": "Bc7", "max_size": "S512"}`
for an image: enum values are variant names, and a field left out keeps the
value the project holds, the sidecar's for `settings` and the texture's for
`asset_settings`. Given `settings` are written whole to the sidecar's
`[settings]`; left out, the sidecar is not touched. Fields the dialog does not
show, such as clip events, are kept and cannot be given. An unknown field, a
bad value, or `asset_settings` for a source whose importer has none answers
`invalid_arguments`, naming the field and showing the current values. A value
the import itself refuses, such as a BVH `scale` of 0 or `Bc5` on a colour
texture, answers `import_failed` with the reason. The answer ends with the
settings the import used, as TOML: a `[settings]` table and, for an image, an
`[asset_settings]` table.
Each queued import ends with an `ImportFinished` event carrying the settings it
used, which is what the tool
waits for. It needs an open project. `close_document`
closes the document `status` lists as
`document`. When one of these three would raise the unsaved-changes prompt,
the call cancels the prompt and answers `unsaved_changes`, naming the
documents, once the prompt has closed, unless it says `unsaved`: `"discard"`
drops those changes and `"save"` saves them first, and the call carries on as
if nothing had been unsaved. A save that fails answers `save_failed` with the
editor's message, and the documents keep their changes. A call that would lose
nothing ignores `unsaved`.
`select` selects `entity`, or clears the selection without one. `frame` selects
`entity` and frames it, or frames the whole scene without one: everything under
the scene root while editing, and every top-level entity while a game plays,
never the editor's grid, camera or gizmos. `set_camera`
places the camera at `position`, `[x, y, z]`, facing the point `look_at`, or
turned by `yaw` and `pitch` given together: radians, where yaw 0 faces -Z and a
positive yaw turns left, and pitch is up from level, kept within ±1.55. `fovy`
sets the lens, the vertical field of view in radians, from 0.01 to 3; without
it the lens stays as it is, and `frame` puts the default, 0.785, back. Giving
both forms, neither, a `look_at` at the position, a `fovy` outside its range, or a number that is not
finite in an `f32` (beyond about ±3.4e38) answers `invalid_arguments`.
`plan_view` puts the camera above `entity` and everything under it, or above
everything under the scene's root without one, so the viewport reads as a
plan: looking down with yaw 0 at the pitch limit, 1.2° off vertical, through a
10° lens (0.175), from the distance at which what it measures fills the
picture less a 10% margin, with the camera's far plane raised to reach it, as
`frame` raises it. It measures as `measure` does, and answers `busy`,
`mesh_not_loaded` or `nothing_to_measure` as `measure` does, leaving the
camera where it was. Its answer is the pose and, on a second line,
`1 px = 0.0340 m · up is -Z · right is +X`: what one pixel covers in the
viewport's picture at full size, the size on `status`'s `viewport:` line, at
the height of the middle of what was measured, to three significant figures
and at least three decimals. The lens is long, not
parallel, so what is nearer the camera draws a little larger, and a
`screenshot` scaled down by `max_edge` scales the pixel with it. `frame` puts
the default lens back. `frame`, `set_camera` and `plan_view` answer the camera's pose, its
position, yaw, pitch, lens and the direction it looks along, once the edit `App` has
stepped and the camera shows it; the edit `App` steps only while the viewport
shows the scene. While a game plays all three answer `refused`, since the game has
no editor camera. All four need an open scene.

`gizmos` lists the component gizmo kinds of the edited scene's `App`, or of the
game while it plays, one `Bounds · selected` or `Navmesh · always` line per
kind: drawn for the selection and its descendants, or for every entity. With
`kind`, ignoring case, and `always` it sets that kind for every edit and play
`App`, as the viewport's Gizmos menu does, and answers the list as it reads
with the change. A kind the scene does not have answers `unknown_gizmo`, listing
the kinds it has, and `kind` without `always`, or `always` without `kind`,
answers `invalid_arguments`. It needs an open scene.

`viewport_shading` answers whether the viewport draws scenes lit or unlit, as
`The viewport draws scenes lit.`; with `unlit` it sets that first, for every
scene edited this session, as the viewport's Lit/Unlit button does. Unlit draws
by base colour and emission alone, without lights, shadows, ambient light or
fog. A playing game is drawn lit. It needs an open scene.

`set_panel_size` sets the size of `panel`, one of `left`, `right`, `bottom`
and `browser`, to `size` logical pixels: a width, or for `bottom` the strip's
height. It triggers `ResizePanel`, the signal a splitter's drag triggers, and
answers `status`'s `layout:` and `viewport:` lines once the panels are laid
out and the viewport has its new size, or the `layout:` line alone on a tab
that shows no viewport. A size outside what the window allows is clamped, and
the answer shows the size that was set. A panel that is `hidden` or `fill` on
the front tab answers `refused`, naming the kind of tab that sizes it.

The edit tools change the edited scene, or the running game while it plays, by
triggering the signal the panels trigger, and answer once the edit `App`
reports the outcome; an edit the tools refuse answers `refused` with their
status text, the same text the scene's status line shows. `create_entity` adds
an entity named Entity as the last child of `parent`, or of the scene's top
level without one, and answers `Created <id> Entity in <parent>.`.
`place_asset` adds an entity that uses `asset`, an address or an id from
`list_assets`, named as the Asset Browser shows the asset, its file's name or
for an import's scene the source's, as a child of `parent` or of the
scene root, at `position`, `[x, y, z]` in world space, or at the parent's
origin without one, and selects it. `yaw` turns it about world up in radians,
as `set_camera` reads it, and `scale` is one positive number for every axis.
`position`, `yaw` and `scale` are in world space when given: under a parent
that is turned or scaled the entity's `Transform` is what shows it so. An
omitted `yaw` leaves the entity turned as its parent is, and an omitted
`scale` leaves it sized as its parent is, each whatever the other says; under
the scene root that is unturned and at the asset's own size. It answers
`placed <name> as entity <id>`
once the asset has loaded and the entity exists. `placements` places several
entities of the asset in one call: a list of 1 to 256 entries
`{position, yaw, scale}`, where `position` is required and the other two are
as above. It takes the place of `position`, `yaw` and `scale`, while `parent`
applies to every entry. The call answers once every entry has ended, one line
each in the order given, `placed <name> as entity <id>` or
`refused: <reason>`; a refused entry does not stop the others, and the last
entity placed is the one selected. `drop: true` rests the asset's lowest
point on the first mesh of the scene straight below `position`: the cast is
against the render meshes, so the surface needs no collider, and it starts at
`position`, which is given above the surface. The entity keeps its `x` and
`z`, its turn and its scale. With `placements` it applies to every entry, and
the cast ignores every entity of the call, so no entry lands on another.
`fit_to` names an entity to fit the asset into, a greybox box for one. The
asset and the entity are measured along the entity's own axes, so an entity
that is turned or pitched is as roomy as the same one unturned. The asset
takes the entity's rotation and the largest scale, the same on every axis, at
which its bounds stay inside the entity's, and its bottom centre is put on
the entity's; the entity is not changed, and what the call places under it is
not measured with it. The answer adds a line,
`fit scale 0.84 · fills 100% × 87% × 96% of 0.50 × 3.00 × 0.50 m`: the scale
in world space, how much of the entity's size the asset fills on each of its
axes, and that size. A call with `drop` or `fit_to` answers later than one
without: once the asset's link has spawned, links inside it included, and
every mesh under it has its bounds. An asset with no mesh, a link that is
refused, a drop with nothing below, and an entity to fit into that has no
mesh or no size on an axis the asset has one on answer `refused`, and the
entity the call made is removed. An entity still waiting for a link to spawn
or for a mesh's bounds 20 seconds after it was made, which is what a mesh
that is not set or failed to load looks like, is given up the same way by the
edit `App`: it is removed, and the call answers `refused` with what it waited
for, the link or the mesh and the node that holds it, by name, or by id and
name when it is part of the entity to fit into. Until then it holds back the
other entities waiting to be dropped or fitted, and no longer: a later call
is not refused for it. The edit `App` gives up whether or not the call is
still waiting, so a cancelled call leaves no entity either. A call answers
`timeout` after 30 seconds only when its asset is still loading, which is
placed if the load ends later, or when its scene is not the one the viewport
shows, where the edit `App` does not step and the placement ends once it
steps again. An address that names nothing
answers `unknown_asset`; an id the project does not have, a kind that cannot
be placed, which names the kinds that can, a load that fails, a game that
is playing, and a scene that is the open one or links it, directly or through
its links' scenes, which answers `a scene cannot link itself`, answer `refused`.
`placements` together with `position`, `yaw` or `scale`, and `fit_to`
together with `position`, `yaw`, `scale`, `drop` or `placements`, each of
which names the pair, `drop` with neither a `position` nor `placements`,
a list that is empty or longer than 256, a `scale` that is not a positive
number and a `yaw` or a `position` that is not finite answer
`invalid_arguments`, and nothing is placed
(see [Placing assets](#placing-assets)).
`place_shape` adds a greybox shape, a built-in mesh sized by its transform:
`shape` is `box`, `plane`, `ramp` or `cylinder`, `size` is `[x, y, z]` in
metres, and `position` is the bottom centre of the shape in world space. A
`box` reads `size` as width, height, depth. A `plane` reads width and depth
and ignores `y`: it is a floor 0.1 m thick whose top is at `position`. A
`ramp` reads width, rise, run: a slab 0.1 m thick, as long as the slope, whose
top climbs from `position`'s height by the rise over the run, toward -Z before
the yaw. A `cylinder` reads diameter, height, diameter. `yaw` turns the shape
about world up in radians, as `set_camera` reads it, `name` names the entity
in place of `Box`, `Plane`, `Ramp` or `Cylinder`, `parent` is a group to put it
under in place of the scene root, and `collider: false` leaves the collider
out. It selects the entity and answers
`placed Box as entity 42v3 · 4 × 3 × 0.3 m · BoxCollider`: the name, the id,
the size the shape takes and the collider it got. That is `· no collider` when
the call asked for none, and `· no collider: the scene's App has not
registered BoxCollider` when the recipe has no physics, in which case the shape
is placed without one. A `size` whose components are not all positive, the
`y` of a plane aside, and a cylinder whose `x` and `z` differ answer
`invalid_arguments`; a game that is playing, and a recipe without
`ShapesPlugin`, answer `refused` (see [Shapes](#shapes)).
A scene's links show in `scene_tree` collapsed, as `id name [link → <scene address>] (1 change)` or `(<n> changes)`,
followed by ` — waiting` while its scene loads or ` — refused: <reason>` when
it was refused, and
the nodes a link spawned show, once its row is the `root` or while a game plays,
as `id name [components] (linked)`, and are addressed by that id like any
other entity. A link stores its changes by node id, not by name, so a change
names its node by the scene's name for it in `inspect`, or by the node's id
when the scene no longer has that node. Those nodes are read-only: `set_property` on a
component the scene gave them, `rename_entity` and `duplicate_entity` answer
`refused` and name the scene to edit. The other edits are allowed and recorded
as a change on the outermost link of the open scene: `add_component` and then
`set_property` on the added component, `remove_component`, recorded as a
removal or, for a component the link added, by dropping that addition, a
`delete_entity` of a linked node, and `create_entity` or `place_asset` under
one, whose entity keeps its place there through `LinkParent`. `inspect` of a
link answers its `state`, `spawned`, `waiting` or `refused: <reason>`, and
lists its changes, each with whether it applied, or `not applied: link
<state>` while the link is not spawned. `remove_link_change` removes the change
at `index` of the link `entity`, which spawns the link again; a link inside
another link is read-only like its nodes, so it answers `refused`.
`show_linked_nodes` takes a link as `entity` and `shown`, and sends the signal the
hierarchy's **Show linked nodes** item sends: it answers `Showing the nodes of <id> <name>.`
or `Hiding …`, refuses an `entity` that is no link with `not_a_link`, and, when a link
holds an entity of your own under one of its nodes, answers that it stays open.
The switch changes the hierarchy panel only; `scene_tree` is as before. While a game plays every link lists its nodes, so the tool is refused and `inspect` answers `shown`.
`inspect` of a link also answers `nodes`, `shown` or `hidden`.
A save or an import that rewrites a scene's file reloads it in every open edit,
parked and preview `App`, so its links spawn again; a playing game is never
reloaded.
`delete_entity` deletes `entity` and its descendants and answers what is
selected afterwards. `duplicate_entity` copies `entity` beside it and answers
the copy's id. `rename_entity` renames `entity` to `name`, trimmed; an empty
name is refused. `add_component` adds `component` at its default value and
answers it in `inspect`'s form; `remove_component` removes it. A component is
named by its short name, ignoring case, or by its full path when the short name
is ambiguous; `add_component` looks among the components registered in the
scene's `App`, the others among those the entity carries. `inspect` of an entity
leaves out internal components unless `components` names them, and lists their
names under `"internal"`. `set_property` writes
`value`, JSON in `inspect`'s form, into the property at `path`, one of the
paths `inspect` lists for `component`, and answers the component in `inspect`'s
form. A struct value may leave fields out to keep them. Where `inspect` says an
adapter edits the path, the value goes through the adapter's
`PropertyEditor::edit_to` and `apply`, as an edit in the inspector does, so the
adapter's validation holds: a value it refuses answers `refused` and leaves the
component as it was. A path with no adapter is written from the JSON directly.
On either route a value that does not decode to the property's type answers
`invalid_value` and leaves the component as it was, an entity reference is a
live id such as `42v3`, and an asset handle is an asset id that loads through
the edit `App`'s `AssetServer`, as a spawned scene's handles do. A handle field
is edited by the asset picker, so an id that is neither one of the project's
assets of the field's kind nor a built-in mesh's, on a mesh field, answers
`refused`. A `SceneEntityRef` field is edited by the
entity picker, which refuses a node index other than the unset value; one inside
an `Option` or a list is written whole with the rest of it, unchecked (#377).
A path `inspect` marks `enum` takes the whole enum, its variant's name for a
variant without fields (`"Point"`) or an object with the variant's name as its
one key (`{"Spot": {"cone_angle": 40}}`), so it can switch variants; a field
left out of the new variant takes its default, and an unknown variant answers
`invalid_value`, naming the variants. A path that names a struct above a property is
not one `set_property` takes, so an adapter's validation holds for the fields
it edits, and that includes a list element with fields.
A list's own path takes the whole array, and an element's path takes that
element. Under a list, a property whose type has no JSON form and no registered
`Default` answers `not_editable`, naming the type; a nested list and an `Option`
are such types, and their own elements and fields can still be written.
`list_push` appends a default element to the list at `path`, and `list_remove`
removes the element at `index`, as the inspector's add and remove buttons do.
Each answers the list's new length: `Added an element to Samples.values; its
length is 4.` A path that is not a list, or a `Vec` with an editor registered
for its exact type, answers `not_a_list`, and an index past the end answers
`index_out_of_range`, naming the length.
A component that `inspect` lists as one value, a marker or an opaque type, has
the path `""`. The scene root is the editor's wrapper and none of these change
it. All nine need an open scene, unless a call names a `target`.

`inspect`, `set_property`, `list_push` and `list_remove` also reach a document's
values, the ones its asset editor publishes through `InspectedValues` (see
[Document values](#document-values)). `target` names a value of the front
document, one of the names `status` lists under `values:`, and takes the place
of `entity` and `component`, or for `inspect` of `entity` and `components`. A
name matches exactly, unlike a component's. These calls need no open scene and
answer straight away, with no scene as the edit target. `target` with any of
those arguments, neither `target` nor `entity`, and `entity` without a
`component` the tool requires each answer `invalid_arguments`, a name the front
document does not have answers `unknown_target`, listing the names it has, and a
name two of its values share answers `ambiguous_target`.

`inspect` with `target` answers in a component's form with no entity: `name`,
`type`, `value` and `paths`. A value that is gone, such as one its document has
not loaded, answers `{name, value: null, unavailable: true}`. This is the one
read that uses commands, because its answer needs the whole world and a
read-only tool's system must only read: its system is added with `add_system`
to `McpServe` and `McpRead`, after `receive_read_only_calls`, not with
`add_tool`.
`set_property` takes a value as it takes a component: a path with an adapter
goes through it, any other path is written from the JSON, and the answer is
`inspect`'s form. A JSON write refuses a value whose root type is not registered
in the registry its target names. `list_push` and `list_remove` answer the new
length. An edit reports `Hosted<PropertyCommitted>`, as one from the inspector
does, and what it means to the document is up to its asset editor.

The graph tools come with
[`concerto-animation-editor`](../animation-editor/README.md#the-graph-tab) and
act on what the front animation graph tab has in view, a pose graph or a state
machine; on any other tab each answers `refused`, saying to open a graph. A
node is named by the id `graph_inspect` shows, a link by the node it makes an
input, a state by its name, and a transition by `from`, `to` and its `index`
among those between that pair, 0 without one. `graph_inspect` reads what is in
view: the breadcrumb, then for a pose graph one line per node,
`id · type · parent#slot · subtitle`, with `result` or `loose` in place of
`parent#slot` for the result node and for a node that is nobody's input, and
for a state machine one line per state, `name · initial · graph address`, then
one per transition, `from → to #index · trigger · blend`; when the graph names
parameters, a `parameters:` line follows and one line per parameter,
`name · type · value`, and once the preview has reported what it plays, a
`live:` line and under it the weight of each playing node, the time of a clip
node, and the current state and transition of a state machine. `graph_add_node` adds
a node of `type`, a short name such as `LayerNode` or a full path, as an input
of `parent` at `slot`, or loose without a parent, and answers its id.
`graph_add_state` adds a state `name` to the state machine in view, playing
`graph`, an existing graph by address or id, or without one a new graph asset
of that name created beside the graph that holds the machine. `graph_connect`
makes `child` an input of `parent`, at `slot` or at its first empty slot,
replacing what a taken named slot holds; in a state machine it takes `from` and
`to`, which may be equal, and adds an `Instant` transition with no blend time.
`graph_remove` removes `node`, leaving its inputs loose, or `link`, or `state`
with its transitions, or a transition. `graph_select` selects `node`, `state`
or a transition, which becomes the front document's value `Node`, `State` or
`Transition` for `inspect`, `set_property`, `list_push` and `list_remove`.
`graph_open` drills into `node`, a state machine into its states and a node
that plays a graph into that graph, or into the graph of `state`, and
`graph_up` goes back up one level; both answer `Showing <breadcrumb>.`.
`graph_set_param` sets the parameter `name` on the preview's players to
`value`, JSON of the parameter's type, runs frames until the preview next
reports what it plays, and answers `Set moving to true.` with that `live:`
block under it; while the preview is paused, or no player plays the graph, it
answers at once and says so. A
name the graph does not read answers `refused` listing the parameters with
their types, and a name the graph reads as several types needs `type`. The
tab's preview is the value `Preview`, whose `scene`, `skeleton`, `playing`,
`speed` and `from`, the node to preview from, `set_property` writes, and its
parameters are the value `Parameters`, one field per parameter; neither is
saved. `send_animation_message` sends a typed message, `type` and `value`, to
the character `entity` of the playing game, or without it to the characters the
preview plays, and answers with the states the graphs are in; a type that is
not a registered animation message is refused with the registered ones. Sent
to a character of a paused game, it answers at once that the message is sent
and that the graph has not run it yet, without states. An
edit the tab refuses, such as a connection that would close a cycle or opening
a node whose graph is not set, answers `refused` with the reason and what to
do.

`save` writes `document`, or the active document without one, to its file as
Ctrl+S does, and answers `Saved <address>.` once it is written, naming every
file the save wrote, `Saved <address>, <address>.`, when a tab such as an
animation graph's writes several. A document with
no unsaved changes answers `Nothing to save in document <id> <address>.`, which
is not an error. A save that fails answers `save_failed` with the editor's
message, as does a save while the game plays (`Stop to save`), and a scene still
loading answers `busy`. An import's scene is read-only: `save` on it answers
`save_failed` with `This scene belongs to <source> and is read-only. To build
on it, place it in a scene of your own.`, and so does a save asked for by
`unsaved: "save"`. `create_asset` makes that scene and `place_asset` puts the
import's scene in it. `play` starts the active scene's game in the viewport,
as the play button does, and answers once the game has built, plays, has
spawned every scene it loaded, and has no asset loads in flight: `Playing
<address> in document <id>; it loaded in <seconds> s.` The time runs from
`PlayStarted`, which comes after the play `App` has warmed up hidden, so it
covers only what the game still loads once it is shown. Like the play button it first saves the scene's unsaved changes,
and the answer then says so. If the game is still loading when the call's 30
second wait runs out, `play` answers anyway, not as an error, saying `it is
still loading`; `scene_tree` and `screenshot` then show the game as it arrives.
A game that has not started by then answers `timeout`. A game that does not
start, a save before it that fails, or a `play` while the game is on answers
`play_failed` with the editor's message. `stop` stops the game, starting or
playing, and answers once the edited scene is back as it was before play;
edits made to the running game are gone. `save` and `play` need an open scene,
and `stop` a game starting or playing.

`play` with `paused: true` pauses the game at the moment it would answer, once
it has loaded, and its answer ends `… and is paused. Call step to advance it.`
Until then the game runs on the wall clock, because it loads by running. When
the 30 second wait runs out with the game still loading, it is not paused and
the answer says to call `pause` once `status` reports `busy: no`. `pause`
pauses the playing game and `resume` lets it run again; both answer at once,
and say so when there was nothing to do. `step` advances the game by `steps`
frames of one fixed step each, 1 without it and at most 1000, pausing it first
if it runs, and answers once the last frame is drawn: `Advanced 3 steps, 0.099
s of game time at time scale 1; the game is paused.` A `steps` of 0 or above
1000 answers `invalid_arguments`. `step` answers `refused` when the viewport
does not show the game, since only the game it shows is advanced. When the
pause ends during the call, because the game is stopped, resumed or closes
itself, it answers how many of the steps ran; so it does when no step has run
for 30 seconds. All three need a game playing, and answer `refused` while it
is still starting. [Pausing and stepping](#pausing-and-stepping) says what a
paused game does. `status` shows a paused game's document as `· playing ·
paused`, followed by `· loads wait for step` while the game has asset loads in
flight, which finish only when it is stepped; a paused game with no steps left
does not make the editor busy.

`send_input` sends `events` to the game playing in the viewport as the editor
window passes on a person's input, one window event per frame in order, and
answers once the game has had the last: `Sent <n> window events to the game in
document <id>.`, naming the keys still held in the game and those held in the
editor, which a later call should release, then the pads connected, those
`send_input` connected marked `from send_input`, and the pad buttons held. An
event is
`{ "key", "pressed", "text"? }`, a key named as the window crate's `KeyCode`
names it (`KeyW`, `Space`, `ArrowUp`, `ShiftLeft`, `F1`; the logo keys, Super
or Windows or Command, are `MetaLeft` and `MetaRight`), ignoring case, with the
text a press types; `{ "button", "pressed", "at"? }`, one of `left`,
`right`, `middle`, `back` and `forward`, moving the pointer to `at` first;
`{ "move": [x, y] }`, which moves the pointer there and, as a mouse does, adds
the mouse motion that takes it there, a second window event; or
`{ "wheel": [x, y] }`, in lines; or a gamepad event: `{ "pad": 0, "connect":
true, "name"? }` plugs pad 0 in, named `Pad 0` when `name` is left out, and
`"connect": false` unplugs it; `{ "pad": 0, "button": "south", "value": 1.0 }`
sets a button, 0 up to 1 fully down, the triggers in between; and
`{ "pad": 0, "axis": "left_stick_x", "value": 0.5 }` sets a stick axis, -1 to 1
with Y up. Buttons and axes are named in snake case, ignoring case: `south`,
`east`, `north`, `west`, `left_bumper`, `right_bumper`, `left_trigger`,
`right_trigger`, `select`, `start`, `mode`, `left_thumb`, `right_thumb`,
`d_pad_up`, `d_pad_down`, `d_pad_left`, `d_pad_right`, and `left_stick_x`,
`left_stick_y`, `right_stick_x`, `right_stick_y`. A pad's buttons and axes need
it connected first, by `send_input` or as a real gamepad; the editor's window
sees the pads `send_input` connects as it sees real ones, and they stay
connected, across calls, until a later call unplugs them. Points are pixels
of the viewport's picture from its top-left corner at its full size, the
`viewport` size `status` reports; on a screenshot scaled down by `max_edge`, multiply a point by the
full size over the PNG's size. These answer `invalid_arguments` and send
nothing: a point off the picture; a key name `KeyCode` lacks, or an unknown pad
button or axis, with close names; a button, axis or `"connect": false` for a
pad not connected, saying to send `{ "pad": n, "connect": true }` first;
`"connect": false` for a real gamepad, which is unplugged by hand; `"connect": true` for a
number a real gamepad has, listing the numbers in use, so pick another (a pad
`send_input` already connected is left as it is); and a pad event with none, or
more than one, of `connect`, `button` and `axis`, or a button or axis without
`value`, showing the three shapes. The events then take the path real input
takes: Ctrl+P stops the game, and Shift+F1 or a press off the viewport's picture gives input to the
editor. A key left pressed stays held in the game, across calls, until a later
call releases it. `send_input` needs a game playing. Sent to a paused game,
the events wait for the next step and all arrive in that one frame, and the
answer says so: send a press and its release in separate calls with a `step`
between them. While the editor has
input, a list that starts with a press `at` a point on the picture goes
through: that press gives the game input back, as a person's click on the
viewport does, without reaching the game as a click, and the rest of the list
follows. Pad events go through whoever has input, to the game. In any other
list only key and button releases and pad events go through, the releases to
the editor, so a key pressed before the editor took input is not left held; a
list that holds anything else answers `input_released` once those are sent.
After an event that gives the editor input, or stops the game, the same holds
for the rest of the list: its releases are sent, and if anything else was left
out the call answers `input_released` or `not_playing`, saying how many were
sent; a call whose events all went through says so in its answer.

### Errors

A failed call is a tool result marked `isError` whose text is
`{"code": …, "message": …}`. The message says what to do next.

| Code | Meaning |
| --- | --- |
| `invalid_arguments` | The arguments do not match the tool's input schema; arguments are given in a combination the tool does not take, such as `target`, `entity`, `component` and `components`, `kind` and `always`, `set_camera`'s two forms, or `place_asset`'s `fit_to` or `placements` with `position`; a value is outside what the tool takes, such as a `fovy` out of range, a `size` or a `scale` that is not positive, a number that is not finite, or a `placements` list that is empty or longer than 256; or `screenshot`'s `path` cannot be written |
| `no_project`, `no_scene`, `not_playing` | The tool needs an open project, an open scene, or a game playing |
| `busy` | `open_project` while a project is opening, `save` of a scene still loading, `screenshot` of a picture not drawn yet, or `measure` or `plan_view` of a mesh that has loaded or is loading and has no bounds yet; the message names its entity |
| `nothing_to_measure` | `measure` or `plan_view` of an entity, or a scene, with no mesh under it |
| `mesh_not_loaded` | `measure` or `plan_view` of a `MeshComponent` that never gets bounds: its handle is not set, or names a mesh that is neither loaded nor loading; the message names its entity |
| `unknown_entity`, `stale_entity` | The id names no live entity of the open scene, such as the editor's camera, or of the game while it plays; or a slot that now holds a newer one |
| `unknown_component` | The entity does not carry the component, or for `add_component` no registered component has that name; the message lists those it could be |
| `ambiguous_component` | The short name names several components; the message lists their full paths |
| `unknown_target` | The front document has no value of that name; the message lists those it has |
| `ambiguous_target` | The front document has more than one value of that name |
| `unknown_path` | The component or value has no such property path; the message lists those `inspect` shows |
| `invalid_value` | The JSON does not decode to the property's type, whether an adapter edits the path or not; the message says why |
| `not_editable` | The adapter that edits the path offers no value edit, or the path is under a list and its type has no JSON form and no registered `Default` |
| `not_a_list` | `list_push` or `list_remove` on a path that is not a list, or on a `Vec` with an editor registered for its exact type |
| `index_out_of_range` | `list_remove` with an index past the end; the message names the length |
| `unknown_asset` | The asset is not in the catalogue |
| `unknown_gizmo` | The scene has no gizmo kind of that name; the message lists those it has |
| `open_failed` | The project or asset did not open; the message is the editor's status |
| `unsaved_changes` | The call would discard unsaved edits; retry with `unsaved` |
| `save_failed` | `save`, or a save asked for by `unsaved: "save"`, failed; the message is the editor's status |
| `play_failed` | The game did not start; the message is the editor's status |
| `input_released` | `send_input` while the editor, not the game, has input, with a list that does not start with a click on the picture and holds more than key and button releases and pad events; the releases and pad events, which always go through, were sent |
| `refused` | The call cannot act in the current state, or the editor refused the edit; the message says why |
| `timeout` | What the call waited for did not happen within 30 seconds; for `place_asset`, the asset was still loading, or the scene it placed in was not the one stepping |
| `internal` | No system answered the call: a bug |

A tool system that panics takes the editor down, as any system does.

## How the crate is laid out

The editor is one `App`, the one the window host drives. It holds the window,
the UI, the panels, and the documents, and no scene entity. A scene being
edited lives in an `App` of its own, the edit `App`, which the editor builds,
steps, and drops. The crate has three parts:

- `src/hosted/` builds an `App` from a recipe, holds it on its document as a
  `HostedApp`, steps it, feeds it the viewport's input, and carries messages
  both ways. A `PendingApp` is building while the editor polls its plugins'
  `ready` each `First`, then finishing: `finish_plugin_build` and the ready
  step run on a `hosted-build` thread, and the editor joins it in a later
  `First` and hands the `App` the current asset registry. Dropping the
  `PendingApp`, however it is removed, detaches the thread and sets a flag the
  thread reads after `finish_plugin_build`: it then cancels the `App`'s loads,
  skips the ready step, and drops the `App`.
  An edit or play `App` then warms up: the editor steps it hidden once per
  `First`, whatever tab is in front and with no input, until a step leaves its
  `AssetServer` not loading, no `SceneLink` that is `Waiting` with its scene
  loaded or loading (a `Refused` one counts as settled), and `render_assets_settled` true, or until
  `WARM_UP_LIMIT`, 10 s after the join. A `WarmUpLimit` resource in the
  editor's world, when present, replaces `WARM_UP_LIMIT` for the edit and play
  `App`s it starts. The pipelines of the scene's materials are built in these
  steps, on the editor's thread; those every `App` needs are built on the
  `hosted-build` thread.
  Only then does it become the document's `HostedApp`; a panic in a hidden
  step is the build's failure, in the step `warming up`. A preview `App` skips
  the warm-up, so its materials' pipelines are built once it is shown. `finish_blocking` and `PendingApp::finish_now` finish on the
  calling thread and skip it too.
  Finishing on the thread and the warm-up happen only when `register_editor`
  inserts `FinishBuildsOffThread`. Without it, as in tests that build the
  editor's world themselves, `First` finishes a ready `App` on the editor's
  thread and makes it the `HostedApp` at once, with no warm-up.
  Every hosted `App` uploads at most `HOSTED_UPLOAD_BYTES_PER_FRAME`, 32 MiB,
  of render assets per frame, set after the recipe and again after
  `finish_plugin_build`, so a game's own `RenderAssetBytesPerFrame` does not
  apply in the editor.
- `src/tools/` is everything that runs inside an edit `App`: the editor camera,
  the grid, picking, the component gizmos (`component_gizmos.rs`), the
  transform gizmo, and the listeners that apply each edit. `EditToolsPlugin` installs it. The half that edits and captures a
  scene needs no renderer; the viewport half is added when the recipe has one.
  In that half, `ViewportEnvironmentPlugin` mirrors the scene's environment
  onto the editor camera: each frame it copies `Sky`, `CameraEnvironment`,
  `Exposure`, `AutoExposure`, `Bloom`, `ScreenSpaceAmbientOcclusion`,
  `Tonemapping` and `Msaa` from the scene's `MainCamera` (the one with the
  lowest entity index), and removes each copy when that camera lacks it or
  the scene has no `MainCamera`. Its `DepthOfField` is not copied, so what
  you work on stays sharp; it shows in Play. It writes only when the value differs, so the viewport is lit
  and drawn as the level's camera sees it in Play, and an agent changes it
  through `add_component`, `set_property` and `remove_component` on that
  camera. A scene with no `Light` and no `Sky`, such as one holding a lone
  crate or character, is lit instead by an ambient light of
  `UNLIT_SCENE_AMBIENT` (1.0), keeping the scene's fog; adding a light or a
  sky gives the scene's own lighting back. The edit `App`'s `ViewportShading`
  resource, set by the `SetViewportUnlit` signal, puts `UnlitView` on the
  editor camera, which draws by base colour and emission alone.
- The panels (hierarchy, inspector, viewport, tabs, content, dock), the
  viewport's Lit/Unlit button (`viewport_shading.rs`) and its Gizmos menu
  (`gizmo_choices.rs`) run in the editor's `App`. Both buttons sit in the
  viewport's `ViewportToolbar`, a row on its top-right corner that a viewport
  feature adds its button to when the toolbar is added.

The dock (`src/dock.rs`) tiles the window; nothing is drawn over anything
else. From the top: a bar with the brand, the tabs, the stats and the window
buttons; a row of the `Left`, `Centre` and `Right` regions; the `Bottom` strip
across the full width; and the `Status` line. The hierarchy is in `Left`, the
viewport in `Centre`, the inspector in `Right`, the Asset Browser in `Bottom`
and Chatter in `Status`. The viewport, and so the game while it plays, is
exactly the space the panels leave. A panel declares its region in its
`PanelDescriptor`, and `PanelRegistry::region` gives a region's node.

Each panel in `Left`, `Right` and `Bottom` is a card, `dock::card`: the
theme's panel with its large corner radius and a faint outline, on the opaque
canvas backdrop. The viewport's picture has the same corners. The cards stand
the theme's `dock_gap` (8 px) apart and as far from the window's left and
right edges; the top bar and the status line have no fill of their own. A
tab's hosts are cards too, and two cards in one side region stand `dock_gap`
apart. The Play button on the Scene tab is a pill filled with the accent that
shows `play` and "Play"; while the game runs it is outlined in the error
colour and shows `stop` and "Stop". Beside it, while the game plays, stand a
"Pause" button, which reads "Resume" while the game is paused, and a "Step"
button, enabled while it is paused.

The sizes of the editor's own elements, which the theme does not hold, are the
`EditorMetrics` resource (`metrics` module), in logical pixels: `tab_height` 30,
the tabs and their strip; `pill_height` 24, the Play, Pause and Step pills;
and `picker_menu_width` 240, every picker menu. A graph canvas's node box is the
theme's `graph_node_width` (224 px), since the canvas lives in `concerto-ui`. A picker button's padding and gap are the theme's
`picker_padding` (8 px) and `picker_gap` (6 px); the inspector's variant picker
uses the same button.
Each plugin that reads `EditorMetrics` inserts the default when it is missing,
so an `App` built from part of the editor gets these sizes too.

The theme's colours and sizes, these metrics, the gizmo colours and the dock's
sizes are published as the design system's tokens,
`docs/design-system/tokens.json`, which a test generates from the code;
[`docs/design-system/README.md`](../../docs/design-system/README.md) says how to
regenerate and publish it.

Four splitters resize the panels: between `Left` and `Centre`, between
`Centre` and `Right`, above the `Bottom` strip, and, on a tab with a bottom
host, between the Asset Browser and that host. A splitter is the gap between
two cards: it draws nothing at rest, and a line in the accent colour while it
is hovered or dragged. The sizes are the
`EditorLayout` resource, in logical pixels: `left` 260, `right` 320, `bottom`
220 and `browser` 420 to begin with. They are the same on every tab and last
for the session; no file holds them. `ResizePanel { panel, size }`, with
`panel` a `LayoutPanel` (`Left`, `Right`, `Bottom` or `Browser`), is the one
signal that changes them; a splitter's drag triggers it, and so does the MCP
tool `set_panel_size`. Its listener
clamps the size for the window as it is: `Left` no less than 180 and `Right`
no less than 220, each no more than leaves the `Centre` 320 wide; `Bottom`
from 120 to what leaves the `Centre` 240 high; `Browser` from 200 to what
leaves its bottom host 240 wide. In a window too small for the stored sizes
the dock shows smaller ones, `Right` giving way before `Left`, and the stored
sizes come back when the window grows; `EditorLayout::shown` gives the sizes
on screen.

`PanelStates` says what each of the four is on the front tab: `Sized`, which
shows its stored size and can be resized; `Hidden`, collapsed with its
splitter; or `Fill`, taking the space that is left, with no splitter. The
workspace (`src/workspace.rs`) decides it from what the tab shows: a side
region with no visible panel and no host is `Hidden`, and the Asset Browser is
`Fill` unless the tab has a bottom host. On a [form](#inspected-assets) tab
`Left` is `Hidden`, the `Centre` is hidden and `Right` is `Fill`.
`ResizePanel` for a panel that is not `Sized` changes nothing.

The brand in the top bar is the Concerto mark, `fonts::brand_mark`: the one
glyph of the bundled `Concerto Mark` face, which
[`docs/logo/build.py`](../../docs/logo/README.md) generates with the logo's
SVGs.

Every icon is a glyph of the bundled Phosphor face, drawn through
`fonts::icon` from a constant in `fonts::glyph`, which carries the glyph's
upstream name. There are two sizes. A row's icon is a 16 px glyph in a 20 px
column: a tree row's is `fonts::row_icon`, and a tab builds its own to the same
measure. An icon button is `fonts::icon_button` with `fonts::button_icon`: a
16 px glyph in a square of the theme's control height. A tree row's icon is the
muted text colour at rest and the text colour while its row is hovered or
selected, and a tab's is the text colour on the active tab and muted on the
others, whether hovered or not; the glyph, not a colour, tells kinds apart. The hierarchy shows `stack` for the scene root, `link-simple`
for a link, `camera`, `lightbulb` and `cube` for an entity with a camera, a
light or a mesh, and `circle` for any other entity, with or without children.
A link is one row, and its linked nodes are listed under it only once it is open.
The **Show linked nodes** item of a link's row menu and the checkbox in the link's
inspector header open and close it by sending `ShowLinkedNodes { link, shown }`, which
the `show_linked_nodes` tool sends too; nothing is saved. A link that holds an entity
of your own under one of its nodes is always open, and its item is checked and disabled.
A click in the viewport selects the outermost closed link, and `Select` of a hidden
node opens its link and reveals the node. The entity picker still lists linked nodes.
A closed link whose changes are not empty shows the `pencil-simple` marker itself.
While a scene is edited, a link's linked nodes show their names muted, and one
its link changes, or that holds an entity of the scene's own, shows
`pencil-simple` in the accent colour after its name. Selecting a linked node
shows the scene it is linked from above its cards, with its own components' fields
disabled and no gizmo in the viewport; selecting a link lists its changes,
each with whether it applied and a button that removes it, under a line saying
`waiting` or `refused: <reason>` while the link is not spawned.

The `AssetIcons` resource maps an asset kind's `Asset::name()` to its glyph,
and the Asset Browser's rows and the tab strip both read it. `ContentPlugin`,
`TabsPlugin` and the first `register_asset_icon` each insert it when it is
missing, so either plugin works without `FontsPlugin`. `FontsPlugin` registers
`Scene`, `Mesh`, `Texture`, `StandardMaterial` and `Skeleton`; a kind nothing
registered shows `file`. An extension crate registers its own kinds, and a
later registration of a kind replaces the earlier one:

```rust,ignore
use concerto_editor::fonts::{AssetIconsAppExt, glyph};

app.register_asset_icon(AnimationClip::name(), glyph::WAVEFORM);
```

`concerto-animation-editor` registers `AnimationClip`, `AnimationGraph`,
`BoneMask` and `RetargetRig`, and `concerto-motion-matching-editor` registers
`MotionDatabase`.

The recipe is the `recipe: fn(&mut App)` field of `EditorPlugin`.
`concerto_editor::run` passes the game's recipe, such as `tech_demo::game`, the
same function the game's own `main` hands to `concerto::run`. Each scene's edit
`App` is created with `App::for_editing()` and built from it when the scene file
has loaded, and dropped when its tab closes or another scene replaces it. In an
edit `App` only the main-world systems marked `.at_edit_time()`
(`concerto_app::edit_time::AtEditTime`) run; the others keep their place in
the schedule and do nothing, and render-world systems all run. An unmarked
listener passed to `App::add_listener` is not added. A listener added through
`World::add_listener` or inserted on an entity is never filtered, including
one added that way from a plugin's `build`. Everything registered inside an
edit `App` through `add_system` or `App::add_listener`, the tools in
`EditToolsPlugin` and the systems and listeners of a test recipe included,
must be marked.

A panic while the edit `App` is built does not take the editor down. That
covers the recipe and every plugin's `build`, each plugin's `ready` and
`finish`, the `Startup` schedule, the ready step that publishes the content
and opens the scene, and every hidden step while it warms up. The half-built
`App` is dropped once every system it was running has returned, the panic is
logged, and the Scene tab shows "Could not open scene: <panic message>", as a
failed load does.

A panel reaches the scene in two ways and no other:

- `EditWorld<T>` reads the edit `App`'s world: `EditWorld<Query<&Name>>`,
  `EditWorld<Res<Selection>>`. `T` is any read-only system parameter.
  `EditWorld<Res<T>>` skips its system with a warning on every frame the scene's
  world has no `T`, so name only resources the tools always insert, such as
  `Selection` and `AppTypeRegistry`.
- `EditWorldSignals` sends a signal to it: `scene.trigger(Select(Some(entity)))`.
  The listeners run when the system's commands are applied.

Both reach the document marked `EditTarget`: the front tab's scene, once it
has an `App`. A system that takes either is skipped while no document has the
marker, which includes while its game is starting. While the game plays, both
reach the running game's world instead of the scene's. Code changes the target
only by triggering `SetEditTarget`; its listener moves the marker. A panel
therefore keeps what it shows in a resource of its own, fills it in a system
that takes `EditWorld<T>`, and empties it in an `On<Remove<EditTarget>>` listener.
`is_changed()` and `Changed<T>` through `EditWorld<T>` mean "since this system
last read the target", in the target's own clock: a scene system's write, a
signal sent through `EditWorldSignals`, or a direct write by the host is seen
on the next run. The first run against a newly targeted world sees everything
stamped within `MAX_CHANGE_AGE` as added and changed.

An `Entity` of the edit `App`'s world is not an entity of the editor's. A field
in the editor's world that holds one is named for it: `scene_entity`,
`scene_target`, `scene_parent`.

The Asset Browser, the content browser, is a `UITree` over the editor world's
`AssetRegistry`, which opening a project fills by scanning the content headers
and which is empty while no project is open. The editor scans only then; content
that git or a file explorer changes while the project is open shows after it is
reopened. The tree mirrors the
project's `content/` folder: the folders and
assets directly inside it are the top-level rows, a folder shows the `folder`
glyph, `folder-open` while expanded, and holds its subfolders and assets, and
an asset shows its kind's glyph from `AssetIcons` and its name.
A folder appears once it holds an asset at any depth; empty directories are not
shown. An import that made a scene is folded into one row: the scene, the
import's face, named after the source file (`crate` for `crate.glb`), with
every other asset of that source as a row under it, collapsed, whatever kind
it is and wherever its file is. The face is the scene asset itself, so it is
selected, opened and dragged into the viewport as one, and a part is still an
asset row. When the face is the only row of its folder, the folder is left out
and the face takes its place in the folder above, so `props/crate/scene` shows
as `crate` under `props`. An import with no scene, a texture or the
animations of older BVH imports, is not folded. An import's meshes, materials
and skeletons are stored inside its scene file; each is still a registry entry
and a row under the face, named as its own file would be. An import's scene is
never saved over, so an import stays folded. `ImportFolds`, in
`import_fold`, is the grouping, by `AssetEntry::provenance`; `list_assets`
reads the same one. In each folder, subfolders come first, then assets, each alphabetically
ignoring case, and folders start collapsed. When the registry changes, after an
import, a New or a save, the tree keeps the rows of folders and assets that still exist, so
expansion and scroll survive. Clicking a row selects it, folder or asset, but
only an asset becomes the catalogue's selection; activating a folder, by
double-clicking it or pressing Enter, expands or collapses it. A click while a
project is opening is ignored and the highlight returns to the selected asset. The search
field and the kind chips (`Scene`, `Mesh`, `Texture`, `StandardMaterial`)
hide every asset that does not match and show the
folders leading to each match, open; clearing them restores the expansion as it
was. A face matches the search by its shown name, a part by its own file name
and kind and not by the folder it is in, so searching for an import finds one
row; a matching part shows under its face. The footer counts the matching assets. The navigation keys are the UI
crate's list and tree actions, as in the hierarchy.

**New** beside Import… lists one row, `New <kind>`, per creatable asset kind
(see [Custom asset editors](#custom-asset-editors) and
[Inspected assets](#inspected-assets)); Scene is the only one the editor
ships. The rows follow the registry, so the game's inspected kinds join them
once a scene's edit `App` has built. It creates in the selected folder, or in the content root when
nothing or an asset is selected. Right-clicking a folder opens a menu with the
same rows, which create in that folder; right-clicking the tree's empty space
opens it for the content root. Right-clicking an asset opens no menu. Picking a
row clears the search and the kind
chip, and puts a row with a focused name field in that folder, ahead of its
assets, expanding the folders above it and scrolling to it. The field starts as a free name: `New
<kind>`, then `New <kind> 1`, `New <kind> 2`, and so on up to `New <kind> 999`;
when all of those are taken it shows `New <kind>`, which Enter refuses. Enter, or clicking
away, writes `<folder>/<name>.gasset` with a fresh `AssetId`, adds it to the
registry, selects it, scrolls to it, says `Created <address>` in the status line
and opens it in its editor; Escape cancels and writes
nothing. A name follows `valid_asset_name`, and one already used in that folder,
by a file on disk or a registry entry, ignoring case, is taken. Enter on a
refused name keeps the field, outlines it in the error colour and puts the
reason in the footer until the next keystroke; clicking away from a refused
name cancels. Enter and clicking away trigger `CreateAsset { kind, folder, name, open }`,
the signal an extension or the `create_asset` MCP tool triggers to create an
asset without the row; its listener does the checks and the write, makes a
missing folder, and reports each request as an `AssetCreation` event with the
new id or the reason. New and the menu rows are disabled while no project is open or one is opening. The
file is always a `.gasset`, even in a project whose `content.toml` sets another
extension; there the scan looks only for that extension, so the created asset
is not listed after the project is reopened. If an unsaved Scene tab holds the open, the asset is already written
and the unsaved-changes prompt decides when it opens.

Activating a supported asset in the Asset Browser, by double-clicking it or pressing
Enter on its row, opens its editor tab. Each asset type
has one editor: another Scene reuses the Scene tab. The old preview, camera,
selection, and edits remain until its replacement loads successfully.
A failed replacement preserves them. Opening the displayed asset cancels a
pending replacement. Unsupported assets remain selectable without opening a tab.

Code learns how an open ended from events in the editor's world, written in the
frame the status text changes. Opening a project ends in `ProjectOpened { root }`
or `ProjectOpenFailed { root, message }`; a cancelled folder pick and a project
whose content cannot be activated are failures. A Scene document's request ends
in `SceneOpened { document, asset }` or `SceneOpenFailed { document, asset,
message }`: a scene that cannot be read, a build that panics, a replacement
refused over unsaved changes, and a scene asked for with no project open each
fail, and `message` is the status the tab shows. A request that is cancelled or
superseded writes neither, and neither does selecting the scene already shown.

Opening a project opens a scene in the Scene tab: the one `content.toml`'s
`default_scene` names, or else the project's first scene, by folder and then
name. A `default_scene` that is missing or is not a Scene logs a warning and
the first scene opens instead; a project with no scene opens nothing. A scene
that fails to open keeps its tab with the failure as its status, and no other
scene is tried.

With no tabs open, the editor shows an empty viewport. Switching projects
closes all editors. There is only one Scene tab, from the scene that opens with
the project until the project changes or the editor quits; it has a Play button where other
tabs have a close button. An asset editor says whether its tabs can be closed
with `AssetEditor::closable`, which is true unless it says otherwise; the Scene
editor's is false. `AssetEditorCommand::Close` still closes a Scene document.

A tab's title and an asset field name an asset with `qualified_name`: the file
name after the folder that holds it, `UAL1/rig` or `enemies/graph`, so two
assets with the same file name read apart. An import's scene reads as the
Asset Browser shows it, by its source's name, and an asset directly under the
content root by its file name alone.
Tabs scroll horizontally with the wheel or trackpad, and the active tab is
revealed.

## Importing

**Import…** beside the Asset Browser search opens a file picker for glTF, OBJ, BVH, image,
Ogg and WAV sources, and those of any importer an [extension
crate](#extension-crates) added; several files can be picked at once. A dialog then lists each
file with the project-relative destination it will be copied to, which you can
edit before confirming. Enter confirms and Escape cancels. Selecting a file
shows its settings below the list: **Import settings**, the importer's own,
read from the destination's sidecar or the defaults, and, for an image,
**Asset settings**, its texture's Compression, Colour space, Max size and Mips,
read from the texture already there or the defaults. A source with nothing to
set shows "No settings". Only settings you edit are written; editing a
file's destination reads its settings again and drops your edits. A file whose
sidecar `[settings]` do not parse cannot be imported, and its row says why. Files are imported
one at a time. Each import's assets replace the registry's entries for that
source in memory as it
finishes, without a rescan and without closing open tabs. No registry file is
written.

Importing over an existing destination replaces it and keeps its asset IDs, so
everything that refers to those assets stays wired. A file that is already
inside the project is imported where it is, not copied.

The files a source refers to come along with it: an OBJ's `.mtl` and the
textures it names, a glTF's `.bin` buffers and external images. Each keeps its
position relative to the source, and replaces a file already there. A texture
the `.mtl` names that cannot be read is skipped with a warning naming it in the
log, and the import goes on without it; a missing `.mtl`, `.bin` or glTF image
fails the import. If one that can be read would land outside the project, the
import fails and nothing is copied; pick a destination deeper inside the
project. Chatter names the first failure of a
batch; the log has every one in full.

## Playing

The button on the Scene tab plays the open scene; while the game plays it reads
"Stop" and pressing it stops the game. Ctrl+P does the same. The game is built
inside the Play press, so the editor pauses briefly and the button goes
straight from "Play" to "Stop". Play saves the scene first if it has unsaved
changes; if that save fails, the game does not start and the tab says why.
While a replacement scene is loading, Play is refused with "Wait for the scene
to load".

The game is built from the same recipe as the standalone game, in an `App` of
its own, and starts from the open scene's saved file, which replaces any
startup scene the recipe declared. Its content comes from the open project.
While it builds, the viewport keeps showing the scene and the hierarchy and
inspector change nothing. Once it is ready it takes the scene's place: the
viewport shows the game, and the hierarchy and inspector act on the running
game. The scene's own `App` waits, untouched, and is not stepped. If the game
cannot be built, the tab shows "Could not start the game: <message>" and the
scene stays as it was. The game uses the OS clipboard, so copy and paste work
between it, the editor and other programs.

While playing, the hierarchy lists every top-level entity of the game's world
with its children nested: the scene's root and whatever the game spawned, such
as its character, data entities included. Only the entities that
`World::add_listener` spawns to hold a listener, which carry `GlobalListener`,
are left out. Any listed entity can be renamed, duplicated, or deleted. The `+`
adds a child to the selection, or an entity at the top level when nothing is
selected or the game has despawned the selection.

Stop drops the game and returns to the scene exactly as it was before Play.
Changes made while playing are lost and never mark the scene unsaved. Saving is
refused while the game starts or plays, with "Stop to save". Opening another
scene, opening another project, and quitting stop the game first, before any
question about unsaved changes. Play is refused while that question is open.
A game that asks to quit is stopped.

### Pausing and stepping

While the game plays, the Scene tab shows a Pause button and a Step button
beside Stop. Pause stops the game completely: the editor no longer updates its
`App`, so no system of the game runs and the viewport keeps its last picture.
The game is still playing: the hierarchy and the inspector show it and edit
it, and an edit changes the game's world at once but shows in the picture only
after the next step. The button then reads Resume, which lets the game run on
the wall clock again from that moment, with no frame measured across the
pause.

Step, enabled while the game is paused, advances it by one frame that lasts
exactly one fixed step, 33 ms, whatever the machine's speed. At the game's
time scale of 1 that frame holds one fixed step; at another scale the game's
delta is 33 ms times the scale, as in any frame. Pausing empties the
fixed-step accumulator, so in a stepped frame `Time::fixed_alpha` is 0, and
whatever is drawn between two fixed steps, such as a ragdoll's pose, shows the
earlier one: the picture is one step behind the physics, in every stepped
frame alike.

Input sent to a paused game waits and reaches it with the next step, all of
it in that one frame, pointer motion over the picture included. Who has input
does not change with pause. A paused game is advanced only while the viewport
shows it, and it is not updated when it leaves the viewport; it hears that it
lost focus with its next step. Ctrl+P stops a paused game.

The buttons trigger the signals `PausePlay(document)`, `ResumePlay(document)`
and `StepPlay { document, steps }`, which the `pause`, `resume` and `step`
tools trigger too. A paused game's document carries `PausedPlay` beside
`PlayState::Playing`, with the steps still to run; code that needs to know
reads it with change detection, and an extension's tool that would wait for
the game to run reads it on the edit target and answers at once.

Code learns how a Play ended from events in the editor's world. It ends in
`PlayStarted { document }` once the game plays, or in `PlayFailed { document,
message }`. Where the tab shows a status, `message` is that status: "Wait for
the scene to load", "No scene is open", the failed save's "Save failed: …", or
"Could not start the game: …". A Play the tab says nothing about fails too:
"The game is already playing", "Answer the question about unsaved changes
first", "Wait for the project to open", a Play on an entity that is not a
document ("No scene is open"), and "The game was stopped before it started"
when the game is stopped while it builds. Every stop of a starting or playing
game writes `PlayStopped { document }`, so a stop while the game builds writes
both `PlayFailed` and `PlayStopped`; a stop with no game on writes nothing.

### Who has input

The game has the editor's input from the moment it starts playing: every key,
mouse button, wheel turn, and mouse motion goes to it wherever the pointer is,
Esc included, and the editor's panels and shortcuts see none of them. The
viewport has an accent border and says "Shift+F1 to release". Three things give
input back to the editor: a click anywhere but the viewport's picture, which
then lands on whatever is under the pointer, the tab strip, the panels and the
splitters beside the viewport included; Shift+F1; and the editor window losing focus. The
game is told it lost focus, so nothing stays held in it, and any cursor grab it
asked for is let go. The border turns muted and the viewport says "Click to
play"; the game keeps running but gets no input, and the editor works as usual.
A click on the viewport's picture gives input back to the game without reaching
it as a click. Regaining window focus does not.

Ctrl+P stops the game whichever side has input, and Shift+F1 works while the
game has it; the host reads both from the window's own events while the game
has input. `hosted::input::ReleaseInput(document)` gives input to the editor
from code.

Gamepads are the exception: their events reach the playing game whichever side
has input, and the editor's panels read none. Giving input to the editor tells
the game it lost focus and then sends it the buttons and sticks held now, so a
held stick keeps driving it. The editor window losing focus zeroes the game's
pads whichever side has input. When the game starts playing, or its viewport
is shown again, it is first told about the pads connected now, with their
buttons and sticks, and about any that went away while it was hidden.

## Saving

An edited document is dirty until it is saved, and its tab shows a dot. Ctrl+S
saves the active document over the scene it was opened from. A save updates the
scene's entry in the registry in memory and writes no registry file. A failed
save reports why in Chatter and leaves the document dirty.

An import's scene, one whose registry entry has provenance, is read-only: its
file is written whole by the import and holds the import's meshes, materials
and skeletons. It opens and can be changed in memory, but a save of it writes
nothing and fails with `This scene belongs to <source> and is read-only. To
build on it, place it in a scene of your own.` That is an ordinary failed save,
so the unsaved-changes prompt's Save, `unsaved: "save"` over MCP, and Play,
which saves first, are refused with the same text. To build on an import, make
a scene with New and place the import's scene in it. Placing makes a link:
the import's nodes spawn under one link entity and are not saved into your
scene, so a re-import reaches it whole, nodes the source adds, removes or
moves included. Your changes to linked nodes are kept on the link.

Each save, whether asked for with `SaveRequested` or made by Play, ends in an
event in the editor's world: `SceneSaved { document, asset, written }`, where
`asset` is the scene the document now shows and `written` every file the save
wrote, the scene alone here, or `SaveFailed { document, message }`, where
`message` is the status the tab shows, "Stop to save" included. Ctrl+S asks for
a save only when the document has unsaved changes; otherwise it writes neither,
even while it shows "Stop to save".

Every write of a content asset in the editor also ends in
`AssetsWritten { ids }` in the editor's world, naming the assets written: a
finished import sends every asset it wrote, unless its project was replaced
while it ran; a save by any asset editor sends the files it wrote, the
`written` of its `SceneSaved`, so an asset editor's save reports them by
writing `SceneSaved`, and a tab that saves several files, or another file than
the one it shows, lists exactly those; and
a New in the Asset Browser sends the created asset. Code that keeps data
derived from other assets reads it to know when to derive again.

Replacing the open scene, closing a dirty tab, switching project, and closing
the window all ask first when there are unsaved changes: Save, Discard, or
Cancel. Escape cancels. Discard marks the scene clean, so its replacement
loads; if the replacement then fails to load, the old scene stays on screen
with the discarded edits, marked clean.

The scene root shown in the hierarchy is the editor's wrapper around the scene,
not part of it, so the inspector shows nothing for it. Its row starts expanded,
so a scene opens showing its top-level entities; every other row starts
collapsed.

The scene hierarchy is a `UITree` with one item per listed entity, nested as the
scene is. It supports selection, filtering, expansion, and keyboard navigation.
The navigation keys are the UI crate's list and tree actions and work while
focus is on a row: Up and Down move the selection, Home and End jump to the
first and last row, Right expands a row or steps into it, Left collapses it or
steps out to its parent. While the search field holds text, every row whose
name does not contain it, ignoring case, is hidden, the path to each match stays
open, and clearing the field restores the expansion as it was. When an edit or
a click in the viewport selects an entity, the hierarchy expands its ancestors
and scrolls its row into view, also for an entity created that frame. The title
counts every listed entity, collapsed and hidden ones included, and the footer
reads "Loading…" while a scene loads.
Right-click a row to add a child, a 1 m box or a 1 m cylinder under it, or to
duplicate, rename, or delete it;
the `+` in the panel header adds a child to the selection, or to the scene when
nothing is selected. Delete removes the selected entity and its descendants,
Ctrl+D duplicates it beside itself, and F2 edits its name in the field at the
top of the inspector. New and duplicated entities go last among their siblings.
The scene root can be given children but not deleted, duplicated, or renamed.
A duplicate fails when the entity refers to something outside itself, such as a
skinned mesh copied without its bones; Chatter says why.

Panels change the scene only by triggering signals through `EditWorldSignals`,
for example `scene.trigger(EntityEdit::Delete(entity))` or
`scene.trigger(Select(Some(entity)))`. The scene tools in `src/tools/` own the
listeners: one applies each kind of edit and moves the selection. The tools
know nothing about documents or panels. They report back through events that
the editor re-writes in its own world as `Hosted<E>` events carrying the
document, read with `EventReader<Hosted<E>>`: `SceneEdited`, which says the
scene changed; `SceneStatus`, which carries why an edit was refused to Chatter;
`RevealEntity`, which the hierarchy scrolls to; and one outcome per applied
edit signal: `EntityEdited { edit, result }`, whose result is the entity a
create or duplicate made; `PropertyCommitted { address, result }`, whose refusal
is a `PropertyRefusal`, `Undecodable` for a JSON value that does not decode and
`Refused` for any other reason;
`ComponentEdited { edit, result }`; and `AssetPlaced { request, result, fit }`, which
carries the `PlaceAsset` it answers, so whoever triggered one knows its outcome
from another placement of the same asset, whose
result is the entity that `PlaceAsset` made, and whose `fit` is the
`FitReport { scale, filled, target_size }` of a placement with `fit_to`; and `ShapePlaced { request, result }`,
which carries its `PlaceShape` the same way, and whose result is the entity, the
size the shape takes and the collider it got. A refused edit's result is the text its
`SceneStatus` carries, so a refused property or component edit also shows in
Chatter. `SetValue { entity, component, path, value }` writes a JSON value, in
the shape `inspect` reports, into the field at `path` of a component, or into
the whole component when `path` is empty, with no inspector adapter involved,
and reports `PropertyCommitted` and `SceneEdited` as a
property commit does. Fields the JSON leaves out keep their values. Entity
references are live entity ids such as `42v3`, asset handles are asset ids and
load through the edit `App`'s `AssetServer` as a spawned scene's do, and colors
are their linear `[r, g, b, a]`. It refuses the scene root, an unknown path, a
value that does not decode, and an entity or component that is not there, and
a refused set leaves the component as it was.
`PlaceAsset { asset, parent, at, yaw, scale, drop, fit_to }` adds an entity that uses an asset whose kind
the recipe registered with `register_placeable_asset`: named as the Asset
Browser shows the asset, under `parent` or the scene root, at `PlaceAt::Position`, a point in
world space, at `PlaceAt::Origin`, the parent's origin, or at `PlaceAt::Pointer`, a point of the viewport in logical
pixels, which lands on the scene mesh under it, else on the y = 0 plane within
200 m, else 10 m along the ray. `yaw` and `scale` are each an `Option`. A
`yaw` that is given turns the entity about world up in radians and a `scale`
that is given scales it on every axis, both in world space as the point is:
the entity's `Transform` is that placement seen from its parent, so a turned
or scaled parent does not turn or scale what is placed under it. A `yaw` of
`None` leaves the entity's own rotation at identity and a `scale` of `None`
its own scale at one, so it is turned or sized as its parent is; the two are
independent.
`drop` moves the entity straight down or up until the lowest point of its
meshes is on the first scene mesh below where it goes, and `fit_to` fits it
into an entity: it takes that entity's rotation, the largest scale at which
its bounds stay inside the entity's, both measured along the entity's axes,
and has its bottom centre put on the entity's. With `fit_to`, `at`, `yaw`,
`scale` and `drop` are not read.
`PlaceAsset::new(asset)` places at the scene root's origin with none of
these, and `with_parent`, `with_at`, `with_yaw`, `with_scale`, `with_drop`
and `with_fit_to`
change one of those. The entity is spawned and selected once the
asset has loaded, so its `AssetPlaced` can come frames later; a load that
fails or is cancelled ends it with an error and spawns nothing. A placement
with `drop` or `fit_to` ends later still: the entity is spawned with a
private `Settling` component, and after each frame's transforms are
propagated a system looks at every such entity. It waits while a link under
one has not spawned or a `MeshComponent` under one has neither `Aabb` nor
`AabbSource`, the condition `measure` answers `busy` on, and holds the others
back meanwhile, so the entities of one list are seated together and a drop
never lands on one of them. Then it works out each entity's seat from the
bounds `measure` reports and the triangle test picking uses, and a listener
sets the `Transform`, selects the entity and writes `AssetPlaced`. A link
that is refused, an asset with no mesh, a drop with nothing below and a fit
that cannot be measured despawn the entity and end the placement with an
error. So does a wait longer than the edit `App`'s `SettleLimit` resource,
20 seconds unless the recipe or a test inserts another: `Settling` holds the
`Instant` its entity was spawned at, and an entity still waiting once that
long has passed is despawned by the same listener, with an error that names the
link that had not spawned or the node whose mesh had no bounds, which a mesh
that is not set or failed to load never gets. The limit is measured on the
wall clock and not in frames, since an edit `App` steps only while the
viewport shows it and one frame's `Time::delta` is capped at 250 ms: an
entity left waiting while its `App` was parked under a playing game or sat
in a background tab is given up in the first frame after the limit. Nothing
outside the edit `App` has to ask, so a placement ends whether or not
whoever triggered it still waits, and one entity that can never be measured
holds the others back no longer than the limit. A placement whose asset is
still loading has no entity and no limit: it ends when the load does. It is refused
without an open scene, which is the case while the game plays, and
`PlaceAt::Pointer` is refused without the viewport's camera. An outcome written by a signal reaches the editor a frame later, as
any forwarded event does. An edit of a document's value does not pass through a
hosted `App`: its `Hosted<PropertyCommitted>` is written straight into the
editor's world, naming the value's document, with no frame's lag.
`HostedAppEvents<E>` is the
system input that reads `E` from every hosted `App`, keeping one cursor per
hosted world, and `forward_hosted_event::<E>()` forwards a type of your own.
Whether the scene has unsaved edits is state kept in the edit `App`
(`SceneDirty`); the document's dot follows it. A save asks the edit `App` for the
scene directly and writes it in the same step. The saved file lists every asset
the scene's components name, including ones added in the editor.

The inspector uses typed property adapters. Its "add component" row
adds any registered type declaring `#[reflect(Component, Default)]` that the
entity lacks, at its `Default` value; a card's ⋯ menu removes one. A type that
declares `Component` without `Default`, such as `Camera`, is edited and removed
but never offered. A component declared `#[reflect(Internal)]` is bookkeeping
that code maintains: it gets no card and Add Component never offers it, though
`scene_tree` still names it and the tools that take a component by name
(`inspect`, `set_property`, `add_component`, `remove_component`) reach it as
they reach any other. The engine
marks two, `SyncWithRenderWorld` and `SkeletonComponent`.

Left-clicking a mesh in the viewport selects its entity, or the link when the
mesh sits inside a closed link (inside an open link it selects the mesh's own entity), scrolls the hierarchy
to it, and shows its component gizmos, among them a box around its bounds;
clicking empty space clears the selection. A
press that moves more than a few pixels is not a click. Picking tests the
mesh's triangles, so a mesh seen through a gap in another is the one selected.
Limits: a skinned mesh is picked and boxed in its bind pose; a click selects
the mesh entity itself, which in an imported model is often a child of the node
you think of as the object; transparent texels still count as a hit; and
entities without a mesh are selected from the hierarchy.

The selected entity shows a transform gizmo: red, green, and blue handles for
the world X, Y, and Z axes, with the one under the pointer in yellow. W shows
arrows that move the entity along an axis; E shows rings that rotate it about
one. Drag a handle with the left button. A ring seen nearly edge-on cannot be
dragged; orbit a little first. The gizmo keeps its size on screen, is hidden
while the camera is being flown, and is not shown for the scene root. A drag
marks the scene dirty when it ends.

Component gizmos draw a component while its entity is selected; selecting a
parent does not draw its children's. A gizmo is a type implementing
`concerto_debug_gizmos::ComponentGizmo`, which names its component, the inputs
it reads, and its kind's `NAME`, and draws one entity at a time. The scene
tools (`src/tools/component_gizmos.rs`) register the engine's in every edit and
play `App`: `Bounds` boxes each `Aabb`, `Skeleton` joins each bone to its
parent, `Light` shows a light's reach (`range`, or 5 m when it is 0) and
`Camera` a camera's frustum cut at 5 m. A game that lists `concerto-physics-editor` adds `Collider`, `Ragdoll` (the entity holding a `RagdollId`), `Contacts`, `Box collider`, `Sphere collider`, `Capsule collider`, `Mesh collider`, `Sensor` and `Body sense`, which draw the physics components; `gizmos kind=Collider always=true` draws every collider. `app.register_component_gizmo::<G>()`
registers another in a hosted `App`; it lists the kind in that `App`'s
`ComponentGizmos` resource, and draws it only when the `App` has
`DebugGizmosPlugin`. Two gizmo types with one `NAME` panic. The
`SetGizmoAlways { kind, always }` signal draws a kind for every entity, or
again only for the selection; an unknown kind changes nothing. The editor's own
camera and grid are `EditorHelper`s and never draw a gizmo.

The Gizmos button on the viewport's top-right corner, shown while a scene is
edited or played, opens a menu with a checkbox per kind of the `App` in front,
or "No gizmos"; a checked kind is drawn for every entity. The choice is the
editor's `GizmoChoices`, one set for every scene, kept for the session:
`ComponentGizmosPlugin` (`src/gizmo_choices.rs`) sets each kind to it in every
edit and play `App`, in front, in a background tab, parked while its game plays,
or still building, by triggering `SetGizmoAlways`. A preview keeps its own. The
`gizmos` tool reads and sets the same choices. Without the plugin every kind is
drawn for the selection.

Right-drag looks around;
WASD and Q/E move while looking, Shift boosts speed, middle-drag pans, and the
wheel dollies or adjusts flight speed while looking. F frames the selection;
Shift-F frames the scene. Framing puts the default lens back when `set_camera`
or a plan view changed it. The `PlanView` signal looks down on an entity and
its descendants, or on the scene, through a 10° lens; the `plan_view` tool
triggers it, and no key or panel does.

## Placing assets

`AssetPlacementPlugin` (`placement.rs`) puts an asset in the open scene as an
entity. What the entity is made of is the asset kind's `PlaceableAsset::place`,
which the game's recipe registers with `register_placeable_asset`; the engine
registers `Scene`, whose entity becomes a `SceneLink` to the scene: its nodes
spawn under the entity as linked nodes and spawn again whenever the scene
loads again, and saving the scene stores the link and its changes, not the
nodes. No other kind is registered for now, so a `Mesh` cannot be placed. The editor never names a kind: the plugin
copies the kinds' names out of the edit `App`'s `PlaceableAssets` into its
`PlaceableKinds` resource each time a scene opens, so a panel or a tool can ask
`PlaceableKinds::contains(kind)` or walk `PlaceableKinds::iter()` with no scene
as the edit target. Before any scene has opened it is empty.

Placing is the `PlaceAsset` signal of the scene tools, described under
[Saving](#saving) with the other edit signals, and its outcome is
`Hosted<AssetPlaced>`. The `place_asset` tool triggers it with
`PlaceAt::Position`, or with `PlaceAt::Origin`, the parent's origin, when the
call gives no position, and with the call's `yaw` and `scale`, each `None`
when the call leaves it out. `position`, `yaw` and `scale` are world-space
when given; a `yaw` of `None` gives the entity no rotation of its own and a
`scale` of `None` no scale of its own, so it is turned or sized as its parent
is. It
answers when the `AssetPlaced` that carries the
request it triggered arrives; another placement of the same asset ending in the
meantime does not answer the call. With `placements` it triggers one
`PlaceAsset` per entry and answers once each has its `AssetPlaced`. An
`AssetPlaced` answers one waiting request and no more, the first that equals
the one it carries, so two entries alike, or two calls alike, each get the
entity their own placement made. `drop` goes to every request of the call and
`fit_to` to its one request, and the `FitReport` an `AssetPlaced` carries
becomes the answer's `fit scale` line. The call's wait is its `PendingCall`'s
30 seconds, longer than the edit `App`'s `SettleLimit`, so an entry that
cannot be seated ends on the edit side first and the call answers its
reason, with the lines of the entries that were placed. The tool gives up
nothing itself: a call that reaches its deadline answers `timeout`, which
happens when the asset is still loading, or when the edit `App` it placed in
is not stepping, parked under a playing game or in a background tab, and
its placements end on the edit side as they would have. The plugin adds
the tool in its `finish`, when the `App` has `McpPlugin`, so the editor without
`--mcp` has the resource and no tool.

A person places an asset by dragging its tile from the Asset Browser into the
viewport, with the [drag and drop](#drag-and-drop) widget. The payload is
`AssetDrag { id }`. The plugin gives a tile a `DragSource<AssetDrag>`, labelled
with the name the tile shows, when the asset's kind is in `PlaceableKinds`, so a
mesh's or a texture's tile does not drag and the tiles of a project opened before its scene
become draggable once the scene opens. It finds the tiles by `ContentAsset
{ id }`, the component the content browser puts on every item that shows an
asset. While the front document's game is starting or playing no tile is a
drag source. Every `ViewportRegion` is a `DropTarget<AssetDrag>`: a drop
triggers `PlaceAsset` under the scene root with `PlaceAt::Pointer`, the drop
position less the region's laid-out top-left corner, both in logical pixels,
with no yaw and no scale.
The entity lands where `PlaceAt::Pointer` says, is selected, and a refusal
shows in Chatter as any refused edit does. With no scene as the edit target the
drop does nothing. The drop and `place_asset` trigger the same signal, so an
agent places by `position` what a person places by pointer.

The press of a drag starts in the browser and never reaches the edit `App`,
which sees only the cursor moving over the picture and the release. The gizmo
starts a drag only on a press and picking selects only on a release that
follows a press on the picture, so the drop moves and selects nothing but the
entity it places; a gizmo handle may highlight under the dragged label.

### Shapes

`ShapePlacementPlugin` (`shapes.rs`) places greybox shapes, which need no asset
file: a shape is one of the engine's built-in meshes, `shapes::CUBE` or
`shapes::CYLINDER`, sized by its entity's transform, so nothing keeps a mesh, a
size and a collider in step. The signal is `PlaceShape { shape, size, position,
yaw, name, parent, collider }` of the scene tools (`tools/shapes.rs`), built
with `PlaceShape::new(shape, size, position)` and its `with_yaw`, `with_name`,
`with_parent` and `with_collider`; its outcome is `Hosted<ShapePlaced>`, which
the plugin forwards. The `place_shape` tool triggers it and answers when the
`ShapePlaced` that carries its request arrives, and the hierarchy's **Add box**
and **Add cylinder** trigger it for a 1 m shape under the row, at the row's
position.

| `BlockoutShape` | `size` | What is placed |
| --- | --- | --- |
| `Box` | width, height, depth | One entity: the cube scaled to `size`, with a `BoxCollider` of half extents 0.5, which the scale sizes. |
| `Plane` | width, ignored, depth | A box 0.1 m thick whose top is at `position`. |
| `Ramp` | width, rise, run | A box 0.1 m thick, as long as the slope, pitched so its top climbs from `position`'s height by the rise over the run, along the shape's forward. |
| `Cylinder` | diameter, height, diameter | An unscaled entity at the cylinder's middle with a `CapsuleCollider` of that diameter and height, and a child named Mesh that holds the cylinder scaled to `size`. A cylinder wider than it is tall takes a `BoxCollider` of half its size instead. |

`position` is the bottom centre of the shape in world space, for a ramp the
centre of its footprint at the low end's height, and `yaw` turns the shape
about world up as `FlyCamera::yaw` reads it; under a `parent` that is moved,
turned or scaled evenly the shape still lands there. A shape's scale is its
size, so its children would take that scale: `parent` is a group, and a shape
is not one. The cylinder is two entities because a capsule cannot take the
mesh's scale. A click in the viewport selects the child, which holds the mesh,
and moving that leaves the collider behind, so move the parent, from the
hierarchy.

The editor does not depend on `concerto-physics`: the collider is added by its
short name, `BoxCollider` or `CapsuleCollider`, through the edit `App`'s type
registry, as `add_component` adds one, and its fields `half_extents`, `radius`
and `half_height` are written by name. `PlacedShape::collider` says what
happened: `ShapeCollider::Added`, `NotAsked`, or `Unregistered` when the
recipe registered no such component, in which case the shape is placed without
one. A recipe without `ShapesPlugin`, which `DefaultPlugins` brings, has no
built-in meshes, and the placement is refused. A shape has no material, so it
draws grey.

## Custom property editors

The inspector edits live reflected values, a scene's components and the
[values a document holds](#document-values), through typed `PropertyEditor<T>`
adapters. `concerto-reflect` provides structural access; adapters own snapshots,
widgets, and validated edits. A registered editor can handle a whole struct or
an opaque type, and can replace any built-in editor, including the numeric
fields and the `Color` row. Snapshots are cached per component, with snapshots
owned by property-row entities. Component cards carry
`InspectedComponent` and can be accessed through ordinary ECS queries.
Unchanged components reuse their snapshots;
component changes, selection changes, and editor registration changes refresh
them. Widget input and focused edit buffers continue updating every frame.

The inspector's cards sit in a column at most 760 px wide, centred in the
panel, so a panel wider than that, as on a form tab, leaves margins beside
them. A card's label column is 38% of the card's width, no less than 96 px and
no more than 260 px, so a wider panel gives labels more room.

Registration is split between the two `App`s. A component states what it
supports on its derive, `#[derive(Reflect)] #[reflect(Component, Default)]`,
and is registered in the scene's `App`, by the plugin that owns it or by the
recipe, with `App::register_type::<T>()`: `TransformPlugin` registers
`Transform`, and `RenderPlugin` registers `Light` and `Camera`. Registering a
type also registers the types its fields hold, so a component's
`AssetHandle<A>` fields need no call of their own. Registration fills the
world's `AppTypeRegistry`, which is part of the engine and needs no editor. `ReflectComponent` and `ReflectDefault` must be in scope where the
derive names them. The widget is registered on the editor's own
`App`, through `EditableApp::register_property_editor`, which needs
`InspectorPlugin` first. A recipe that adds a component of its own looks like
this:

```rust,ignore
fn recipe(app: &mut App) {
    app.register_plugin(concerto::DefaultPlugins);
    app.register_type::<Setting>();
}
```

An editor chooses the layout of the row that holds its widgets by overriding
`PropertyEditor::row_node(&self, &Snapshot, &UITheme) -> UINode`. The default
returns `standard_row_node(theme)`, which an override can start from and adjust,
as the numeric editor does to wrap a color row's fields. `row_node` runs once,
when the row is spawned, and a refresh that keeps the row does not call it
again. An editor whose node depends on the snapshot must return `false` from
`follows_snapshot`, so a value change rebuilds the row.

A widget queues its edit on `PropertyCommits`. The inspector checks it against
the widget registry and sends it to the world the value lives in. A component's
edit goes to the scene, where the tools write the value.
`PropertyEditor::apply` runs there, and its `EditContext` holds the scene
world's `AssetServer` and `AssetRegistry`, which `AssetManagerPlugin` provides.
A scene `App` without either refuses every edit with `EditError::MissingAssets`.
A document's value is edited in the editor's world, as the next section says.

### Document values

The inspector shows and edits anything that implements `PropertyTarget`: a
reflected value with a name, a `TargetWorld` saying where it lives, and ways to
read and edit it. Entity cards use `ComponentTarget`. An asset editor shows a
value its document holds with `DocumentValue<C>`, which reaches into `C`, a
component on the document in the editor's world, and lists its targets in the
`InspectedValues` component on the document:

```rust,ignore
fn build(&self, editor: &mut EntityCommandQueue) {
    let document = editor.entity();
    editor.insert((
        PaletteDocument { palette: None },
        InspectedValues(vec![Arc::new(DocumentValue::<PaletteDocument> {
            name: "Palette".into(),
            document,
            read: Box::new(|held| held.palette.as_ref().map(|p| p as &dyn Reflect)),
            edit: Box::new(|held| held.palette.as_mut().map(|p| p as &mut dyn Reflect)),
        })]),
    ));
}
```

While that document is the active one, the panel shows one card per target,
titled by its name, with no name field, add-component row or ⋯ menu, since those
belong to entity cards. `read` or `edit` returning `None` means the value is
gone: its card has no rows and an edit is refused with
`EditError::MissingTarget`. A target that checks an edit before it keeps it
implements `PropertyTarget::try_edit` as well, which answers the reason for a
refusal; the reason is the edit's `PropertyRefusal`, the document's status and
`set_property`'s reply. The workspace shows the inspector with the document's
`inspector` host above it, and the host neither grows nor shrinks while
`InspectedValues` is there, so the two do not split the card in half and what
the host holds is not clipped. `InspectedValues` is replaced, never removed,
because a removal is not noticed; an empty list shows no cards.

A document that publishes several values can show one at a time by adding a
`ShownValue` holding one of its targets: the panel then shows only that value's
card, and inserting another `ShownValue` swaps it. Every value in
`InspectedValues` stays reachable by name over MCP. `ShownValue` is replaced,
never removed, for the same reason.

A value's types are the ones registered in the document's preview `App` when it
has one, because a game's types are registered there, and otherwise in the
editor's `App`. `HostedApp::type_registry` gives the preview's. Register the
value's type with `register_type` in the `App`s it is read through: what the
registry does not hold reads "Unsupported type", and MCP refuses to write JSON
into a value whose root type is missing. A struct with no fields is not
unsupported: it has no rows, so its card is its title alone.

A value has no change detection and is not polled. It is read when an edit lands,
when `ActiveEditor`, `InspectedValues`, `ShownValue` or the editor registrations
change, when a preview arrives, and on the public signal `RefreshInspector`.
Anything else that writes the value, such as a load replacing it, triggers
`RefreshInspector` itself; the cost of forgetting is a panel that stays stale
until the next edit.
Targets that are the same `Arc`s keep their cards and their rows, so a focused
field keeps its text. Different targets rebuild the cards and reset the scroll.

A value's edit runs in the editor's world, and its `EditContext` holds the
editor's `AssetServer` and `AssetRegistry`; without either every edit is refused
with `EditError::MissingAssets`. That is a limit on handles: the editor's server
knows only what its own `App` registered, which is `RenderPlugin`'s `Mesh`,
`Texture` and `Skeleton` and whatever an extension adds with `register_asset`.
So a value holding another handle type cannot take a picker edit, even when its
types come from a preview that knows the asset. An extension that edits
references to a kind the editor must not load calls
`AssetServer::name_asset::<A>()` instead: a handle to `A` is then written weak,
naming the asset and loading nothing, as the graph tab does for
`AnimationGraph`. A commit queued before the
editor registrations changed is refused and reported, where a component's is
only logged. The outcome is one `Hosted<PropertyCommitted>`, naming the value's
document and not the active one,
so a tab switch cannot credit an edit to the wrong tab. A refusal also sets that
document's `EditorDocument::status`, which only a scene's chrome shows by itself,
so an asset editor puts it in one of its own panels. Nothing else happens by
itself: an asset editor reads the event to insert `Unsaved` and to tell its
preview.

`PropertyTarget::saved` says whether an edit to the value changes what a save
of its document writes; it defaults to `true`. A value that only steers what a
tab shows, such as a preview setting, returns `false`: its edits still report
`Hosted<PropertyCommitted>`, but do not mark an inspected asset's tab unsaved.

A panel that writes a value by path, rather than through an inspector row,
triggers the public signal `WriteValue { target, path, json }`. Its listener
runs the code behind MCP `set_property` on a value, with `path` as `inspect`
shows it and `json` as `set_property` takes it, so the panel and MCP write
through one code path. The outcome is reported as `Hosted<PropertyCommitted>`,
and a refusal, an unknown path included, sets the document's
`EditorDocument::status`.

A custom editor on a value row must not use `EditWorld`, which skips its system
while no scene is the edit target. It reaches its document through
`Res<ActiveEditor>`, because value rows exist only for the front document, and
closes its menus on a change of `ActiveEditor`, because `Remove<EditTarget>`
does not fire between value tabs.

### Rows for any value

A panel that edits a reflected value it holds itself, outside any document,
puts `ReflectRows { value, types }` on one of its UI entities, with
`ReflectRowsPlugin` registered after `InspectorPlugin`, as `EditorPlugin` does.
The entity shows a row per property of `value`, as `InspectorRegistry::collect`
and the registered property editors give them, with the types of `types`, so a
type the panel's registry holds needs nothing registered on the editor's `App`.
An edit in a row is written into `value`, so `Changed<ReflectRows>` tells the
owner. Inserting another `ReflectRows` shows the new value. A value with no rows
shows "No settings". The edit does not belong to a document: it reports no
`Hosted<PropertyCommitted>`, and a refused edit is only logged.

### Enums and options

A reflected enum is edited with nothing registered on the editor's `App`.
`#[derive(Reflect)]` on an enum registers its variant names as
`ReflectEnumInfo`, and the row shows a button naming the active variant that
opens a menu of all of them, the active one selected. Picking another switches
to it, built from defaults;
picking the active variant changes nothing and leaves the scene saved. An
`Option<T>` field is a checkbox instead: checking it sets `Some(T::default())`
and unchecking it sets `None`. The active variant's fields, or the value's when
an `Option` is `Some`, follow as rows of their own, so a switch that changes
them rebuilds the card. A row under a tuple field such as `Some`'s `0` takes
the label of the nearest named field above it. `CameraEnvironment.fog` shows a
"Fog" checkbox followed by rows for its fields, Color, Density and Start. An
`Option` whose value is one row, such as an `Option<f32>` or an optional asset,
takes one row instead: the label, the checkbox, then the value's editor. An
editor registered for the exact enum or `Option` type with
`register_property_editor` still takes precedence, and its fields are not
shown.

### Lists

A `Vec<T>` field is edited with nothing registered on the editor's `App`.
`Vec<T>` registers `ReflectList`, and the field's row shows its length and an
add button, which appends `T::default()`. Each element follows, labelled by its
index from 0, in one of three shapes. An element with an editor gets that
editor's row, with a remove button at the end. An element with fields, such as a
struct, gets a heading with its index and the remove button, followed by a row
per field. Anything else gets an "Unsupported type" row with a remove button, so
whatever add creates can be removed; `Vec<u64>` falls here, since there is no
`u64` editor. Elements cannot be reordered.

Add and remove are property commits, so they mark the scene unsaved. The editor
has no undo, so a removal stands until the scene is reloaded. A list in a list,
or in an `Option`, works the same way. Every element is shown, and a list the
game rewrites stays visible: a change of length rebuilds the card, and new
values refresh in their rows. An editor registered for the exact `Vec` type with
`register_property_editor` still takes precedence, and its elements are not
shown.

### Colors

A `Color` field is edited with nothing registered on the editor's `App`. Its
row shows a swatch beside the label, and below them, across the card, four
labelled fields in the value's own space: `R G B A` for a linear or sRGB color,
`H S L A` for an HSL one, with hue shown and typed in degrees. Editing a field
keeps the space; the inspector never converts a color to another one. Linear red, green and blue accept any value
from 0 up, so HDR colors can be typed; sRGB channels, saturation, lightness
and alpha accept 0 to 1. Text outside those ranges is refused and the field
shows the value again. Hue accepts any number of degrees and wraps, so `450`
is stored as 90°. The swatch always shows the color at full alpha, and an HDR
color clips at full brightness. An editor registered for `Color` with
`register_property_editor::<Color, _>` still takes precedence.

A left click on the swatch opens a `UIColorPicker` below it: a
saturation/value square, a hue strip, an alpha strip and a hex field, and for
a linear color an intensity field holding its largest channel, so an HDR color
keeps its brightness while you pick its hue. A second click closes it, and a
click on another row's swatch moves it there. Each change is committed to the
scene as you drag or type, in the color's own space. Escape closes the popup
and commits the value it opened with; a click outside it closes it and keeps
the color. The popup also closes when the selection changes or the scene
closes.

### Names

A `concerto_name::Name` field is a text field holding its text, with nothing
registered on the editor's `App`. Submitting the field commits the typed text
as a `Name`; Escape or moving focus away puts the shown text back without an
edit. This is the interned name type, not the entity `Name` component, which
the field above the cards edits.

### Text and numbers

A `String` field is a text field that behaves like a `Name` field: submitting
commits the typed text, and Escape or moving focus away puts the shown text
back without an edit. `f32` and `f64` fields are one number field each, `Vec2`
two and `Vec3` three, each edited on its own. `usize` and `u32` fields take a
whole number from 0 up, and `i32` fields a whole number of either sign. A
fraction, a negative count, or a number the field's type cannot hold is
refused, and the field shows the value again. Nothing is registered on the
editor's `App` for any of them.

### Asset handles

`AssetPicker` edits every `AssetHandle<A>` the scene's `AppTypeRegistry` holds,
with nothing registered on the editor's `App`. The handle's registration
carries `ReflectAssetHandle`, which names the asset kind and loads an id without
the editor knowing `A`. Registering the component that holds the handle is
enough, so a game's own material gets a picker once `MaterialPlugin::<M>::new()`
registers `MaterialComponent<M>`. An editor registered for the exact handle type
with `register_property_editor` still takes precedence.

The row names the asset the handle holds, "None" for an empty handle or
"Missing" for an id the registry does not know, and opens a menu of the
project's assets of that kind, with a search field that matches each asset's
name and folder. A mesh field's menu ends with the engine's built-in meshes,
`engine/cube` and `engine/cylinder`, each marked `built in`, and a row holding
one shows that name. Picking one writes a handle loaded through the
scene's `AssetServer`, so the viewport shows the new asset at once. The edit is
refused if the id is neither an asset of that kind nor a built-in one of it, or if the scene `App` never
registered the asset type with `register_asset` nor named it with
`AssetServer::name_asset`. `AssetPickerPlugin` keeps the
row's text current; `EditorPlugin` adds it. The picker's `edit_to` takes the
handle's id, so MCP's `set_property` on a handle field picks that asset through
the same checks.

### Joint names

`JointNameEditor` edits every `concerto_mesh::JointName` field, on a field and
in a list, with nothing registered on the editor's `App`:
`InspectorRegistry::default()` registers it and `InspectorPlugin` adds its
systems. The row is a button naming the joint, which opens a menu of the bones
in the front document's `DocumentBones`, so it needs no edit target. Without
bones the button is disabled and reads the stored name in the muted colour. A
name the skeleton lacks uses the warning colour, an empty name reads `None`,
and the menu closes when another tab comes to the front. Picking the name
already set makes no edit. The picker's `edit_to` takes the value.

`DocumentBones(Option<Vec<Name>>)` is a component any document may carry: the
bones of the skeleton its value names, or `None` while it names none that can
be read. An asset type names its skeleton by implementing
`concerto_mesh::SkeletonSource` and writing `#[reflect(SkeletonSource)]`; the
editor reads the id through `ReflectSkeletonSource` without naming the type.
The generic tab of an [inspected asset](#inspected-assets) fills its
`DocumentBones`. An editor of its own fills it however it reads the skeleton,
as the motion database editor does.

The menu is `name_menu`'s `NameMenu`, opened under a button with
`open_name_menu`, which puts a search field over the names, or at a point in
the window with `open_name_menu_at`, as a right-click menu is, without one, and
closed with `close_menu`; each item's `pick` is a `Listener<UIItemActivated>`,
which a click or Enter on the item runs; `close_name_menu` closes it
when another tab comes to the front. An extension crate opens it for names of its own, as the motion database
editor's channel-type picker does.

### Entity references

`EntityPicker` edits every `SceneEntityRef` field, which is how a component
names another entity of its scene, as `CharacterLink` names a capsule and a
skeleton. The row names the referenced entity: its `Name`, or `Entity 42` as the
hierarchy writes an entity with no name or an empty one. It reads
`(not in this scene)` when the value is unset or names an entity the menu below
doesn't offer, the scene root included. The button beside it selects that
entity and reveals it in the hierarchy.

The row opens a menu with a search field, `None`, and a tree of the entities
the hierarchy lists for the edit target, without the scene root: a scene saves
only its root's children, so a reference to the root couldn't be saved. Typing
keeps the entities whose label contains the text, and their ancestors. `None` writes the unset value. A field whose entity was deleted keeps
naming it and makes saving fail until it is cleared or picked again. While a
game plays the menu lists the running game's entities, and an edit is lost on
Stop like any other. `EntityPickerPlugin`, added by `EditorPlugin`, keeps the
row's text current and closes the menu when its edit target goes. The picker's
`edit_to` takes the value, so MCP's `set_property` writes an entity reference
as a live id such as `42v3`, or the unset value, and refuses any other node
index. The unset value is the node index `18446744073709551615`, `u64::MAX`, as
`inspect` shows it; a client that reads JSON numbers as doubles must pass it
through unchanged.

An edit is the widget's own type, so a value alone cannot pass through it.
`PropertyEditor::edit_to(&value)` returns the edit that sets the field to
`value`; it still goes through `apply`, with its `EditContext`, so validation
holds. The built-in editors for `f32`, `f64`, `usize`, `u32`, `i32`, `Vec2`, `Vec3`, `Quat`, `bool`, `Name` and `String`, the
asset picker, the entity picker and the joint picker implement it; `Quat` goes
through the widget's XYZ degrees, so it comes back normalized and equal up to
rounding. It defaults to `None`, which says the editor offers no value edit. A
custom editor opts in by implementing it; MCP's `set_property` writes a field
an adapter claims only through it, and answers `not_editable` for an adapter
that returns `None`:

```rust,ignore
fn edit_to(&self, value: &Setting) -> Option<SettingEdit> {
    Some(SettingEdit::Set {
        title: value.title.clone(),
        enabled: value.enabled,
    })
}
```

See the [complete custom widget example](examples/custom_property.rs). It
includes both registrations, a non-Clone domain type, click handling, snapshot
refresh, validation, and `edit_to`. Run its headless demonstration with:

```sh
cargo run -p concerto-editor --example custom_property
```

## Custom asset editors

Asset editors are separate from property editors. Register the asset with
`app.register_asset::<T>()`, then use `AssetEditorAppExt`:

```rust,ignore
app.register_asset::<Palette>();
app.register_asset_editor::<Palette, PaletteEditor>()?;
```

The editor type implements `Default`, which is how the registry builds it.
Register after `EditorPlugin` installs its registry. Dispatch uses the asset's
serialized kind (`Asset::name()`), which is what catalogue entries carry.
Duplicate editor registrations are rejected.

A type that has no source file can be made creatable instead. Implement
`CreatableAsset`, which lives in `concerto-foundation` so a game crate can
implement it, to give the value a new asset starts from, and register with
`register_creatable_asset_editor`:

```rust,ignore
impl CreatableAsset for Palette {
    fn new_asset() -> Self {
        Palette {
            colors: Vec::new(),
        }
    }
}

app.register_creatable_asset_editor::<Palette, PaletteEditor>()?;
```

`AssetEditorRegistry::creatable()` lists the creatable kinds in name order,
each with a `Creator`. `Creator::create(project_root, address, registry)`
writes a new `.gasset` at the address with a fresh `AssetId` and no import
provenance, adds it to the registry, and returns its id. Scenes are creatable,
and a new scene is empty. Registration is refused when `New <kind> 999`, the
longest name the Asset Browser prefills, is not a valid asset name. Each
creatable kind gets a row in the Asset Browser's New
dropdown and in its right-click menu.

`valid_asset_name` holds the name rules: 1 to 64 ASCII letters, digits, spaces,
`-` and `_`, with no leading or trailing space. The names Windows reserves,
`CON`, `PRN`, `AUX`, `NUL`, `COM1` to `COM9` and `LPT1` to `LPT9`, are refused
in any case.

Implement `AssetEditor::build` using its `EntityCommandQueue` to queue the
editor's components and children. The
editor entity carries `EditorDocument` and `EditorHosts`; custom systems use
ordinary `Query` and `ProjectState` access to load assets and update their
components. Content browser and Chatter remain shared. Tag additional owned
roots with `EditorOwned(document)` so closing the editor cleans them up
recursively. Headless hosts have no UI containers.

An editor that returns `true` from `AssetEditor::bottom_host`, which is `false`
unless it says otherwise, also gets `EditorHosts::bottom`: a panel in the
`Bottom` strip, to the right of the Asset Browser, shown while its document is
active. It is as high as the strip, and a splitter between it and the Asset
Browser sets the browser's width, `EditorLayout::browser`; on a tab with no
bottom host the Asset Browser takes the whole strip. The `left` host stands in
`Left` in place of the hierarchy, `inspector` in `Right` above the inspector
panel, and `canvas` in `Centre`. Chatter stays visible on every tab. A Scene
document gets no `bottom` host.

An editor that returns `false` from `AssetEditor::left_host`, which is `true`
unless it says otherwise, gets no `left` host. On its tabs `Left` collapses, so
`status` reports `left hidden` and `set_panel_size` refuses it. An animation
graph's tab does this, since everything it would hold is a card in the
inspector.

An editor that returns `true` from `AssetEditor::form`, which is `false` unless
it says otherwise, shows its `InspectedValues` as the tab's main content. Its
documents get no `canvas` and no `left` host, only `inspector`, and `bottom` if
the editor asks for one. On its tabs the `Centre` is hidden, `Left` collapses,
and `Right` fills the row with no splitter, so `status` reports `left hidden`
and `right fill` and `set_panel_size` refuses both; `EditorLayout::right` is
left as it was for the other tabs. A preview wins: an editor with a preview
keeps the viewport and its hosts whatever `form` says.

The [custom asset example](examples/custom_asset.rs) writes no editor of its
own. Its game marks a non-Clone `Dialogue { text: String, spin_speed: f32 }`
as an [inspected asset](#inspected-assets), so the generic tab opens, edits,
saves and discards it: `text` is a text field and `spin_speed` a number field.
`cargo run -p concerto-editor --example custom_asset` opens the editor over a
temporary project holding one empty scene; New lists ExampleDialogue once that
scene's edit `App` has built. Its smoke test, `tests/editor/asset_editor.rs`, drives a
hand-built editor `App` with `ProjectPlugin`, `ScenePlugin`,
`InspectedAssetPlugin` and `ContentPlugin` through the same steps without a
window: open the project, wait for ExampleDialogue to be creatable, create and
open one, edit both fields in the inspector, check it is unsaved, save, and
decode the file.

A custom editor may load in a synchronous ECS system, as the generic tab does.
Asynchronous systems capture the `AssetEntry` in `EditorDocument.pending` when they start;
before mutating domain state, use `EditorDocument::is_request_current` with it to reject
cancelled or superseded results. Call `EditorDocument::finish_request` with a mutable
document borrow, the captured `AssetEntry`, and success or an error to update
the tab's current asset and status. A request still pending in its tab needs
that call: MCP's `open_asset` waits for it, and times out without it. A call
waiting on a request that was superseded or whose tab closed times out too. A
result for a closed tab has no document to land on, and switching project
closes every tab. An `AssetEditorCommand::Open`
for an asset that is not in the current project's registry is ignored. Failed
loads must leave the previous presentation intact. Finishing a replacement does not clear
`Unsaved`: refuse a replacement that finishes loading while the document is
`Unsaved`, as the Scene editor does, or remove the marker yourself.

To take part in saving, insert `Unsaved` on your document when the user changes
something. Ctrl+S and the unsaved-changes prompt add `SaveRequested` to the
document: remove `Unsaved` at the moment you capture what you will write, write
the asset, and remove `SaveRequested`. If the write fails, insert `Unsaved`
again and leave an error in the document's status. Removing the marker at
capture means an edit made while a slow save is in flight marks the document
again and is not lost.

A save that finishes in the system that saw `SaveRequested` hands its result to
`asset_editor::report_save`, which removes `SaveRequested`, sets the status to
"Saved <addresses>" or "Save failed: <error>", writes `SceneSaved` or
`SaveFailed`, and removes `Unsaved` after a success. Its result is a
`SavedFiles { asset, written }`; an `AssetEntry` converts into one that wrote
that file alone. The event is named `SceneSaved` for every kind of asset.

A document that holds its own edits restores them on `DiscardEdits`, which the
prompt sends when the user chooses Discard. The tab can outlive that choice, since
the open that asked for it can fail.

A worker thread that a custom editor polls for its result needs frames to be
polled in, and an agent needs to know it is running: insert `BackgroundWork` on
the document when it starts and remove it when it ends. `status` reads
`busy: yes` while any document holds it.

Register custom interaction systems in `Update` after `EditorPlugin`. Workspace
visibility uses resource change detection and host component changes; a tab
switch, and a scene opening, being replaced, or closing, release transient
input. Loading and saving belong to the custom editor.

A custom editor can bind a key in a context of its own with
`ActionMap::bind`, and push that context while its keys apply. Delete, for
one, is bound to `DeleteEntity` in `ViewportContext` and `TreeContext`, and
`ActionMap::resolve` searches from the last pushed context. The systems that
push those two run in `LateUpdate` in the public `EditorContextSet`, each
frame, so a system that pushes a context over them runs in `LateUpdate`
`.after(EditorContextSet)`; its key then wins while the pointer is over the
viewport or focus is in the tree. Read the fired action with
`EventReader<ActionFired>` and `ActionFired::is`, as the editor reads `Save`.

### Inspected assets

A game marks a reflectable content asset type as inspected with
`app.register_inspected_asset::<T>()` from its own plugin, where `T` is a
`CreatableAsset`, a `LoadableAsset` (an empty `impl` when it has no load-time
work) and `Reflect`. That registers the asset and its type in the game, and
records what the editor needs to create, decode and save it without naming
`T`. The editor learns those kinds, and the game's type registry, from each
scene's edit `App` once it has built: on `SceneOpened`, every inspected kind
that has no editor yet gets the generic `InspectedAssetEditor` and a row in New.
A kind that already has an editor keeps it, and one whose `New <kind> 999` is
not a valid asset name is skipped with a warning. `ProjectTypes` holds the type
registry of the last scene's edit `App`.

Before the first scene's edit `App` has built, and all along in a project with
no scene, an inspected kind has no editor: double-clicking one in the Asset
Browser does nothing, and MCP `open_asset` answers `open_failed`, naming it a
kind with no editor.

The generic tab is a form: `InspectedAssetEditor` returns `true` from
`AssetEditor::form`, so the inspector fills the row above the Asset Browser in
place of the viewport, with no preview and no bottom host, and
it closes like any other tab. A custom editor that calls
`InspectedAssetEditor::build` from its own `build` is its own `AssetEditor` and
is a form only if it returns `true` itself. Its document carries `InspectedDocument`, which
holds the kind's record, the value being edited, and the file's bytes as last
read or saved, and publishes the value as one
[document value](#document-values) named after the kind. Opening reads the
file, decodes it and checks that its header carries the asset's id; a file
that cannot be read or decoded, or holds another asset's id, fails the open
with the error as the tab's status. The value's types come from
`DocumentTypes`, which the tab takes from `ProjectTypes`, so the inspector
walks the game's lists, options and enums. A document whose values are in a
registry other than its hosted `App`'s or the editor's carries
`DocumentTypes`, which `DocumentValue` reads first.

An edit through the inspector marks the tab unsaved. Ctrl+S, or the
unsaved-changes prompt's Save, writes the value over the file it was opened
from, keeps the file's id, reads the written file back as what was last
saved, and ends in `SceneSaved`, with "Saved <address>" as the status until
the next edit clears it. A failed save ends in `SaveFailed`, shows why, and leaves the tab unsaved.
Discard decodes the file as last read or saved back into the value. There is
no undo. A value whose type carries `ReflectSkeletonSource` gives the document
the bones of the skeleton it names in `DocumentBones`, read again whenever an
edit, a save or a discard changes the skeleton it names, so its `JointName`
fields pick from them; see [Joint names](#joint-names). MCP works on the tab as on any document value: `open_asset`,
`inspect`, `set_property`, `list_push`, `list_remove` and `save`.

`InspectedAssetPlugin` marks edits unsaved, saves, loads and reads the skeleton
in the `Update` set `InspectedAssetSystems`; a system that reads an inspected
document's state for the frame runs after it. A custom editor for an inspected
kind, registered with `register_creatable_asset_editor`, wins over the generic
one and builds on it: its `build` calls
`InspectedAssetEditor { record: InspectedAsset::of::<T>() }.build(editor)`,
then inserts what it adds and replaces what it extends, such as
`InspectedValues` with the kind's value followed by values of its own. The
plugin's systems then open, mark unsaved, save and discard the tab unchanged.

### Previews

The Scene editor hosts an `App` for each open scene, with its own camera,
selection, and tools. Any other asset editor can host one too, a preview, by
returning a `PreviewSpec` from `AssetEditor::preview`, which is `None` unless
it says otherwise:

```rust,ignore
impl AssetEditor for PaletteEditor {
    fn preview(&self) -> Option<PreviewSpec> {
        Some(PreviewSpec { build: palette_preview })
    }
}

fn palette_preview(app: &mut App) {
    app.add_system(Update, draw_swatches.at_preview_time())
        .add_listener(set_swatches.at_preview_time());
}
```

When a document of that kind opens, the editor begins a preview `App`,
`App::for_previewing()`, built from the recipe passed to `EditorPlugin`, then
`PreviewPlugin`, then `build`. It runs only the systems and listeners marked
`.at_edit_time()` or `.at_preview_time()`, so it plays animation but spawns no
startup scene and runs none of the game's unmarked systems. It is built
asynchronously, like a scene's, and gets the project's content and registry.
A build that panics sets the document's status to `Preview failed: <message>`,
and the preview is not built again until the tab is closed and reopened.
Closing the tab drops the preview. Opening another asset of the same kind
reuses the document and keeps its preview; reset it through signals when the
asset changes.

`PreviewPlugin` gives every preview an orbit camera around the origin
(left-drag orbits, the wheel zooms, middle-drag pans), the world grid when the
recipe has a renderer, one directional light, and the default
`CameraEnvironment`. Only its camera draws, through `ExclusiveCamera`, so a
camera the preview spawns, inside a character scene for instance, does not.
None of the scene tools are added.

The preview shows in the shared viewport, which stands in for the document's
`canvas` host: a previewing document gets `left` and `inspector` hosts and no
`canvas`. Build the editor's own controls in those two hosts, and in `bottom`
when the editor asks for it; the hierarchy panel is hidden on a preview tab, as
on any custom editor's tab, and so is the inspector panel unless the document
has `InspectedValues`. A preview carries only `ViewportTarget`, which the viewport shows, routes input
to, and steps, and never `EditTarget`, which `EditWorld<T>` and
`EditWorldSignals` read. A preview is stepped only while its tab is in front
and the viewport is shown; a preview in the background is frozen.

Drive the preview with the `PreviewSignals` system parameter:
`previews.trigger(document, signal)` queues the signal, and it is triggered in
the preview's world in `First`, before the preview's next step. A signal sent
before the preview is built waits for it; one for a closed document, a failed
preview, or a document with no preview is dropped. Read back through the
preview's events: call `forward_hosted_event::<E>()` before the editor `App`
finishes building, and read `EventReader<Hosted<E>>`, whose `document` says
which preview wrote it.

### The clip, rig and graph editors

The editors of an `AnimationClip`, of a `RetargetRig` and of an
`AnimationGraph` are in the crate
[`concerto-animation-editor`](../animation-editor/README.md), which a game lists
in its `Cargo.toml`. The clip tab plays a clip on its skeleton. The rig tab
inspects a rig beside a second rig and a clip, with both characters side by
side in its preview. Both play through the crate's transport widget, a play,
step, loop and speed row and a timeline over the document's `ClipTransport`,
public for any tab whose preview plays a clip. The graph tab shows a graph's
nodes on a [graph canvas](#the-graph-canvas), where they are added, wired,
inspected and saved, and plays the graph in view on a character in its preview,
at the parameters set in the tab. In a game that doesn't list the crate a clip or a graph
has no editor, so opening one opens no tab, and a rig opens in the generic
inspector.

### The ragdoll tab and generator

[`concerto-ragdoll-editor`](../ragdoll-editor/src/lib.rs) generates a humanoid
`Ragdoll` from a retarget rig and saves it as a new asset in the open project,
and the editor works without it. Its `install` registers the `CreateRagdoll`
signal, whose one listener reads the rig, its skeleton and its reference clip,
calls `Ragdoll::humanoid`, checks the result with `Ragdoll::resolve`, writes
`ragdoll.gasset` next to the rig (or at `address`) and adds it to the asset
registry, so the Asset Browser and `list_assets` show it at once. A rig that
has no chain a humanoid needs, or an address that is taken, answers with what
to change and writes nothing.

The `create_ragdoll` tool sends the signal: `rig` is an address or id,
`address`, `total_mass` (75 kg) and `chains` (names for the rig's chains where
they are not `spine`, `neck`, `arm_l`, `arm_r`, `leg_l` and `leg_r`) are
optional. It answers the new asset's address and one line per part with its
bone, shape and mass. No skinned mesh is read, because a mesh names no
skeleton, so part radii follow the bones' proportions. The Create ragdoll
button on a rig tab sends the same signal for the tab's rig; it sits in the
tab's inspector column, which the rig tab of `concerto-animation-editor` has,
and a rig in the generic form tab has no button. A skeleton alone has no
action: the tool answers that a rig comes first.

The same crate registers the tab of a `Ragdoll`, in place of the generic form.
The left host is a tree of the parts, each under the part of its nearest
ancestor bone and labelled with its bone; a row selects its part. The panel
shows three values: `Part`, the selected part, whose shape, offset, rotation,
mass and joint the inspector's own property editors edit and whose edits mark
the tab unsaved; `Preview`, never saved, with the `drop_height`, `poke_bone`,
`poke_impulse`, `seconds` and `clip` the buttons use; and `Profiles`, the
ragdoll's strength profiles. Parts other than the selected one are not shown,
and the skeleton is the one the ragdoll was created for. Above them are **Add part**, which lists the bones that have no part,
**Remove part**, and the preview buttons **Drop**, **Poke**, **Play** and
**Reset**; Drop and Poke print the headless trial's report under them. Limits
are edited by number only.

The tab's preview is built by `ragdoll_preview`, public so another tab can reuse
it. It stands the skeleton's character in a physics world of its own: a floor
collider, a `PhysicsPipeline` (a preview `App` has none, because
`PhysicsPlugin` makes one only for a game), and the physics and ragdoll systems
a game gets from `PhysicsPlugin` and `RagdollPlugin`, added again marked
`.at_preview_time()` because the plugins' own are unmarked. A preview `App` runs
`FixedUpdate` and `LateFixedUpdate` like a game's, so they step as the
`MainSchedulePlugin` the recipe holds does. The character is the skeleton's
`scene` when its folder has one, with the skinned mesh, and bare bones
otherwise; it carries a `CharacterRagdoll` naming the ragdoll being edited, put
into the preview's `AssetStore` as edited so far and inserted again when the
value changes, which rebuilds the body. `concerto-physics-gizmos` draws the
parts, coloured by whether they are kinematic, dynamic or asleep, and each
joint's swing cone and twist range. The signals the tab sends through
`PreviewSignals` are `ShowRagdollStage`, `SetRagdoll`, `DropRagdoll`,
`PokeRagdoll`, `PlayRagdoll` and `ResetRagdoll`. Powered playback does not exist
in the engine yet, so Play follows a clip kinematically.

Four tools reach all of it. `ragdoll_parts` lists the parts of `asset`, or of
the front tab, one line each under its parent part, from the open tab's value
when there is one. `set_ragdoll_part` edits the ragdoll open in a tab by `bone`:
`shape` (capsule, box or sphere), `radius`, `half_height`, `half_extents`,
`mass`, `offset`, `swing_normal`, `swing_plane`, `twist_min`, `twist_max` and
`friction`, a part added for a bone that has none, or `remove`. It sends the
signal the buttons send, which replaces the tab's value and marks it unsaved;
`save` writes it. `test_ragdoll` runs `ResolvedRagdoll::run_trial` on the tab's current value,
`action` drop (`height`) or poke (`bone`, `impulse`), for `seconds`, in a world
of its own with no preview and no GPU, and answers whether the body came to
rest and after how long, the peak speed, the widest joint gap, and the pairs of
parts that overlap in the rest pose, by bone with the depth. `preview_ragdoll`
sends the preview a drop, poke, play (`clip`) or reset, as the buttons do, and
answers the report of a drop or a poke.

`hit_character` works on the game that is playing and needs `play` first. It
takes `entity` (the character's id as `scene_tree` shows it), `bone` (the part
that is hit), `impulse` in N·s (`[0, 0, -30]`) and `point` in world space (the
part's current position), and sends the `BodyHit` signal a bullet would send,
through `EditWorldSignals`; no physics is called directly. `shot: true` marks
the hit as a gunshot, which reaches the graph as a `Shot` message instead of a
`Hit`. The character's animation graph decides what the hit does, so the tool
watches the body and answers when the graph draws no bone from physics again:
the bone, how far the hit part got from its animated place at most, in metres,
and the seconds until the body was back on its animation. The waits are
measured in the played game's time, with a 30 s wall-clock guard against a game
that never steps. On a paused game it sends the hit and answers at once that
nothing was measured; `step`, then `body_report`, show what the hit does. When
no bone is drawn from physics within one second it
answers that the graph did not react, and says to add a flinch or shot entry
to a slot of its graph. When the body never returns, as one that is down or
dead does, it answers after eight seconds of game time with the graph's states.
An unknown entity, one with no `CharacterRagdoll`, one with no
`AnimationPlayer`, a ragdoll not built yet and an unknown bone (the reply lists
the part bones) are errors that say what to do next.

`body_report` is read-only, works on the game that is playing and needs `play`
first. It takes `entity` (the character's id as `scene_tree` shows it) and
answers at once with one line per limb, `bone · physics amount · cover`, the
amount its animation graph draws from physics and how much of the bone the
graph's nodes hold, then the states of the graph, a `node:` line for each
playing node that describes itself, and what the body senses: the text of
`RagdollBody::report`, which a game can print too. Errors are the same as
`hit_character`'s. There is no tool to start or stop a behaviour: a behaviour
is a node of the character's animation graph, which the animation graph tools
(`graph_add_node`, `graph_connect`, `graph_add_state`, `send_animation_message`)
add, edit and drive.

The tab's limp preview, after a drop or a poke, gives its character a graph
built in code, a `LimpNode` that draws every part from physics; otherwise the
character has a player with no graph, so its body follows the bones and the
clip it plays writes them alone.

### The texture tab

The editor of a `Texture` is in the crate
[`concerto-texture-editor`](../texture-editor/README.md), which a game lists
in its `Cargo.toml`. The tab previews the texture's derived levels, as the GPU
samples them, under a line giving their size, format, level count and memory,
and edits its compression settings in the inspector; a save keeps the source and
reloads the texture in open scenes. In a game that doesn't list the crate a
texture has no editor, so opening one opens no tab.

### The timeline

`concerto_editor::timeline::Timeline` is a component on a UI node, which
`TimelinePlugin` turns into a readout over a ruler, a track, a marker lane and
track rows.
The node's owner sizes it and writes its `duration`, `rate`, `time`,
`spans`, `selectable`, `markers`, `selected_marker` and `tracks`; the
widget never writes them. `Timeline` has no builders: an owner compares what it
wants with what is shown each frame and writes only what differs, field by
field when a field such as `tracks` is costly to clone.

- Pressing or dragging on the ruler sends `TimelineScrubbed { time }` to the
  `Timeline` entity. The time snaps to a frame when there is a rate.
- `spans` is a list of `FrameSpan { first, last }`, in frames, inclusive, each
  drawn as a band on the track. With `selectable` set, a drag on the track
  draws the dragged span itself, without writing `spans`, and sends
  `TimelineSelected { span }` once, when the button is released: ordered
  `first <= last`, and clamped to the clip when the pointer is released
  outside the track. A press and release without a move, and a click, send
  nothing; the owner appends the span to `spans` if it keeps it. Without a rate
  there are no frames, so the track selects nothing. With `selectable` false
  the track never sends `TimelineSelected` and the bands stay hidden.
- The marker lane sits under the track and is hidden while `markers` is
  empty. Each `TimelineMarker { time, label, locked }` is a line with its label
  beside it, in the accent colour, the muted text colour when `locked`, and the
  selection colour when its index is `selected_marker`. Markers at the same
  time stack one row each, and the lane grows to the most rows.
- Pressing a marker sends `TimelineMarkerSelected { index: Some(index) }`. A
  click on the track or on the lane outside a marker sends `index: None`.
- Dragging an unlocked marker sends `TimelineMarkerMoved { index, time }`, the
  time under the pointer snapped to a frame when there is a rate. A locked
  marker sends nothing when dragged.
- Each `TimelineTrack { label, warning, keys }` in `tracks` is a read-only row
  under the marker lane, in a scroll area that takes the wheel and fills the
  space left below the lane. A row draws a tick at each key, and keys within
  3 px of the one before join into a bar, so a clip keyed on every frame draws
  one bar. Rows take no clicks.
- While `tracks` is not empty, a label column runs down the left of every
  band: the marker lane's reads `Events` and each row's its `label`, in the
  warning colour when `warning` is set. The ruler, track, lane, rows and head
  all start after the column and stop short of the scrollbar, so times line
  up, and the track shrinks to one row's height. With no tracks there is no
  column and the track fills the space under the ruler.

The lane is rebuilt only when the markers' labels or lock flags change; a
moved or newly selected marker keeps its node. The rows are rebuilt only when
`tracks` or the ruler's width change. The head is drawn in an overlay
over every band, so it crosses the lane.

Put the listeners for these signals on the `Timeline` entity, and write back
what they decide: a `Timeline` nobody writes to does not move, and a marker
nobody moves stays where it was. `frame_at`,
`time_of_frame` and `frame_count` are the widget's conversions. Ticks keep at
least 64 px between labels. There is no zoom.

### The graph canvas

`GraphCanvas`, the widget that draws nodes and the links between them, lives in
`concerto_ui::graph_canvas` and is described in
[docs/graph-canvas.md](../../docs/graph-canvas.md). `EditorPlugin` registers
its `GraphCanvasPlugin` and the breadcrumb's `GraphBreadcrumbPlugin`, and sets
the canvas up for the editor: the arrowheads are
Phosphor's `caret-left` and `caret-right`, `CanvasSet::Context` runs after
`EditorContextSet`, and `CanvasInputBlocked` holds while the unsaved-changes
prompt or the import dialog is open, so Delete and Enter reach no canvas then.
Under `--mcp` a change of a node's badge or subtitle does not keep the editor
busy.

### Drag and drop

`concerto_editor::drag_drop` carries a value from one UI node to another under
the left button. `DragDropPlugin` draws the label and cancels a drag; a payload
type `P`, any `Clone + Send + Sync + 'static` value, is registered once with
`app.add_drag_payload::<P>()` (`DragDropAppExt`), and a second call for the
same `P` does nothing.

- `DragSource<P> { payload, label }`, built with `DragSource::new(payload,
  label)`, on an `Interactable` node makes it draggable. It can be inserted or
  removed at any time: the widget puts its own `UIDrag` and `UIPointerUp`
  listeners on the node when the component appears, with the payload and label
  as they were then, and takes them off when it goes. The node keeps its click
  and double-click listeners, but a `UIDrag` or `UIPointerUp` listener of its
  own would be replaced.
- `DropTarget<P>`, built with `DropTarget::new()`, marks a node that takes a
  `P`. The drop goes to the nearest target among the hovered node and its
  ancestors, so the target or a node inside it must be `Interactable`.
- `Dropped<P> { payload, position }` is sent to that target when the button is
  released over it, with the pointer position in logical pixels from the
  window's top-left corner. Put the listener on the target.

A press becomes a drag once the pointer is `DRAG_THRESHOLD`, 4 px, from where
it went down, the distance at which the UI stops treating the release as a
click, so a press that does not move still clicks. From then the label follows
the cursor on a layer above everything else, outlined in the accent colour
over a target and muted anywhere else. It is not `Interactable`, so it never
becomes the hovered node. Releasing anywhere but over a target sends nothing.
Esc cancels the drag, and it stays cancelled until the button is released. A
drag also ends when its source is despawned or loses its `DragSource<P>`, or
when the press is taken from the source some other way.
