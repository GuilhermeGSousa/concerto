use concerto_app::{AppDescription, NamedScheduleDescription, WorldDescription};
use concerto_ecs::system::description::{
    ConstraintDescription, ConstraintSide, ScheduleDescription, ScheduleTarget,
};
use concerto_ui::graph_canvas::{
    CanvasEmphasis, CanvasLink, CanvasMode, CanvasNode, CanvasNodeId, CanvasPlacement,
    CanvasTarget, GraphCanvas, layout::layered,
};

/// A level of the system graph: a schedule of one world, or one of its sets opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemLevel {
    /// The world, as an index into [`AppDescription::worlds`].
    pub world: usize,
    /// The schedule, as an index into that world's [`WorldDescription::schedules`].
    pub schedule: usize,
    /// The set opened, as an index into the schedule's sets, or `None` for the schedule itself.
    pub set: Option<usize>,
}

/// What the system graph can have selected: a node, by the system or set it stands for, or the
/// link between two nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphItem {
    /// A system or a set.
    Node(ScheduleTarget),
    /// The link from one node to another, standing for every relation drawn between them.
    Link {
        /// The node the link leaves.
        from: ScheduleTarget,
        /// The node the link enters.
        to: ScheduleTarget,
    },
}

impl SystemLevel {
    /// The level showing the schedule at `schedule` of the world at `world`.
    pub fn schedule(world: usize, schedule: usize) -> Self {
        Self {
            world,
            schedule,
            set: None,
        }
    }

    pub(crate) fn opened(self, set: usize) -> Self {
        Self {
            set: Some(set),
            ..self
        }
    }

    pub(crate) fn root(self) -> Self {
        Self { set: None, ..self }
    }

    pub(crate) fn find(self, app: &AppDescription) -> Option<ShownSchedule<'_>> {
        let world = app.worlds.get(self.world)?;
        let schedule = world.schedules.get(self.schedule)?;
        Some(ShownSchedule { world, schedule })
    }

    pub(crate) fn first(app: &AppDescription) -> Option<Self> {
        let update = app.worlds.first().and_then(|world| {
            world
                .schedules
                .iter()
                .position(|schedule| schedule.name == "Update")
        });
        if let Some(schedule) = update {
            return Some(Self::schedule(0, schedule));
        }
        app.worlds
            .iter()
            .position(|world| !world.schedules.is_empty())
            .map(|world| Self::schedule(world, 0))
    }
}

pub(crate) struct ShownSchedule<'a> {
    pub(crate) world: &'a WorldDescription,
    pub(crate) schedule: &'a NamedScheduleDescription,
}

pub(crate) struct SystemName<'a> {
    pub(crate) module: &'a str,
    pub(crate) short: &'a str,
}

impl<'a> SystemName<'a> {
    pub(crate) fn of(name: &'a str) -> Self {
        let mut depth = 0usize;
        let mut split = None;
        let bytes = name.as_bytes();
        for (index, byte) in bytes.iter().enumerate() {
            match byte {
                b'<' => depth += 1,
                b'>' => depth = depth.saturating_sub(1),
                b':' if depth == 0 && bytes.get(index + 1) == Some(&b':') => split = Some(index),
                _ => {}
            }
        }
        match split {
            Some(index) => Self {
                module: &name[..index],
                short: &name[index + 2..],
            },
            None => Self {
                module: "",
                short: name,
            },
        }
    }
}

pub(crate) struct ShownNode {
    pub(crate) target: ScheduleTarget,
    pub(crate) context: bool,
    pub(crate) conflicts: usize,
}

impl ShownNode {
    fn note_conflicts(&self, subtitle: &mut String) {
        if self.conflicts > 0 {
            subtitle.push_str(" · ");
            subtitle.push_str(&count(self.conflicts, "conflict"));
        }
    }

    pub(crate) fn canvas_id(&self) -> CanvasNodeId {
        match self.target {
            ScheduleTarget::System(index) => CanvasNodeId(index as u32 * 2),
            ScheduleTarget::Set(index) => CanvasNodeId(index as u32 * 2 + 1),
        }
    }
}

pub(crate) struct ShownLink {
    pub(crate) from: ScheduleTarget,
    pub(crate) to: ScheduleTarget,
    pub(crate) constraints: Vec<usize>,
    pub(crate) conflicts: Vec<usize>,
}

