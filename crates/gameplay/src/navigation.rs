use concerto_ecs::{Changed, Query, Without};
use concerto_foundation::mirror::Mirror;
use concerto_motion_matching::DesiredMotion;
use concerto_navigation::NavSteering;

/// Copies each agent's changed `NavSteering` into its `DesiredMotion`, except on a [`Mirror`].
pub fn follow_nav_steering(
    mut agents: Query<(&NavSteering, &mut DesiredMotion), (Changed<NavSteering>, Without<Mirror>)>,
) {
    for (steering, mut desired) in agents.iter_mut() {
        desired.velocity = steering.velocity;
        desired.rotation = steering.facing;
    }
}
