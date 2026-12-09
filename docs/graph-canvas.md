# The graph canvas

`concerto_ui::graph_canvas::GraphCanvas` is a component on a UI node, which
`GraphCanvasPlugin` turns into a canvas of boxes joined by links. The plugin
is not part of `UIPlugin`: an app that shows a canvas registers it, as the
editor does. The node's
owner sizes it and writes its `nodes`, `links`, `mode`, `placement`,
`selection`, `read_only` and `zooms`; the widget never writes them. Every gesture is a signal sent to the `GraphCanvas`
entity, and a canvas nobody answers changes nothing.

- A `CanvasNode::new(id, title)` is a box as wide as the theme's `graph_node_width`, 224 px in Nocturne, with its title on the
  first row. `with_subtitle` adds a muted second row, `with_input(label)` adds
  one input pin with its label, `with_output()` gives it an output pin,
  `with_badge` puts a short readout at the right of the title row, and
  `with_emphasis` outlines it: `CanvasEmphasis::Active` in the theme's `active`
  colour, which is not the accent a selection is drawn in, `Warning` in the
  warning colour. The `id` is a `CanvasNodeId`, a
  `u32` the owner chooses; links, the selection and the signals name a node by
  it. An owner may rewrite a badge and a subtitle on every frame: they change
  in place. Their text nodes carry `CanvasReadout`, which the editor reads so
  that under `--mcp` a change of either does not keep it busy. `with_opens()`
  draws a second outline behind the box, 4 px down and to the right, to show
  that activating the node opens something; the node is activated as any other
  is, and its owner decides what opens.
- A `CanvasLink::new(from, to)` runs out of `from` and into `to`. `with_slot`
  names the input pin of `to` it ends on, `with_label` writes a label beside
  it, and `with_emphasis` colours it as it does a node. A link
  whose `from` or `to` is no node's id is not drawn. A link is named by its
  index in `links`.
- `mode` is a `CanvasMode`. In `Flow` a node shows its pins, an input per row
  down its left side and the output at the right of its title row, and a link
  runs from an output pin to the input pin of its slot. In `Diagram` no pin is
  drawn, `inputs` and `output` are ignored, and a link is an arrow from box to
  box.
- `selection` is an `Option<CanvasTarget>`, `Node(id)` or `Link(index)`, drawn
  in the accent colour.

`GraphCanvas::new(mode)`, `with_node` and `with_link` build one. An owner
compares what it wants with what is shown and writes only when they differ.

`placement` is a `CanvasPlacement`, set with `with_placement`. `Auto`, the
default, puts every node where the mode's layout says, as described below, and
ignores positions. In `Manual` a node given `with_position(Vec2)` has its top
left corner there, in content space: logical pixels from the content's top
left, which is where the view starts. A node without a position sits where the
mode's layout would put it. Links run between the boxes as placed, by the
rules below. The canvas never writes a position, and no gesture moves a node:
the owner chooses the positions, its own or those `layout::layered` answers.

`with_read_only()` makes a canvas that only shows its graph. It sends
`CanvasSelected`, `CanvasActivated` and `CanvasMenuRequested` as any canvas
does, and never `CanvasConnected`, `CanvasLinkDropped` or `CanvasDeleted`: a
drag from a pin or a box starts nothing and draws no line, and Delete does
nothing on it. The gestures below that connect and delete are those of a
canvas that is not read-only.

- Pressing a node or a link sends `CanvasSelected { target: Some(..) }`; a
  click on empty space sends `target: None`. Pressing a pin selects nothing.
- A double click on a node, or Enter with a node selected, sends
  `CanvasActivated { node }`.
- In `Flow`, a drag from an output pin that ends on an input pin of another
  node sends `CanvasConnected { from, to, slot: Some(slot) }`. In `Diagram`, a
  drag from one box that ends on another sends it with `slot: None`. A line
  follows the pointer during the drag. A drag that ends on empty space sends
  `CanvasLinkDropped { from, at }`, `at` being the pointer's position in the
  window, and one that ends anywhere else, its own node included, sends
  nothing.
