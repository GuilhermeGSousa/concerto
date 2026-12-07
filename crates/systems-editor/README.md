# concerto-systems-editor

The system graph tab, as an extension of `concerto-editor`: the schedules of
the game's `App`, one at a time, with their sets, systems and ordering. It
only shows; nothing in it edits the game. Only editor crates depend on it. A
game lists it in its own `Cargo.toml`, and `cargo concerto editor <dir>
--update` writes the call into the game's generated `editor/`:

```toml
[package.metadata.concerto.editor]
plugins = [{ package = "concerto-systems-editor", install = "concerto_systems_editor::install" }]
```

`install` registers `SystemGraphPlugin`, which registers `SystemGraphTool` as
the [tool editor](../editor/README.md#tool-editors) `system-graph`, titled
"System graph", runs its tab, and adds its MCP tools when the editor serves
MCP. Without this crate the Tools dropdown has no System graph row.

## Where the graph comes from

Opening the tab, from the Tools dropdown or with MCP `open_tool
kind=system-graph`, starts `hosted::describe` with `HostRole::Edit` on the
game's recipe: an editing `App` is built from the recipe alone, its plugins
finished, both worlds compiled with every system kept and described, and the
`App` dropped without running `Startup`. No audio device is opened. While it
builds the document carries `PendingDescription`, the tab reads `Building the
game's schedules…` and MCP `status` reads `busy: yes`; a recipe or plugin that
panics leaves `DescriptionFailed` and the tab shows its message. The graph is
described once per opening, so a change to the game shows after the tab is
closed and opened again in a rebuilt editor. A system that does not run at edit
time is described with its real access and marked `game only`. A recipe with
the renderer describes only where there is a GPU, which the editor always has.

## The tab

- **Left.** The worlds, `Main` and `Render`, each with its schedules and their
  system counts, in the order the world runs them and then by name. A
  schedule with no system is not listed. Clicking one shows it.
- **Centre.** A breadcrumb over a read-only canvas that zooms with Ctrl and the
  wheel, its nodes placed by `layout::layered` over the constraint links alone,
  so ordering runs left to right and selecting never moves a node.
  At a schedule there is one node per set, titled with its name, subtitled
  `set`, badged with its member count and drawn as one that opens, and one
  node per system in no set. Double-clicking a set opens it: its systems, and
  one node per schedule-level node tied to one of them, subtitled `outside this
  set`; double-clicking one of those goes back up and selects it. A system
  node is titled with the last segment of its path, subtitled with its module
  path, with `· game only` when it does not run at edit time, and badged with
  its order, one valid order the schedule resolved. A node with unconstrained
  conflicts is outlined in the warning colour, and its subtitle ends with their
  count, `· 3 conflicts`, summed over the links that touch it. The breadcrumb
  goes back up.
- **Links.** Between the nodes that hold the two ends of a declared constraint,
  or of an unconstrained data conflict: two systems whose access is not
  disjoint and that no constraint orders, so only registration order does.
  Every relation between one pair of nodes is one arrow: unlabelled for one
  constraint, labelled with the count for several, and labelled `data` when
  only conflicts join them. A `data` arrow is drawn only while one of its
  nodes, or the arrow itself, is selected; every constraint arrow is always
  drawn. `system_graph_inspect` with no argument lists every link, `data`
  ones included. A conflict the constraints order is not drawn; the
  inspector lists it. A system in two sets belongs to both set nodes, and a
  relation between two members of one set is drawn only in that set.
- **Inspector.** Nothing selected: the schedule's counts. A system: its full
  path, order, whether it runs at edit time, sets, tags, reads, writes and
  world access, then a line per constraint that orders it, `before` or `after`
  the other end, the end that declared it, and the set it applies through,
  then a line per data conflict, `constrained` or `unconstrained`. A set: its
  members and its constraints. A link: each relation it stands for.

The document's state is `SystemGraphDocument`: the levels opened, a
`GraphNavigation<SystemLevel>`, and the selection, a `GraphItem`. The panel and
the MCP tools change it through the same signals on the document:
`ShowSchedule`, `SelectGraphItem`, the canvas's `CanvasActivated`, and
`GraphGoTo`.

## MCP

A system is named `#<index>`, as `system_graph_inspect` prints it, or by its
full path, the last segment of it, or a tail of it, matching one system of the
schedule in view; a set by `#<index>` or its name. A name that matches several
is refused, listing them with their indices. Every tool is refused with
`open_tool kind=system-graph` while the tab is not open, and says that the
graph is still building while it is.

| Tool | Kind | Does |
|---|---|---|
| `system_graph_schedules` | read-only | One line per schedule: `Main · Update · 12 systems · 3 sets`. |
| `system_graph_inspect { system? \| set? }` | read-only | Without arguments the level in view: the breadcrumb, a line per node (`#4 report · my_game · order 4`, `set #0 Input · 2 systems`, with `· game only` and `· outside`), and a line per link (`set #0 Input → set #1 Physics · 1 constraint`, `#4 report → #5 audit · data`). With one, what the inspector shows for it. |
| `system_graph_show { schedule, world? }` | acting | Shows the schedule; an unknown name is refused with the list. |
| `system_graph_open { set }` | acting | Opens a set of the schedule in view and answers `Showing Main · Update › Physics.` |
| `system_graph_up` | acting | Goes back to the schedule and answers `Showing Main · Update.` |
| `system_graph_select { system \| set }` | acting | Selects and frames it, opening the first set of a system the level does not show, and answers `Selected #3 step in Main · Update › Physics.` |
