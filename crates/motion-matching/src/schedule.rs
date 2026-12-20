use concerto_foundation::math::spring_damper::angular_velocity;
use glam::{Quat, Vec3};

use crate::simulation::TrajectorySample;

/// What a [`SearchSchedule`] times its searches by, built by a node from its own fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchSettings {
    /// The time between searches, in seconds; also the least time between two forced searches.
    pub search_period: f32,
    /// The change of the desired velocity, in metres per second squared, whose settling forces a
    /// search: one runs when it falls below this after being at or above it.
    pub velocity_change_threshold: f32,
    /// The angular speed of the desired facing, in radians per second, whose settling forces a
    /// search, as [`Self::velocity_change_threshold`] does.
    pub rotation_change_threshold: f32,
}

/// When a motion matching node searches: a timer, and a search forced once a change of the
/// trajectory settles.
///
/// It only says that a search is due. The node decides what a due search does, and whether one
/// runs at all, so a search dropped by the node still restarts the timer and spends the
/// forced-search cooldown.
///
/// Each update a node calls [`tick`](Self::tick) once, then [`forced`](Self::forced) when it has
/// a trajectory, then [`timer_due`](Self::timer_due). All three run on the frame's delta, in real
/// time, whatever rate the node plays at.
#[derive(Clone, Debug)]
pub struct SearchSchedule {
    pub(crate) search_timer: f32,
    pub(crate) forced_search_timer: f32,
    desired_velocity: Vec3,
    desired_rotation: Quat,
    velocity_change: f32,
    rotation_change: f32,
}

impl SearchSchedule {
    /// A schedule whose first timed search is due `search_period` seconds from now.
    pub fn new(search_period: f32) -> Self {
        Self {
            search_timer: search_period,
            forced_search_timer: 0.0,
            desired_velocity: Vec3::ZERO,
            desired_rotation: Quat::IDENTITY,
            velocity_change: 0.0,
            rotation_change: 0.0,
        }
    }

    /// Makes a timed search due at once, ends the forced-search cooldown and forgets the change
    /// being tracked, for a node that starts playing from a new place.
    ///
    /// The velocity and facing last seen are kept, so the next [`forced`](Self::forced) measures
    /// its change from them.
    pub fn restart(&mut self) {
        self.search_timer = 0.0;
        self.forced_search_timer = 0.0;
        self.velocity_change = 0.0;
        self.rotation_change = 0.0;
    }

    /// Runs the search timer and the forced-search cooldown down by `dt` seconds.
    pub fn tick(&mut self, dt: f32) {
        self.search_timer -= dt;
        self.forced_search_timer -= dt;
    }

    /// Whether the search timer has run out, restarting it at `search_period` when it has.
    pub fn timer_due(&mut self, settings: &SearchSettings) -> bool {
        let due = self.search_timer <= 0.0;
        if due {
            self.search_timer = settings.search_period;
        }
        due
    }

    /// Whether a change of the trajectory has just settled, which forces a search.
    ///
    /// `first` is the first sample of the published trajectory and `dt` the frame's delta, in
    /// seconds. The change of its velocity per second, and the angular speed of its facing, are
    /// measured against the sample of the previous call; with a `dt` of 0 the previous measure
    /// stands. A search is forced when either was at or above its threshold on the previous call
    /// and is below it now, unless one was forced less than `search_period` ago. Forcing one
    /// starts that cooldown.
    pub fn forced(&mut self, settings: &SearchSettings, first: &TrajectorySample, dt: f32) -> bool {
        let (velocity_change, rotation_change) = if dt > 0.0 {
            (
                (first.velocity - self.desired_velocity).length() / dt,
                angular_velocity(first.rotation, self.desired_rotation, dt).length(),
            )
        } else {
            (self.velocity_change, self.rotation_change)
        };
        let fired = self.forced_search_timer <= 0.0
            && ((self.velocity_change >= settings.velocity_change_threshold
                && velocity_change < settings.velocity_change_threshold)
                || (self.rotation_change >= settings.rotation_change_threshold
                    && rotation_change < settings.rotation_change_threshold));
        if fired {
            self.forced_search_timer = settings.search_period;
        }
        self.velocity_change = velocity_change;
        self.rotation_change = rotation_change;
        self.desired_velocity = first.velocity;
        self.desired_rotation = first.rotation;
        fired
    }
}
