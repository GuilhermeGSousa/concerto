use concerto_ecs::system::{
    description::ScheduleDescription,
    schedule::{CompiledSchedules, InternedScheduleLabel},
};

/// The schedules of every world of an [`App`](crate::App), as
/// [`App::describe_schedules`](crate::App::describe_schedules) returns them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppDescription {
    /// The main world, then the render world.
    pub worlds: Vec<WorldDescription>,
}

/// The schedules of one world of an [`AppDescription`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldDescription {
    /// The world's name: `"Main"` or `"Render"`.
    pub name: &'static str,
    /// The world's schedules that hold at least one system: those its frame runs, in the order
    /// it runs them, then the rest by name.
    pub schedules: Vec<NamedScheduleDescription>,
}

/// One schedule of a [`WorldDescription`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedScheduleDescription {
    /// The `Debug` text of the schedule's label.
    pub name: String,
    /// What the schedule holds.
    pub description: ScheduleDescription,
}

impl WorldDescription {
    pub(crate) fn new(
        name: &'static str,
        compiled: &CompiledSchedules,
        frame_order: &[InternedScheduleLabel],
    ) -> Self {
        let mut described: Vec<_> = compiled.descriptions().collect();
        described.sort_by_cached_key(|schedule| FrameRank {
            in_frame: frame_order
                .iter()
                .position(|label| *label == schedule.label)
                .unwrap_or(frame_order.len()),
            name: format!("{:?}", schedule.label),
        });
        Self {
            name,
            schedules: described
                .into_iter()
                .map(|schedule| NamedScheduleDescription {
                    name: format!("{:?}", schedule.label),
                    description: schedule.description.clone(),
                })
                .collect(),
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct FrameRank {
    in_frame: usize,
    name: String,
}
