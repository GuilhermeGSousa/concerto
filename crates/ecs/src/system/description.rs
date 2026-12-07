use crate::system::schedule::InternedScheduleLabel;

/// What a compiled schedule holds: its systems, its sets, the constraints declared between them
/// and the pairs of systems whose data access conflicts.
///
/// It is a snapshot taken when the schedule compiles and never changes afterwards. Sync points
/// are left out. Read it from [`CompiledSchedule::description`](crate::system::schedule::CompiledSchedule::description).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScheduleDescription {
    /// The systems in registration order; an index into this names a system everywhere else in
    /// the description.
    pub systems: Vec<SystemDescription>,
    /// The sets that have at least one member, in the order their first member was registered.
    pub sets: Vec<SetDescription>,
    /// The ordering constraints as they were declared, before any is merged or reduced.
    pub constraints: Vec<ConstraintDescription>,
    /// Every pair of systems whose data access is not disjoint.
    pub conflicts: Vec<ConflictDescription>,
}

/// One system of a [`ScheduleDescription`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemDescription {
    /// The system's name, as [`System::name`](crate::System::name) returns it.
    pub name: &'static str,
    /// The sets the system is in, as indices into [`ScheduleDescription::sets`].
    pub sets: Vec<usize>,
    /// The `Debug` text of each tag the system carries.
    pub tags: Vec<String>,
    /// What the system reads and writes.
    ///
    /// It is empty for a system that was replaced by a stand-in, which is every system that is
    /// not [`admitted`](SystemDescription::admitted) unless the schedule was compiled with
    /// [`Schedule::compile_described`](crate::Schedule::compile_described).
    pub access: AccessDescription,
    /// Whether the [`TagFilter`](crate::TagFilter) given to compile admits the system.
    pub admitted: bool,
    /// The system's rank among the described systems in the order compile resolved.
    ///
    /// It is one valid order, not the order a multi-threaded run takes.
    pub position: usize,
}

/// What a system reads and writes, by type name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccessDescription {
    /// The type names of the components and resources the system reads, sorted.
    pub reads: Vec<&'static str>,
    /// The type names of the components and resources the system writes, sorted.
    pub writes: Vec<&'static str>,
    /// Whether the system reads the whole world or every component, which records no name.
    ///
    /// It is true for a system that takes the world exclusively too.
    pub reads_world: bool,
    /// Whether the system takes the world exclusively.
    pub writes_world: bool,
}

/// One set of a [`ScheduleDescription`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetDescription {
    /// The set's `Debug` text.
    pub name: String,
    /// The systems in the set, as indices into [`ScheduleDescription::systems`], in
    /// registration order.
    pub members: Vec<usize>,
}

/// One end of a [`ConstraintDescription`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScheduleTarget {
    /// The system at this index of [`ScheduleDescription::systems`].
    System(usize),
    /// Every member of the set at this index of [`ScheduleDescription::sets`].
    Set(usize),
}

/// Which end of a [`ConstraintDescription`] declared it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConstraintSide {
    /// The earlier end declared it, with `.before(..)`.
    Earlier,
    /// The later end declared it, with `.after(..)` or as a later entry of a `.chain()`.
    Later,
}

/// One declared ordering constraint: `earlier` runs before `later`.
///
/// Constraints are recorded as the configs hold them. A `.chain()` and a constraint on a tuple
/// give one entry per system or set they apply to, and a system target registered several times
/// gives one entry per copy. A constraint whose target is not in the schedule, or is a set with
/// no member, is left out, as is every constraint a set with no member declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConstraintDescription {
    /// The end that runs first.
    pub earlier: ScheduleTarget,
    /// The end that runs second.
    pub later: ScheduleTarget,
    /// The end the constraint was written on.
    pub declared_on: ConstraintSide,
}

/// Two systems whose data access is not disjoint, so they never run at the same time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConflictDescription {
    /// The system that runs first, as an index into [`ScheduleDescription::systems`].
    pub earlier: usize,
    /// The system that runs second, as an index into [`ScheduleDescription::systems`].
    pub later: usize,
    /// Whether the declared constraints alone order the pair.
    ///
    /// When false only registration order decides, and the earlier system's commands are not
    /// applied before the later one runs.
    pub constrained: bool,
}

/// One entry of [`CompiledSchedules::descriptions`](crate::system::schedule::CompiledSchedules::descriptions):
/// a schedule's label and its description.
#[derive(Clone, Copy, Debug)]
pub struct DescribedSchedule<'a> {
    /// The label the schedule is stored under.
    pub label: InternedScheduleLabel,
    /// What the schedule holds.
    pub description: &'a ScheduleDescription,
}
