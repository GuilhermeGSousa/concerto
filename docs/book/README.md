# The Concerto Book

This book introduces Concerto one idea at a time, with small examples you can
paste into a game. It assumes you know Rust; it does not assume you have used
an entity component system before.

Concerto is a work in progress. When the book and the code disagree, the code
wins: please open an issue.

## Chapters

1. [Getting started](01-getting-started.md): install, run an example, make a
   game with `cargo concerto`, and draw your first frame.
2. [Apps and plugins](02-apps-and-plugins.md): the recipe, `DefaultPlugins`,
   schedules, and what happens in a frame.
3. [Entities, components and systems](03-ecs.md): spawning, queries,
   resources, commands and change detection.
4. [Events and signals](04-events-and-signals.md): telling other systems that
   something happened, and reacting to it.
5. [Assets and scenes](05-assets-and-scenes.md): importing, `asset_id!`,
   handles, and scenes made in the editor.
6. [Rendering](06-rendering.md): cameras, lights, meshes and materials.
7. [Animation](07-animation.md): playing clips, animation graphs and their
   nodes, parameters, root motion, clip events and retargeting.
8. [Physics and gameplay](08-physics-gameplay.md): rigid bodies, colliders,
   characters, ragdolls, cameras that follow, and NPCs walking a nav graph.
9. [User interface](09-ui.md): nodes, the theme, widgets and listeners.
10. [The editor](10-editor.md): how your game and the editor share one recipe.
11. [Crate map](11-crate-map.md): where everything lives.
12. [Networking](12-networking.md): hosting and joining a co-op session, what is
    replicated, and giving each player a character.

## Conventions

Code imports items through the `concerto` crate, which re-exports most engine
crates under a short name: `concerto::ecs`, `concerto::render`,
`concerto::ui`, and so on. Examples also use `glam` for vectors and
quaternions; add it to your `Cargo.toml` when you need it.

Deeper references live next to the book:
[scheduling](../scheduling.md), [asset importing](../asset-importing.md),
[profiling](../profiling.md) and the
[editor's internals](../../crates/editor/README.md).
