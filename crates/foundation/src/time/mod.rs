use std::time::Duration;

use concerto_ecs::resource::Resource;

mod frame_stats;
mod instant;

pub use frame_stats::FrameStats;
pub use instant::Instant;

/// The frame clock: the time elapsed over the last frame, scaled and unscaled, and the accumulator
/// for fixed steps.
///
/// The fixed step is [`Time::fixed_delta_time`] long, and one frame's delta never exceeds 250 ms.
/// A clock given a frame delta with [`Time::set_frame_delta`] ignores the wall clock, which is how
/// a host advances a paused game one step at a time.
#[derive(Resource)]
pub struct Time {
    last_update: Instant,
    delta: Duration,
    real_delta: Duration,
    time_scale: f32,
    fixed_overstep: Duration,
    accumulated_fixed_time: Duration,
    frame_delta: Option<Duration>,
}

impl Time {
    const FIXED_DELTA_TIME: Duration = Duration::from_millis(33);
    const MAX_DELTA_TIME: Duration = Duration::from_millis(250);

    /// Creates a clock starting now, at time scale 1.0.
    pub fn new() -> Self {
        Self {
            last_update: Instant::now(),
            delta: Duration::default(),
            real_delta: Duration::default(),
            time_scale: 1.0,
            fixed_overstep: Duration::default(),
            accumulated_fixed_time: Duration::default(),
            frame_delta: None,
        }
    }

    /// Game time elapsed over the last frame: wall time scaled by
    /// [`time_scale`](Self::time_scale).
    pub fn delta(&self) -> Duration {
        self.delta
    }

    /// Unscaled wall time elapsed over the last frame, for things that must
    /// keep running while game time is slowed or paused (menus, camera shake).
    pub fn real_delta(&self) -> Duration {
        self.real_delta
    }

    /// Returns how fast game time passes relative to wall time: 1.0 is real time, 0.0 is paused.
    pub fn time_scale(&self) -> f32 {
        self.time_scale
    }

    /// Scales how fast game time passes: `1.0` is real time, `0.0` pauses,
    /// values in between give slow motion.
    pub fn set_time_scale(&mut self, time_scale: f32) {
        self.time_scale = time_scale.max(0.0);
    }

    /// Adds the last frame's game time to the fixed-step accumulator.
    pub fn accumulate_fixed_time(&mut self) {
        self.accumulated_fixed_time += self.delta();
    }

    /// Takes one fixed step from the accumulator and returns `true`, or returns `false` and records
    /// the leftover as the overstep when less than a step remains.
    pub fn expend_fixed_time(&mut self) -> bool {
        let result = self.accumulated_fixed_time >= Time::fixed_delta_time();

        if result {
            self.accumulated_fixed_time -= Time::fixed_delta_time();
        } else {
            self.fixed_overstep = self.accumulated_fixed_time;
        }
        result
    }

    /// Makes every later frame last `delta` of wall time whatever the wall clock says, or with
    /// `None` follows the wall clock again, measuring from now.
    ///
    /// Giving a delta also empties the fixed-step accumulator and the overstep, so a frame of
    /// one [`Time::fixed_delta_time`] at time scale 1 holds exactly one fixed step and leaves
    /// [`Time::fixed_alpha`] at 0. Setting the value the clock already has changes nothing.
    pub fn set_frame_delta(&mut self, delta: Option<Duration>) {
        if self.frame_delta == delta {
            return;
        }
        self.frame_delta = delta;
        match delta {
            Some(_) => {
                self.accumulated_fixed_time = Duration::ZERO;
                self.fixed_overstep = Duration::ZERO;
            }
            None => self.last_update = Instant::now(),
        }
    }

    /// Sets this frame's deltas: from the frame delta given with [`Time::set_frame_delta`], or
    /// without one from the wall time since the last update.
    pub fn update(&mut self) {
        let now = Instant::now();
        self.real_delta = match self.frame_delta {
            Some(delta) => delta,
            None => (now - self.last_update).min(Self::MAX_DELTA_TIME),
        };
        self.delta = self.real_delta.mul_f32(self.time_scale);
        self.last_update = now;
    }

    /// Returns the length of one fixed step, 33 ms.
    pub fn fixed_delta_time() -> Duration {
        Self::FIXED_DELTA_TIME
    }

    /// Time elapsed since the last fixed step.
    ///
    /// The physics world is frozen between steps, so systems running at frame
    /// rate must extrapolate by this to see current state.
    pub fn fixed_overstep(&self) -> Duration {
        self.fixed_overstep
    }

    /// Fraction of the way from the last fixed step to the next, for interpolating
    /// fixed-step state into frame-rate rendering.
    pub fn fixed_alpha(&self) -> f32 {
        (self.fixed_overstep.as_secs_f32() / Self::FIXED_DELTA_TIME.as_secs_f32()).clamp(0.0, 1.0)
    }
}

impl Default for Time {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::Time;

    #[test]
    fn a_clock_given_a_frame_delta_steps_by_it_and_follows_the_wall_clock_again_from_now() {
        let step = Time::fixed_delta_time();
        let mut time = Time::new();
        std::thread::sleep(Duration::from_millis(10));
        time.update();
        time.accumulate_fixed_time();
        while time.expend_fixed_time() {}
        assert!(time.fixed_alpha() > 0.0);

        time.set_frame_delta(Some(step));
        for _ in 0..2 {
            time.update();
            assert_eq!(time.real_delta(), step);
            time.accumulate_fixed_time();
            assert!(time.expend_fixed_time());
            assert!(!time.expend_fixed_time());
            assert_eq!(time.fixed_alpha(), 0.0);
        }

        time.set_time_scale(0.5);
        time.update();
        assert_eq!(time.real_delta(), step);
        assert_eq!(time.delta(), step.mul_f32(0.5));

        let pause = Duration::from_millis(60);
        std::thread::sleep(pause);
        time.set_frame_delta(None);
        time.update();
        assert!(time.real_delta() < pause, "{:?}", time.real_delta());
    }
}