pub(crate) struct LevelView {
    pub(crate) nodes: Vec<ShownNode>,
    pub(crate) links: Vec<ShownLink>,
}

enum Relation {
    Constraint(usize),
    Conflict(usize),
}

impl<'a> ShownSchedule<'a> {
    pub(crate) fn description(&self) -> &'a ScheduleDescription {
        &self.schedule.description
    }

    pub(crate) fn title(&self) -> String {
        format!("{} · {}", self.world.name, self.schedule.name)
    }

    pub(crate) fn breadcrumb(&self, level: SystemLevel) -> Vec<String> {
        let mut labels = vec![self.title()];
        if let Some(set) = level.set.and_then(|set| self.description().sets.get(set)) {
            labels.push(set.name.clone());
        }
        labels
    }

    pub(crate) fn summary(&self) -> String {
        let description = self.description();
        format!(
            "{} · {} · {} · {}",
            self.world.name,
            self.schedule.name,
            count(description.systems.len(), "system"),
            count(description.sets.len(), "set")
        )
    }

    pub(crate) fn label(&self, target: ScheduleTarget) -> String {
        let description = self.description();
        match target {
            ScheduleTarget::System(index) => match description.systems.get(index) {
                Some(system) => format!("#{index} {}", SystemName::of(system.name).short),
                None => format!("#{index}"),
            },
            ScheduleTarget::Set(index) => match description.sets.get(index) {
                Some(set) => format!("set #{index} {}", set.name),
                None => format!("set #{index}"),
            },
        }
    }

    fn holders(&self, target: ScheduleTarget) -> Vec<ScheduleTarget> {
        match target {
            ScheduleTarget::System(index) => {
                let sets = self
                    .description()
                    .systems
                    .get(index)
                    .map_or(&[][..], |system| system.sets.as_slice());
                if sets.is_empty() {
                    vec![target]
                } else {
                    sets.iter().copied().map(ScheduleTarget::Set).collect()
                }
            }
            ScheduleTarget::Set(_) => vec![target],
        }
    }

    fn members(&self, set: usize) -> &'a [usize] {
        self.description()
            .sets
            .get(set)
            .map_or(&[], |set| set.members.as_slice())
    }

    fn holders_in(&self, target: ScheduleTarget, open: usize) -> Vec<ScheduleTarget> {
        match target {
            ScheduleTarget::System(index) if self.members(open).contains(&index) => vec![target],
            ScheduleTarget::Set(index) if index == open => self
                .members(open)
                .iter()
                .copied()
                .map(ScheduleTarget::System)
                .collect(),
            _ => self.holders(target),
        }
    }

    fn touches(&self, target: ScheduleTarget, open: usize) -> bool {
        match target {
            ScheduleTarget::System(index) => self.members(open).contains(&index),
            ScheduleTarget::Set(index) => index == open,
        }
    }

    fn relations(&self) -> Vec<Relation> {
        let description = self.description();
        let constraints = (0..description.constraints.len()).map(Relation::Constraint);
        let conflicts = description
            .conflicts
            .iter()
            .enumerate()
            .filter(|(_, conflict)| !conflict.constrained)
            .map(|(index, _)| Relation::Conflict(index));
        constraints.chain(conflicts).collect()
    }

    fn ends(&self, relation: &Relation) -> [ScheduleTarget; 2] {
        let description = self.description();
        match *relation {
            Relation::Constraint(index) => {
                let constraint = &description.constraints[index];
                [constraint.earlier, constraint.later]
            }
            Relation::Conflict(index) => {
                let conflict = &description.conflicts[index];
                [
                    ScheduleTarget::System(conflict.earlier),
                    ScheduleTarget::System(conflict.later),
                ]
            }
        }
    }

    pub(crate) fn level(&self, set: Option<usize>) -> LevelView {
        let description = self.description();
        let mut view = LevelView {
            nodes: Vec::new(),
            links: Vec::new(),
        };
        match set {
            None => {
                view.nodes
                    .extend((0..description.sets.len()).map(|set| ShownNode {
                        target: ScheduleTarget::Set(set),
                        context: false,
                        conflicts: 0,
                    }));
                view.nodes.extend(
                    description
                        .systems
                        .iter()
                        .enumerate()
                        .filter(|(_, system)| system.sets.is_empty())
                        .map(|(index, _)| ShownNode {
                            target: ScheduleTarget::System(index),
                            context: false,
                            conflicts: 0,
                        }),
                );
            }
            Some(open) => view
                .nodes
                .extend(self.members(open).iter().map(|member| ShownNode {
                    target: ScheduleTarget::System(*member),
                    context: false,
                    conflicts: 0,
                })),
        }
        for relation in self.relations() {
            let [earlier, later] = self.ends(&relation);
            let (from, to) = match set {
                None => (self.holders(earlier), self.holders(later)),
                Some(open) => {
                    if !self.touches(earlier, open) && !self.touches(later, open) {
                        continue;
                    }
                    (self.holders_in(earlier, open), self.holders_in(later, open))
                }
            };
            if set.is_none() && from.iter().any(|holder| to.contains(holder)) {
                continue;
            }
            for from in &from {
                for to in &to {
                    if from != to {
                        view.add(*from, *to, &relation);
                    }
                }
            }
        }
        view.count_conflicts();
        view
    }

    pub(crate) fn canvas(
        &self,
        set: Option<usize>,
        view: &LevelView,
        node_width: f32,
    ) -> GraphCanvas {
        let description = self.description();
        let mut canvas = GraphCanvas::new(CanvasMode::Diagram)
            .with_read_only()
            .with_zoom()
            .with_placement(CanvasPlacement::Manual);
        for node in &view.nodes {
            let shown = match node.target {
                ScheduleTarget::System(index) => {
                    let system = &description.systems[index];
                    let name = SystemName::of(system.name);
                    let mut subtitle = if system.admitted {
                        name.module.to_owned()
                    } else {
                        format!("{} · game only", name.module)
                    };
                    node.note_conflicts(&mut subtitle);
                    CanvasNode::new(node.canvas_id(), name.short)
                        .with_subtitle(subtitle)
                        .with_badge(system.position.to_string())
                }
                ScheduleTarget::Set(index) => {
                    let shown = &description.sets[index];
                    let mut subtitle = "set".to_owned();
                    node.note_conflicts(&mut subtitle);
                    let node = CanvasNode::new(node.canvas_id(), shown.name.as_str())
                        .with_subtitle(subtitle)
                        .with_badge(shown.members.len().to_string());
                    if set.is_none() {
                        node.with_opens()
                    } else {
                        node
                    }
                }
            };
            let shown = if node.context {
                let mut subtitle = "outside this set".to_owned();
                node.note_conflicts(&mut subtitle);
                CanvasNode {
                    subtitle: Some(subtitle),
                    badge: None,
                    opens: false,
                    ..shown
                }
            } else {
                shown
            };
            canvas.nodes.push(if node.conflicts > 0 {
                shown.with_emphasis(CanvasEmphasis::Warning)
            } else {
                shown
            });
        }
        let mut ordering = Vec::new();
        for link in &view.links {
            let (Some(from), Some(to)) = (view.node(link.from), view.node(link.to)) else {
                continue;
            };
            let shown = CanvasLink::new(from.canvas_id(), to.canvas_id());
            let shown = match link.constraints.len() {
                0 => shown.with_label("data"),
                1 => shown,
                many => shown.with_label(many.to_string()),
            };
            if link.ordered() {
                ordering.push(shown.clone());
            }
            canvas.links.push(shown);
        }
        let placed = layered(&canvas.nodes, &ordering, CanvasMode::Diagram, node_width);
        for (node, placement) in canvas.nodes.iter_mut().zip(placed) {
            node.position = Some(placement.position);
        }
        canvas
    }

    fn constraint_line(&self, constraint: &ConstraintDescription, near: ScheduleTarget) -> String {
        let declared = declarer(constraint);
        let (word, other, own) = if self.covers(constraint.earlier, near) {
            ("before", constraint.later, constraint.earlier)
        } else {
            ("after", constraint.earlier, constraint.later)
        };
        let mut line = format!(
            "{word}: {} · declared on {}",
            self.label(other),
            self.label(declared)
        );
        if own != near {
            line.push_str(&format!(" · through {}", self.label(own)));
        }
        line
    }

    fn covers(&self, end: ScheduleTarget, target: ScheduleTarget) -> bool {
        match (end, target) {
            (ScheduleTarget::Set(set), ScheduleTarget::System(system)) => {
                self.members(set).contains(&system)
            }
            _ => end == target,
        }
    }

    pub(crate) fn inspect(&self, item: GraphItem, set: Option<usize>) -> Vec<String> {
        match item {
            GraphItem::Node(ScheduleTarget::System(index)) => self.inspect_system(index),
            GraphItem::Node(ScheduleTarget::Set(index)) => self.inspect_set(index),
            GraphItem::Link { from, to } => self.inspect_link(from, to, set),
        }
    }

    fn inspect_system(&self, index: usize) -> Vec<String> {
        let description = self.description();
        let Some(system) = description.systems.get(index) else {
            return Vec::new();
        };
        let target = ScheduleTarget::System(index);
        let names = |names: &[&str]| {
            if names.is_empty() {
                "none".to_owned()
            } else {
                names.join(", ")
            }
        };
        let sets: Vec<&str> = system
            .sets
            .iter()
            .filter_map(|set| description.sets.get(*set))
            .map(|set| set.name.as_str())
            .collect();
        let tags: Vec<&str> = system.tags.iter().map(String::as_str).collect();
        let world = match (system.access.reads_world, system.access.writes_world) {
            (_, true) => "writes the world",
            (true, false) => "reads the world",
            (false, false) => "none",
        };
        let mut lines = vec![
            self.label(target),
            format!("name: {}", system.name),
            format!("order: {}", system.position),
            format!(
                "runs at edit time: {}",
                if system.admitted { "yes" } else { "no" }
            ),
            format!("sets: {}", names(&sets)),
            format!("tags: {}", names(&tags)),
            format!("reads: {}", names(&system.access.reads)),
            format!("writes: {}", names(&system.access.writes)),
            format!("world: {world}"),
        ];
        for constraint in &description.constraints {
            if self.covers(constraint.earlier, target) || self.covers(constraint.later, target) {
                lines.push(self.constraint_line(constraint, target));
            }
        }
        for conflict in &description.conflicts {
            let (word, other) = if conflict.earlier == index {
                ("before", conflict.later)
            } else if conflict.later == index {
                ("after", conflict.earlier)
            } else {
                continue;
            };
            let ordered = if conflict.constrained {
                "constrained"
            } else {
                "unconstrained"
            };
            lines.push(format!(
                "data: {word} {} · {ordered}",
                self.label(ScheduleTarget::System(other))
            ));
        }
        lines
    }

    fn inspect_set(&self, index: usize) -> Vec<String> {
        let description = self.description();
        if index >= description.sets.len() {
            return Vec::new();
        }
        let target = ScheduleTarget::Set(index);
        let members: Vec<String> = self
            .members(index)
            .iter()
            .map(|member| self.label(ScheduleTarget::System(*member)))
            .collect();
        let mut lines = vec![
            self.label(target),
            format!("members: {}", members.join(", ")),
        ];
        for constraint in &description.constraints {
            if constraint.earlier == target || constraint.later == target {
                lines.push(self.constraint_line(constraint, target));
            }
        }
        lines
    }

    fn inspect_link(
        &self,
        from: ScheduleTarget,
        to: ScheduleTarget,
        set: Option<usize>,
    ) -> Vec<String> {
        let description = self.description();
        let mut lines = vec![format!("{} → {}", self.label(from), self.label(to))];
        let view = self.level(set);
        let Some(link) = view.link(from, to) else {
            return lines;
        };
        for index in &link.constraints {
            let constraint = &description.constraints[*index];
            let declared = declarer(constraint);
            lines.push(format!(
                "constraint: {} before {} · declared on {}",
                self.label(constraint.earlier),
                self.label(constraint.later),
                self.label(declared)
            ));
        }
        for index in &link.conflicts {
            let conflict = &description.conflicts[*index];
            lines.push(format!(
                "data: {} then {} · unconstrained",
                self.label(ScheduleTarget::System(conflict.earlier)),
                self.label(ScheduleTarget::System(conflict.later))
            ));
        }
        lines
    }

    pub(crate) fn node_line(&self, node: &ShownNode) -> String {
        let description = self.description();
        let mut line = match node.target {
            ScheduleTarget::System(index) => {
                let system = &description.systems[index];
                let mut line = format!(
                    "{} · {} · order {}",
                    self.label(node.target),
                    SystemName::of(system.name).module,
                    system.position
                );
                if !system.admitted {
                    line.push_str(" · game only");
                }
                line
            }
            ScheduleTarget::Set(index) => format!(
                "{} · {}",
                self.label(node.target),
                count(self.members(index).len(), "system")
            ),
        };
        if node.context {
            line.push_str(" · outside");
        }
        line
    }

    pub(crate) fn link_line(&self, link: &ShownLink) -> String {
        let what = match link.constraints.len() {
            0 => "data".to_owned(),
            many => count(many, "constraint"),
        };
        format!(
            "{} → {} · {what}",
            self.label(link.from),
            self.label(link.to)
        )
    }
}

