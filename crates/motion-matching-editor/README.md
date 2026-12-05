# concerto-motion-matching-editor

The asset editor of a `MotionDatabase`, as an extension of
`concerto-editor`. Only editor crates depend on it. A game lists it in its own
`Cargo.toml`, and `cargo concerto editor <dir> --update` writes the call into
the game's generated `editor/`:

```toml
[package.metadata.concerto.editor]
plugins = [{ package = "concerto-motion-matching-editor", install = "concerto_motion_matching_editor::install" }]
```

`install` registers `MotionDatabaseEditor` as a creatable asset editor, so
**New ▸ New MotionDatabase** in the content browser makes a definition and opens
it. Its `JointName` fields are edited by `concerto-editor`'s `JointNameEditor`,
which the inspector registers by default. It also registers `AnimationClip` as a
derived asset in the editor's `App`, so a derive refuses an entry naming an
additive clip even before any game `App` has added `AnimationPlugin`. And it
names `MotionDatabase` in the editor's `AssetServer` with `name_asset`, so the
`database` of a `MotionMatchingNode` can be picked in an animation graph's tab,
and set with `set_property`, while the editor never loads a database.

Listing this crate doesn't bring the clip tab. A definition's preview still plays
clips, through `concerto-animation-editor`'s `clip_preview`, but a game that wants
to open a clip in a tab lists that crate as well; see its
[README](../animation-editor/README.md).

## The document

`DefinitionDocument`, in the editor's world, holds the whole definition: a
`DatabaseEntries` with the skeleton and the entries, each entry a clip, its
ranges in seconds and Mirrored, a `DatabaseSettings` with the rate, the speed, the
simulation bone, the trajectory and the `mirror_axis`, `X` or `Z`, that
mirrored entries are mirrored across, and one `HeldChannel` per channel, a live
`FeatureChannel` under the type name a save writes back. It waits for the
preview, because a game's channel types are only in the preview's type registry.
The preview `App` holds only the stage, and nothing edits in it. A second
definition reuses the tab.

Every value is published in `InspectedValues`: `Database`, `Settings`, then one
per channel, named by its type's short name and numbered from the second of a
type (`BoneVelocities`, `BoneVelocities 2`), so MCP reaches each by its `target`.
`Database` is edited by the inspector's generic editors: the asset picker for
the skeleton and for each entry's clip, **+** and **−** on the list of entries
and on each entry's list of ranges, numeric `start` and `end` in seconds, and
the Mirrored checkbox, which makes the derived database and its playback take
the clip's poses through the mirror across `mirror_axis`. Over MCP that is
`list_push` on `entries` or `entries.0.ranges`, `list_remove`, and
`set_property` on `skeleton`, `entries.0.clip`, `entries.0.ranges.1.start` or
`entries.0.mirrored`, or on `entries` to write the whole list at once. **+** adds an entry with no clip or a range from 0 to 0;
both save, and the derive that follows says in the status which entry or range
it refused, such as `Derive failed: entry 1 has no clip`. An entry with no
ranges bakes its whole clip. Nothing else reacts to an edit: the skeleton's
bones and scene and the facts of each entry's clip are read again whenever the
document holds a skeleton or a clip they were not read for. A
channel's value finds its channel by a `ChannelId`, so a commit queued against a
removed channel changes nothing, and can't land on the one that took its place.
The inspector shows the one value `ShownValue` names, `Settings` at first, and
`Database` once an entry is clicked. A
document opens with an empty `InspectedValues`, so a refused open or a failed
preview keeps the inspector under the `inspector` host, with no card.

Opening a definition is refused with a status when it holds a channel whose type
is not registered in the game, that is not a `FeatureChannel`, or whose stored
value does not fit its type, so that a save cannot drop or change it.

An edit through a card comes back as `Hosted<PropertyCommitted>`, and an `Ok`
marks the document `Unsaved`. `save_definitions` saves any document with
`SaveRequested`, in front or not, writing each channel under its stored type name,
so a save with no edit writes the same definition.
Discarding unsaved edits puts the document back as it was last read or saved.

## The panels

The `left` host scrolls and holds:

