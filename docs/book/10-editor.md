# 10. The editor

## Your game, inside the editor

The editor is not a separate program that loads your game. It is a library
compiled together with your game's library, by a small crate in your project,
`editor/`:

```rust
fn main() {
    concerto_editor::run_with(
        my_game::game,
        concat!(env!("CARGO_MANIFEST_DIR"), "/.."),
        &[concerto_animation_editor::install],
    );
}
```

`cargo concerto new` writes it. The last argument lists the crates that extend
the editor. It comes from your game's `Cargo.toml`, which in a new project lists
the clip editor:

```toml
[package.metadata.concerto.editor]
plugins = [
    { package = "concerto-animation-editor", install = "concerto_animation_editor::install" },
]
```

`cargo concerto editor <dir>` adds `editor/` to an existing game. With no list
in its `Cargo.toml`, the game gets `concerto_editor::run` instead, which takes
only the first two arguments, and it has no clip tab and no rig tab: its rigs
open in the generic inspector. To get them, add the entry
above and run `cargo concerto editor <dir> --update`; see the
[project tool's README](../../crates/project/README.md#editor-plugins).

Because the editor holds your recipe, every scene it opens is
built from your recipe: your components appear in the inspector, and your
edit-time systems run in the viewport. A game crate never depends on the
editor; the editor depends on the game.

```sh
cargo run -p my-game-editor
cargo run -p my-game-editor -- --project <another project directory>
```

`--project` opens another project's `content/` tree; `--decorated` uses the
window manager's title bar; `--mcp` runs the editor with no window and serves
it to an AI agent (below).

## What you can do

- **Import** glTF, OBJ and image files with **Import…** in the asset
  browser, the panel titled **Asset Browser**. Each becomes `.gasset` files in
  `content/` (chapter 5).
- **Open** a scene by double-clicking it in the asset browser. The project
  opens with its default scene, the one `content.toml`'s `default_scene`
  names, or failing that its first scene. The Scene tab has no close button:
  opening another scene replaces the one it shows.
- **Arrange** the scene: the hierarchy, titled **Score**, adds, duplicates,
  renames (F2) and deletes entities; the viewport selects by clicking and
  moves with the gizmo; the inspector, titled **Notes**, adds and
  edits components. Selecting an entity draws its component gizmos, not its
  children's: a mesh's bounds, a skeleton's bones, a light's reach or a
  camera's frustum. The **Gizmos** menu on the viewport's
  top-right corner draws a kind for every entity instead, in every scene.
- **Block out** a level with greybox shapes. Right-click a row in the
  hierarchy and pick **Add box** or **Add cylinder** for a 1 m shape under it,
  then size it with the gizmo or the inspector; an agent places a box, a
  plane, a ramp or a cylinder at a size in metres with `place_shape`. A shape
  is one of the built-in meshes of chapter 5, scaled by its transform, with a
  `BoxCollider` or a `CapsuleCollider` (chapter 8) when the recipe has physics,
  and it draws grey. Its scale is its size, so group shapes under an empty
  entity and not under each other. A cylinder is two entities, the collider's
  and under it the mesh's: move the parent, and to resize it set the child's
  scale and the collider's numbers together. The recipe needs `ShapesPlugin`,
  which `DefaultPlugins` brings.
- **Save** with Ctrl+S. A scene an import made belongs to its source and is
  read-only: a save of it is refused. To build on it, make a scene of your own
  and place the import's scene in it. That makes a link: your scene stores
  which scene it links and the changes you make to the linked nodes, not the
  nodes themselves, so a re-import updates the nodes, and a change whose node
  was renamed shows as unapplied.
- **Play** with the button on the Scene tab, or Ctrl+P. The game is built from
  your recipe and starts in the open scene. Stop returns to the scene exactly
  as it was; changes made while playing are not kept.

## Three kinds of App

While the editor runs, three kinds of `App` exist:

- **The editor's own `App`** draws the window, the panels and the documents.
- **An edit `App`** holds each open scene. It is built from your recipe with
  `App::for_editing()`, and draws the viewport.
- **A play `App`** exists while you play. It is built from your recipe like a
  normal game and starts in the open scene.

`app.is_editing()` tells a recipe or a plugin which kind it is in.

## Systems at edit time

In an edit `App`, only main-world systems marked to run at edit time run; the
rest keep their place and do nothing. Gameplay should not happen while you
arrange a level, so that is the default. Mark the systems the scene needs in
order to look right, such as something that builds a mesh from a component:

```rust
use concerto::app::edit_time::AtEditTime;

app.add_system(Update, build_fence_mesh.at_edit_time());
app.add_listener(on_fence_added.at_edit_time());
```

In an edit `App`, `App::add_listener` drops an unmarked listener. Render-world
systems always run. The edit `App` has no physics simulation, so an edit-time
system must not need it. [docs/scheduling.md](../scheduling.md#edit-time) has
the exact rules.

## Components the editor can edit

A component appears in the inspector, and is saved in scenes, once it derives
`Reflect` and is registered, as in chapter 5:

```rust
#[derive(Component, Reflect, Default)]
#[reflect(Component, Default, SceneComponent)]
pub struct Door {
    open: bool,
    speed: f32,
}

app.register_type::<Door>();
```

A component that code maintains and nobody authors adds `Internal` to its
`#[reflect(..)]` list, importing `concerto::reflect::ReflectInternal`. It is
saved as before, and the inspector gives it no card.

`bool`, `f32`, `f64`, `Vec3`, `Quat` and asset handles get editors out of the
box, and a `Vec` shows its elements with buttons to add and remove them. A
field whose type has no editor shows its own fields when it is a reflected
struct, and otherwise shows as unsupported until a property editor is
registered for it. A type that needs its own widget gets a `PropertyEditor`;
see
[Custom property editors](../../crates/editor/README.md#custom-property-editors)
in the editor's README, and `cargo run -p concerto-editor --example custom_property`.

## Agents

`--mcp` runs the whole editor with no window and serves it over
[MCP](https://modelcontextprotocol.io) on stdin and stdout, so an AI agent can
open scenes, look at them, edit them, save, and play the game. `cargo concerto`
writes a `.mcp.json` beside the game's `Cargo.toml` that registers the editor
with Claude Code, so a session started in the game's directory can drive it.
Build the editor first, since a client gives up if starting it takes too long:

```sh
cargo build -p my-game-editor
cargo run -p my-game-editor -- --mcp --project <a copy of the project>
```

The tools, their arguments and their errors are listed under
[Agents (MCP)](../../crates/editor/README.md#agents-mcp) in the editor's README.

## More

[crates/editor/README.md](../../crates/editor/README.md) documents every panel,
key, and the editor's internals.

Next: [Crate map](11-crate-map.md).