impl ShownLink {
    fn ordered(&self) -> bool {
        !self.constraints.is_empty()
    }

    fn touches(&self, target: ScheduleTarget) -> bool {
        self.from == target || self.to == target
    }

    fn drawn_for(&self, selection: Option<GraphItem>) -> bool {
        match selection {
            _ if self.ordered() => true,
            Some(GraphItem::Node(target)) => self.touches(target),
            Some(GraphItem::Link { from, to }) => self.from == from && self.to == to,
            None => false,
        }
    }
}

impl LevelView {
    fn count_conflicts(&mut self) {
        for node in &mut self.nodes {
            node.conflicts = self
                .links
                .iter()
                .filter(|link| link.touches(node.target))
                .map(|link| link.conflicts.len())
                .sum();
        }
    }

    pub(crate) fn focused(mut self, selection: Option<GraphItem>) -> Self {
        self.links.retain(|link| link.drawn_for(selection));
        self
    }

    fn add(&mut self, from: ScheduleTarget, to: ScheduleTarget, relation: &Relation) {
        for end in [from, to] {
            if self.node(end).is_none() {
                self.nodes.push(ShownNode {
                    target: end,
                    context: true,
                    conflicts: 0,
                });
            }
        }
        let index = match self
            .links
            .iter()
            .position(|link| link.from == from && link.to == to)
        {
            Some(index) => index,
            None => {
                self.links.push(ShownLink {
                    from,
                    to,
                    constraints: Vec::new(),
                    conflicts: Vec::new(),
                });
                self.links.len() - 1
            }
        };
        match *relation {
            Relation::Constraint(constraint) => self.links[index].constraints.push(constraint),
            Relation::Conflict(conflict) => self.links[index].conflicts.push(conflict),
        }
    }