- A skeleton that cannot be read says why in a line at the top.
- **Entries**: a row per entry with its clip's name, or `No clip`, then
  `Whole clip`, `1 range` or `3 ranges`, and Driven, `60 of 65`: 60 of the
  skeleton's 65 bones have a channel in the clip. It uses the warning colour
  when that differs from the clip's bones, so the clip names bones this
  skeleton does not have. Before the clip has been read it reads `Reading…`,
  with no skeleton `No skeleton`, and for a clip that cannot be read
  `Can't read`. A click selects the entry, which the timeline and the preview
  follow, and shows `Database` in the inspector, where entries are added,
  changed and removed. When an entry is removed the selection stays on the
  entry at its index, moves to the last one when that is gone, and clears with
  the last entry. The same clip can be listed twice, once mirrored, to give
  the database both sides of the motion.
- **Settings**: a row that picks `Settings`.
- **Channels**: a row per channel with its value's name. A click picks it, **−**
  removes it, and **+** opens a menu of the types in the game's type registry
  that are a `FeatureChannel`. A new channel goes last, at the value its type's
  `Default` gives it. Adding or removing a channel replaces `InspectedValues` and
  `ShownValue`, and removing the shown one goes back to `Settings`.

`ShownValue` is the only record of which row is picked. An edit in the inspector,
or a change in `left` that changes the definition, marks the document `Unsaved`;
picking an entry or a channel changes only what is shown, and does not. Picking
an entry shows the `Database` value in the inspector. With a failed preview there are no live channels: the
inspector shows no card, `left` lists what the file holds, its controls are
disabled, only an entry can still be selected, and Save is refused with a status.

Clips are read off the main thread: a worker reads each clip that has no
`EntryFacts` against the current skeleton, on open, when an entry is added and
when the skeleton changes. Opening a definition reads them again, so a tab does
not see a clip re-imported while it is open. The document holds `BackgroundWork`
while any of its workers runs, so under `--mcp` frames keep running and `status`
reads `busy: yes` until the rows settle.

The `bottom` host holds a `Timeline` of the selected entry, read from the same
`EntryFacts`. Its head follows the preview, as described below, and its readout
gives the head in seconds and frames, `6.47 s · f194 / 301`. Its track shows
every range of the entry as a band, and none for an entry that uses the whole
clip. A drag on the track appends a `TimeRange` to the entry, from
`time_of_frame` of the first and last frames, each capped at the clip's duration
because rounding can land above it and `bake` refuses that. Ranges may overlap,
and nothing merges or sorts them; a range is changed or removed in the
inspector. The drag is committed as a write of `Database`'s `entries`, the path
`set_property` writes too, so it marks the document `Unsaved` and refreshes the
inspector like any other edit. A drag appends nothing while no entry is
selected, while the entry has no clip or its clip has not been read, and for a
clip with no detected rate, which has no frames.

The `inspector` host, above the normal inspector, holds the stats of the derived
database, in a list that scrolls past 160 px, and the document's status on a line
of its own when it is not empty. The next edit clears the status.

## Deriving

The database a definition plays is derived data: nothing is baked into the
project, and there is no Build button. The document derives it on open, after
each save, and when an `AssetsWritten` names its skeleton or one of its clips,
as an import of that clip sends. Discarding unsaved edits derives again, which
finds the cached blob, so a database an edit stopped plays again. It derives what
was last opened or saved, so an
unsaved edit derives nothing and the preview plays the last derived database.
Nothing is derived while the preview is not running, with no skeleton or with no
entry.

A worker thread reads the inputs with `DerivedInputs::read` from the project's
content and the editor's `AssetRegistry`, and computes the key. The editor's
`AssetServer` holds the project's `derived-cache/`, the one a hosted game and a
native run of the game use, so a blob found under that key is applied as it is,
and a weight change, which the key leaves out, finds the blob it had. Otherwise
the worker derives the blob, writes it to the cache and applies it, while the
status reads `Deriving 2 of 6 ranges`: the span being worked on, out of how
many, where each range of each entry is one span and an entry with no range is
one. A
cache hit leaves the status alone, except a `Deriving …` line left by a derive
it replaced, which it clears. An error shows as `Derive failed: …` and
stops the database, and so does a channel weight that is not finite and
positive, on a cache hit as on a miss. A derive writes its lines only over an
empty status, the line it started over, or its own last line: a line written
while it runs, such as `Save failed: …` or the error of a refused open, stays.