- Delete with something selected sends `CanvasDeleted { target }`.
- A right click sends `CanvasMenuRequested { at, on }`: `at` is the pointer's
  position in the window, and `on` is a `CanvasPart`, one of `Node(id)`,
  `Input { node, slot }`, `Output(id)`, `Link(index)` or `Empty`.

A pin is hit within 7 px of its centre and a link within 4 px of its line; a
pin wins over the node it sits on, and a node over a link behind it. Delete and
Enter are the actions `DeleteCanvasSelection` and `ActivateCanvasSelection`,
bound in `CanvasContext`, which is pushed while the pointer is over a canvas or
one has keyboard focus. They go to the canvas under the pointer, or else the
focused one. The system that pushes and pops the context runs in
`CanvasSet::Context` in `LateUpdate`; an app with key contexts of its own
orders the set after the systems that push them, so that the canvas wins their
keys. While the `CanvasInputBlocked` resource holds `true` the context is not
active and no canvas gets the keys, which is for an app to set while something
modal is open. The editor orders the set after `EditorContextSet` and blocks
the keys while the unsaved-changes prompt or the import dialog is open.

The widget owns the view. A drag with the middle button or the mouse wheel over
the canvas pans it, without limit; Shift turns the wheel sideways. Sending
`FrameCanvasNode { node }` to the canvas scrolls that node into view, 24 px
inside the edge, and sending `FrameCanvasGraph` shows the whole graph, centred
along an axis it fits and from its start along one it does not; both wait until
the canvas has been laid out.

Behind the content the canvas draws a faint grid that pans and zooms with it:
minor lines 16 px of content apart and a stronger line every eighth. Zoomed
out until the minor lines would crowd, they fade and the stronger lines take
their place.

A canvas does not zoom unless it is built `with_zoom()`. One that is has a
zoom the widget owns, one of the steps 0.25, 0.5, 0.75, 1, 1.5 and 2, starting
at 1. Ctrl with the wheel over it steps the zoom, one step for each line of
the wheel, in when the wheel turns up and out when it turns down, and keeps
what is under the pointer there; on a canvas that does not zoom, Ctrl with the
wheel pans as the wheel alone does. `FrameCanvasGraph` on a zooming canvas
first picks the largest step, at most 1, at which the whole graph fits the
view, or 0.25 when it fits at none, and then centres it as above. The UI has
no scale transform, so a step redraws the canvas: boxes, pins, text and
arrowheads are built at the zoomed size, while a border and a link's line
keep their width. Below 0.5 a node shows its title only, without its badge,
subtitle or pin labels. Positions, `layout` and `part_at` stay in unzoomed
content space at every step: the pointer is converted through the view before
the hit test, so a pin is hit within 7 px and a link within 4 px of content
space, which is half as many on screen at 0.5.

Where things sit is
`graph_canvas::layout::layout(nodes, links, mode, placement)`, a pure
function that returns a `CanvasLayout`: a `NodeBox` per node with its
rectangle and pin centres, a `LinkRoute` per link, and the content's size.
`CanvasLayout::part_at(point)` is the hit test.

- `Flow`: a node that is no link's `from` is a root, and each root is a tree
  growing leftward from it: a node's inputs are one column to its left,
  stacked top to bottom by `slot`, each with its own subtree, and the node is
  centred on them. Roots stack top to bottom in node order, with the deepest
  tree's leaves in the first column. A node a link would place twice, as a
  loop does, stays where it was first placed.
- `Diagram`: a node's column is its distance from the first node along links,
  in the direction they point. Nodes stack in node order within a column, and
  those no path reaches share a last column.

