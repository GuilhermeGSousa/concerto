# concerto-lmm-editor

The tab of a `LearnedMotionModel` and the `learned_model_status` tool, as an
extension of `concerto-editor`. Only editor crates depend on it. A game lists
it in its own `Cargo.toml`, and `cargo concerto editor <dir> --update` writes
the call into the game's generated `editor/`:

```toml
[package.metadata.concerto.editor]
plugins = [{ package = "concerto-lmm-editor", install = "concerto_lmm_editor::install" }]
```

The crate depends on `concerto-lmm` directly, so the tab
and the tool work for a game built without concerto's `learned-motion-matching`
feature; that game's graphs still show a `LearnedMotionMatchingNode` as a
placeholder. Training itself is `cargo concerto train`, outside the editor; see
the engine crate's [README](../lmm/README.md).

`install` registers `LearnedMotionModelEditor` as a creatable asset editor, so
**New ▸ New LearnedMotionModel** in the content browser makes an untrained
model and opens it, and the tab wins over the generic one the editor would give
the inspected kind. It registers the model's types in the editor's `App`, so
the form edits a model before any scene has opened. It names
`LearnedMotionModel` in the editor's `AssetServer` with `name_asset`, so a
learned node's `model` can be picked in an animation graph's tab and set with
`set_property`, and names `MotionDatabase` too when nothing has registered it,
so the model's `database` can be set in a game that lists only this crate. It
gives the kind the lightbulb icon in the content browser.

## The tab

The tab is the generic form of an inspected asset: the value
`LearnedMotionModel`, with `database`, the motion database the model is trained
from, and `training`, its `latent_dims`, `iterations` and `seed`. It opens,
marks unsaved, saves and discards as any inspected asset's tab does. The trained
part is not in the form and the tab never owns it.

The editor gives this tab only when the game's editor lists this crate. A game
built with the feature whose editor does not list it opens a model in the
generic inspected-asset tab, whose save writes back the trained part it read
on opening, so a training that finished while that tab was open is lost.
List the crate in any editor used on learned models.

Above the form, a Training block shows plain lines:

```
Source: content/characters/hero/locomotion.gasset
Stale: the database, its clips or its weights changed since training.
Run: cargo concerto train /path/to/project
Pose error: mean 0.4 cm · p99 1.9 cm · max 6.2 cm at LeftHand
Step drift after 0.2 s: mean 0.03 · max 0.41
Projection error: mean 0.01 · max 0.22
```

`Source:` names the database, or reads `none`. The second line is `Fresh`,
`Stale: …`, `Not trained` or `Source missing: <reason>`. The `Run:` line shows
for a model that is untrained or stale, and the three error lines once it is
trained. A line saying why stands alone when the model's file cannot be read.
`training_lines` builds the lines, and the tool calls it too.

A worker thread reads the model's file and computes the lines when the tab
opens, after each save, when the editor writes the database, its skeleton or
one of its clips, and when **Refresh**, the button under the lines, is pressed.
The document holds `BackgroundWork` while it runs. A training rewrites the file
from outside the editor, which tells the editor nothing, so Refresh is how the
block catches up.

A save never writes old networks back. The tab's record is
`InspectedAsset::of::<LearnedMotionModel>()` with its `save` replaced by one
that reads the model's file as it is at that moment, takes its trained part if
the file holds one and decodes, and writes the tab's `database` and `training`
with it; when the file has none, the saved model has none, whatever the tab's
value holds. Ctrl+S, the unsaved-changes prompt and the MCP `save` tool all go
through it, so a training that finished while the tab was open survives a save
from that tab.

## The tool

`learned_model_status` takes `asset`, an address or an id as `list_assets`
shows it, reads the model's file on every call, so the model need not be open,
and answers `<address> · LearnedMotionModel` followed by the Training block's
lines. Like the block, it computes them on a worker thread, since that reads
and hashes the database and every clip, and answers once they are read. It
waits for them in frames, like the tools that act, so it runs one at a time
with those:

```
content/Hero.gasset · LearnedMotionModel
Source: content/locomotion.gasset
Fresh
Pose error: mean 0.4 cm · p99 1.9 cm · max 6.2 cm at Child
Step drift after 0.2 s: mean 0.03 · max 0.41
Projection error: mean 0.01 · max 0.22
```

An asset that is not in the project answers `unknown_asset`, one of another
kind answers `wrong_kind` naming its kind, and a file that cannot be read
answers `refused` with the reason. Creating and editing a model needs no tool of
its own: `create_asset` with the kind `LearnedMotionModel`, `open_asset`,
`set_property` with the target `LearnedMotionModel` on `database` or
`training.seed`, and `save`.