The document holds `BackgroundWork` while the worker runs, so under `--mcp`
`status` reads `busy: yes` until it ends. A result is dropped when the tab has
opened another definition since, or when another derive was asked for while it
ran; closing the tab or opening another definition lets the thread run to its
end, and its blob still reaches the cache. The stats come from the derived
database: the frames in all, the memory, one row per baked span with its frames,
and each channel's mean and standard deviation. A span's row reads its clip's
name and its range, `walk · 0.00–0.50 s`, or the name alone for a whole clip. A
span shorter than the trajectory looks ahead gets a warning.

## The preview

`database_preview` adds `clip_preview` to the game's recipe, so a definition's
preview has the same stage as a clip's. It shows the scene named `scene` in the
skeleton's folder, read again whenever the skeleton changes, with its bones
drawn by the `Skeleton` gizmo set to Always. A folder with no such scene leaves the
stage empty, and a scene that cannot be read says why at the top of the left panel.

The derive's worker also decodes what the database needs to play from the inputs
it read: the skeleton and the clips of the definition as last saved, which may no
longer be the ones an unsaved edit shows. They reach the preview as `Arc`s in a
`ShowDatabase` signal, and the editor sends `ClearClip` with it, so only one system
writes the bones. Then
`play_database` steps a frame index at the database's `rate`, looping the span
last sought, or every frame in order until one is, and writes
`database.pose(frame, ..)` to every bone with a match by id in the skeleton's `bone_ids`. That pose holds each
parentless bone relative to the simulation bone, so it is placed by
`database.simulation(frame)` first: the character goes where the clip takes it,
the camera follows it, and the simulation bone, a yellow ring with an arrow along
its facing, is drawn under it with `DebugGizmos`. After an unsaved edit the last
derived database plays until the next save derives again.

Every channel also draws the frame's features, through its `preview` and
`preview_features`, so a game's channel can add its own shapes. The channels are
the derived database's, so after an unsaved edit they draw what was last saved.
Channels take colours in turn from a palette without the simulation bone's yellow.
Each is dimmed unless it is the one picked under **Channels**, which draws at full
colour, so with `Settings` picked they are all dimmed. `ShowChannel` tells the
preview which one, by its index among the derived channels, and only when the
definition's channel there has the type the derived one has, so an unsaved edit
never highlights the wrong channel.

With no derived database to play, because nothing was derived or the derive
failed, the preview plays the selected entry's whole clip through `clip_preview`,
read on a worker. Picking another skeleton stops a database at once. No clip plays
while a derive is asked for or running, so a definition that derives never
flashes a clip when it opens. That clip plays unmirrored, even for a mirrored
entry; once the database is derived, it plays the mirrored frames.

The `Timeline` is always the selected entry's. With a clip its head is the
preview's time and a scrub sends `SeekClip`. With a database, `SeekDatabase` and
`DatabaseProgress` name a baked span, and the tab finds an entry's spans with
`spans_of_entry` and a span's entry with `span_source`. Selecting an entry moves
the playback to the first frame of the entry's first span, and seeks again when
a derive moves that span. A scrub sends `SeekDatabase` to the span of the entry
whose range holds the time, or the nearest one, the first of two that overlap,
at its nearest derived frame, and the playback then loops that span.
`DatabaseProgress` moves the head while the span it names belongs to the
selected entry, so the head returns to the span's first frame each time it
loops. An entry whose clip is not the one derived at its place, or whose
Mirrored differs from the derived entry's, is not sought, so the head stays
where it is and the playback goes on looping the span it was in. Its spans are
the derived ones, so a range added since the last save is not sought until the
next save derives it. The tab has no transport: the preview always plays, and a
scrub moves it without pausing.

## Joint names

`JointName` fields are edited by `concerto-editor`'s `JointNameEditor`, which
lists the bones in the document's `DocumentBones`; see the editor's
[README](../editor/README.md#joint-names). The definition's document fills
them from the skeleton it reads, replaced whenever the skeleton changes and
`None` when there is no skeleton or it cannot be read. A name the skeleton
lacks uses the warning colour, and a derive fails naming it. The channel-type
picker opens the same `NameMenu`.