    pub(crate) fn node(&self, target: ScheduleTarget) -> Option<&ShownNode> {
        self.nodes.iter().find(|node| node.target == target)
    }

    pub(crate) fn node_at(&self, id: CanvasNodeId) -> Option<&ShownNode> {
        self.nodes.iter().find(|node| node.canvas_id() == id)
    }

    pub(crate) fn link(&self, from: ScheduleTarget, to: ScheduleTarget) -> Option<&ShownLink> {
        self.links
            .iter()
            .find(|link| link.from == from && link.to == to)
    }

    pub(crate) fn shows(&self, item: GraphItem) -> bool {
        match item {
            GraphItem::Node(target) => self.node(target).is_some(),
            GraphItem::Link { from, to } => self.link(from, to).is_some(),
        }
    }

    pub(crate) fn canvas_target(&self, item: GraphItem) -> Option<CanvasTarget> {
        match item {
            GraphItem::Node(target) => self
                .node(target)
                .map(|node| CanvasTarget::Node(node.canvas_id())),
            GraphItem::Link { from, to } => self
                .links
                .iter()
                .position(|link| link.from == from && link.to == to)
                .map(CanvasTarget::Link),
        }
    }

    pub(crate) fn item_at(&self, target: CanvasTarget) -> Option<GraphItem> {
        match target {
            CanvasTarget::Node(id) => self.node_at(id).map(|node| GraphItem::Node(node.target)),
            CanvasTarget::Link(index) => self.links.get(index).map(|link| GraphItem::Link {
                from: link.from,
                to: link.to,
            }),
        }
    }
}

fn declarer(constraint: &ConstraintDescription) -> ScheduleTarget {
    match constraint.declared_on {
        ConstraintSide::Earlier => constraint.earlier,
        ConstraintSide::Later => constraint.later,
    }
}

fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}