`graph_canvas::layout::layered(nodes, links, mode)` is a third arrangement,
for an owner to use with `Manual`: a pure function that returns a
`NodePlacement { node, position }` per node, in node order, each `position`
being what `with_position` takes. A node's column is the length of the longest
path of links that reaches it from a node no link runs into, so every link
runs left to right; the link that closes a cycle, and a link from a node to
itself, count for no column. Within a column the nodes are ordered by the
median row of their neighbours in the other columns, which keeps links from
crossing, and stack top to bottom. `mode` gives the node heights and the space
between columns, 72 px in `Flow` and 200 px in `Diagram`. It is not a
`CanvasMode`: the canvas does not call it.

A link is a curve, a `UICurve` drawn by a `UIMaterial` of shape
`UIShape::Curve`: `LinkRoute::curve`. It leaves and arrives horizontally, its
handles half the horizontal distance between its ends long, at least 40 px and
at most 160. In `Flow` it runs from the output pin to the input pin, and one
running back to an earlier pin has handles at least 80 px long, so it loops
out and round. In `Diagram` it ends in an arrowhead 10 px long, drawn by the
curve along its last tangent, and which sides of the boxes it joins depends on
where the boxes are:

- forward, when the start's box ends left of where the end's begins: out of
  the right side, into the left;
- backward, when the end's box ends left of where the start's begins: out of
  the left side, into the right, with handles at least 80 px long;
- beside, when the boxes overlap across, as in one column, or for a node to
  itself: out of the right side and back into the right side, with 60 px
  handles.

The ends on one side of a box are spread down it: the `k` ends there sit at
`i + 1` over `k + 1` of its height, ordered by the centre height of the box at
each link's other end, then by link index, a link to itself leaving above
where it comes back. Links leaving a box toward boxes above and below so do
not cross at it, and two links between one pair never share an end. A link
spanning several columns is one curve and passes behind the boxes between.
Columns of a diagram are 200 px apart, which leaves room for the labels: a
link's label is centred over the middle of its curve.

While a node is hovered or selected, the links that touch it, at either end,
are drawn in the theme's `text` colour, and every other link and its label at
30% of its alpha. A selected link keeps the accent and an emphasised one its
colour. With nothing hovered or selected every link is drawn in `text_muted`.
The canvas finds the hovered node itself, a pin counting as its node; the
owner only sets `selection`, so an agent that selects a node sees its links
stand out too.

The boxes are rebuilt only when the layout could change: the mode, the
placement, a node's id, title, pins, having a subtitle or `with_opens`, its
position in `Manual`, or a link's ends, slot or label, and when the zoom
steps. A
changed selection, emphasis, badge or subtitle text, or hovered node, is
written to the nodes that are there.

## Navigation

A graph whose nodes open into other graphs, such as a state machine or a
system set, is shown one level at a time. `graph_canvas::navigation` holds the
two small pieces every such owner needs; the owner decides what a level is and
what opening one means.

`GraphNavigation<L>` is the stack of levels, a plain value the owner keeps in
its own document component. `new(root)` holds the root alone. `open(level)`
always pushes, even a level equal to one already in the stack: an owner that
refuses such a level, or goes back to it instead, checks `levels()` first.
`up()` drops the level in view and answers `false` at the root, which stays.
`depth()` is the index of the level in view in `levels()`, the root being at 0,
and `current()` is that level. `go_to(depth)` goes back to the level at
`depth`; a depth at or below the one in view changes nothing. It keeps no
selection and no view: an owner clears or keeps its selection and frames its
canvas itself. An owner whose document can be empty holds an
`Option<GraphNavigation<L>>`.

`GraphBreadcrumb { owner, labels }` is a component on a UI row, kept by
`GraphBreadcrumbPlugin`, which `EditorPlugin` registers. `GraphBreadcrumb::new(owner)` starts with no
labels. The row shows the labels in order, separated by `›`: the last, the
level in view, as plain text, and each one above it as a button whose click
sends `GraphGoTo { depth }` to `owner`, `depth` being the label's index. The
owner writes `labels` only when they differ, and the row is
rebuilt when they change. It answers `GraphGoTo` with a listener on `owner`,
through its own edit path, so that going back by the breadcrumb does what going
back by any other way does. The animation graph tab answers it with
`GraphEdit::Up(depth() - depth)`.
