use concerto_ecs::Component;

/// Marks an entity whose simulated state is written from outside this world, such as an entity
/// that copies one another machine simulates.
///
/// A system that simulates, by deciding or integrating state, leaves such an entity alone:
/// exclude it with `Without<Mirror>`. A system that only derives presentation from that state,
/// such as animation, still runs on it.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mirror;
