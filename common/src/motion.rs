//! Zero-dependency, zero-allocation damped harmonic oscillator spring engine.
//!
//! Designed for integration with `libc::poll()` event loops: ticks at ~60 Hz
//! (`ACTIVE_TICK_MS = 16`) only while springs are in motion and sleeps
//! indefinitely when idle (0% idle CPU).

use std::time::Instant;

/// Stiffness/damping pair defining the physical feel of a UI spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringPreset {
    pub stiffness: f32,
    pub damping: f32,
}

/// Fast, crisp UI response matching CSS `--spring-snappy` (slight ~7% overshoot).
pub const SNAPPY: SpringPreset = SpringPreset {
    stiffness: 500.0,
    damping: 28.0,
};
/// Playful bounce matching CSS `--spring-bouncy` (~13% overshoot).
pub const BOUNCY: SpringPreset = SpringPreset {
    stiffness: 420.0,
    damping: 22.0,
};
/// Smooth, near-critically-damped transition matching CSS `--spring-smooth`.
pub const SMOOTH: SpringPreset = SpringPreset {
    stiffness: 300.0,
    damping: 28.0,
};
/// Gentle settle matching CSS `--spring-settle`.
pub const SETTLE: SpringPreset = SpringPreset {
    stiffness: 360.0,
    damping: 32.0,
};
/// Ultra-fast tactile press/release matching CSS `--spring-press`.
pub const PRESS: SpringPreset = SpringPreset {
    stiffness: 700.0,
    damping: 36.0,
};

/// Upper bound on simulated step delta-time (prevents explosions after pauses).
pub const MAX_DT_SECS: f32 = 0.032;
/// Active poll timeout in milliseconds (~60 Hz) while any spring is animating.
pub const ACTIVE_TICK_MS: i32 = 16;
/// Position settle epsilon.
pub const POS_EPS: f32 = 0.002;
/// Velocity settle epsilon.
pub const VEL_EPS: f32 = 0.01;

/// Single-axis damped harmonic oscillator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub pos: f32,
    pub vel: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring {
    /// Creates a settled spring at `initial`.
    #[inline]
    pub const fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            pos: initial,
            vel: 0.0,
            target: initial,
            stiffness,
            damping,
        }
    }

    /// Creates a settled spring at `initial` using a preset.
    #[inline]
    pub const fn with_preset(initial: f32, preset: SpringPreset) -> Self {
        Self::new(initial, preset.stiffness, preset.damping)
    }

    #[inline]
    pub const fn snappy() -> Self {
        Self::with_preset(0.0, SNAPPY)
    }

    #[inline]
    pub const fn bouncy() -> Self {
        Self::with_preset(0.0, BOUNCY)
    }

    #[inline]
    pub const fn smooth() -> Self {
        Self::with_preset(0.0, SMOOTH)
    }

    #[inline]
    pub const fn settle() -> Self {
        Self::with_preset(0.0, SETTLE)
    }

    #[inline]
    pub const fn press() -> Self {
        Self::with_preset(0.0, PRESS)
    }

    /// Updates the spring target, ignoring non-finite values.
    #[inline]
    pub fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    /// Immediately settles position and target to `value` with zero velocity.
    #[inline]
    pub fn snap(&mut self, value: f32) {
        let safe = if value.is_finite() { value } else { 0.0 };
        self.pos = safe;
        self.target = safe;
        self.vel = 0.0;
    }

    #[inline]
    pub fn value(&self) -> f32 {
        self.pos
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        !self.pos.is_finite()
            || !self.vel.is_finite()
            || !self.target.is_finite()
            || (self.pos - self.target).abs() > POS_EPS
            || self.vel.abs() > VEL_EPS
    }

    /// Advances the spring by `dt` seconds. Returns `true` if still animating.
    #[inline]
    pub fn step(&mut self, dt: f32) -> bool {
        self.step_with_motion(dt, false)
    }

    /// Advances the spring by `dt` seconds, snapping immediately when `reduced_motion` is true.
    pub fn step_with_motion(&mut self, dt: f32, reduced_motion: bool) -> bool {
        if !self.pos.is_finite()
            || !self.vel.is_finite()
            || !self.target.is_finite()
            || !self.stiffness.is_finite()
            || !self.damping.is_finite()
            || self.stiffness <= 0.0
            || self.damping < 0.0
        {
            let fallback = if self.target.is_finite() {
                self.target
            } else {
                0.0
            };
            self.snap(fallback);
            return false;
        }
        if !dt.is_finite() {
            return self.is_active();
        }
        if reduced_motion {
            self.snap(self.target);
            return false;
        }
        if dt <= 0.0 {
            return self.is_active();
        }

        const SUB_STEPS: usize = 4;
        let clamped = dt.min(MAX_DT_SECS);
        let h = clamped / SUB_STEPS as f32;
        for _ in 0..SUB_STEPS {
            let force = (self.target - self.pos) * self.stiffness;
            let accel = force - self.vel * self.damping;
            self.vel += accel * h;
            self.pos += self.vel * h;
            if !self.pos.is_finite() || !self.vel.is_finite() {
                self.snap(self.target);
                return false;
            }
        }

        if (self.pos - self.target).abs() <= POS_EPS && self.vel.abs() <= VEL_EPS {
            self.pos = self.target;
            self.vel = 0.0;
            false
        } else {
            true
        }
    }
}

/// Two-axis spring convenience wrapper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring2D {
    pub x: Spring,
    pub y: Spring,
}

impl Spring2D {
    #[inline]
    pub const fn new(x: f32, y: f32, preset: SpringPreset) -> Self {
        Self {
            x: Spring::with_preset(x, preset),
            y: Spring::with_preset(y, preset),
        }
    }

    #[inline]
    pub fn set_target(&mut self, x: f32, y: f32) {
        self.x.set_target(x);
        self.y.set_target(y);
    }

    #[inline]
    pub fn snap(&mut self, x: f32, y: f32) {
        self.x.snap(x);
        self.y.snap(y);
    }

    #[inline]
    pub fn value(&self) -> (f32, f32) {
        (self.x.value(), self.y.value())
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.x.is_active() || self.y.is_active()
    }

    #[inline]
    pub fn step(&mut self, dt: f32) -> bool {
        self.step_with_motion(dt, false)
    }

    #[inline]
    pub fn step_with_motion(&mut self, dt: f32, reduced_motion: bool) -> bool {
        let ax = self.x.step_with_motion(dt, reduced_motion);
        let ay = self.y.step_with_motion(dt, reduced_motion);
        ax || ay
    }
}

/// Keyed lightweight spring pool without per-frame heap allocations.
pub struct SpringPool {
    slots: Vec<(u64, Spring)>,
    pub reduced_motion: bool,
    last_tick: Option<Instant>,
}

impl Default for SpringPool {
    fn default() -> Self {
        Self::new()
    }
}

impl SpringPool {
    /// Creates a pool initialized from the user's saved reduced-motion preference.
    pub fn new() -> Self {
        Self::with_reduced_motion(load_reduced_motion())
    }

    /// Creates a pool with an explicit `reduced_motion` setting (zero disk I/O).
    pub fn with_reduced_motion(reduced_motion: bool) -> Self {
        Self {
            slots: Vec::new(),
            reduced_motion,
            last_tick: None,
        }
    }

    /// Updates `reduced_motion`, snapping all active springs immediately if enabled.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
        if reduced {
            for (_, spring) in &mut self.slots {
                spring.snap(spring.target);
            }
            self.last_tick = None;
        }
    }

    /// Sets the target for `key` using `preset`, creating the slot if absent.
    pub fn set_target(&mut self, key: u64, target: f32, preset: SpringPreset) {
        let safe_target = if target.is_finite() { target } else { 0.0 };
        if let Some((_, spring)) = self.slots.iter_mut().find(|(k, _)| *k == key) {
            spring.stiffness = preset.stiffness;
            spring.damping = preset.damping;
            if self.reduced_motion {
                spring.snap(safe_target);
            } else {
                spring.set_target(safe_target);
            }
        } else {
            let mut spring = Spring::with_preset(safe_target, preset);
            if !self.reduced_motion {
                spring.pos = 0.0;
            }
            self.slots.push((key, spring));
        }
    }

    /// Immediately snaps `key` to `val` (creating it with `SNAPPY` if absent).
    pub fn snap(&mut self, key: u64, val: f32) {
        if let Some((_, spring)) = self.slots.iter_mut().find(|(k, _)| *k == key) {
            spring.snap(val);
        } else {
            let mut spring = Spring::with_preset(0.0, SNAPPY);
            spring.snap(val);
            self.slots.push((key, spring));
        }
    }

    /// Returns the current value for `key`, or `0.0` if absent.
    pub fn get(&self, key: u64) -> f32 {
        self.get_or(key, 0.0)
    }

    /// Returns the current value for `key`, or `default` if absent.
    pub fn get_or(&self, key: u64, default: f32) -> f32 {
        self.slots
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, s)| s.value())
            .unwrap_or(default)
    }

    /// Steps every spring by `dt` seconds. Returns `true` if any remain active.
    pub fn step(&mut self, dt: f32) -> bool {
        let mut active = false;
        for (_, spring) in &mut self.slots {
            if spring.step_with_motion(dt, self.reduced_motion) {
                active = true;
            }
        }
        if !active {
            self.last_tick = None;
        }
        active
    }

    /// Advances all springs using wall-clock elapsed time since the previous tick.
    ///
    /// Resets `last_tick` to `None` once idle so the next activation starts cleanly
    /// with a single nominal 16 ms step instead of a large idle jump.
    pub fn tick(&mut self) -> bool {
        if !self.any_active() {
            self.last_tick = None;
            return false;
        }
        let now = Instant::now();
        let dt = match self.last_tick {
            Some(prev) => now.duration_since(prev).as_secs_f32().min(MAX_DT_SECS),
            None => 0.016,
        };
        let still_active = self.step(dt);
        self.last_tick = if still_active { Some(now) } else { None };
        still_active
    }

    /// Returns `true` if any spring is still moving toward its target.
    pub fn any_active(&self) -> bool {
        self.slots.iter().any(|(_, s)| s.is_active())
    }

    /// Returns `16` ms while active (bounded by positive `idle_ms`), or `idle_ms` when idle.
    pub fn next_timeout_ms(&self, idle_ms: i32) -> i32 {
        if self.any_active() {
            if idle_ms < 0 {
                ACTIVE_TICK_MS
            } else {
                idle_ms.min(ACTIVE_TICK_MS)
            }
        } else {
            idle_ms
        }
    }
}

/// Returns whether reduced motion is requested via env or `settings.conf`.
#[inline]
pub fn load_reduced_motion() -> bool {
    crate::theme::load_saved_reduced_motion()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_presets_converge_within_budget() {
        let presets = [
            ("SNAPPY", SNAPPY),
            ("BOUNCY", BOUNCY),
            ("SMOOTH", SMOOTH),
            ("SETTLE", SETTLE),
            ("PRESS", PRESS),
        ];
        for (name, preset) in presets {
            let mut s = Spring::with_preset(0.0, preset);
            s.set_target(1.0);
            let mut settled = false;
            for _ in 0..94 {
                // 94 * 16ms = 1.504s
                if !s.step(0.016) {
                    settled = true;
                    break;
                }
            }
            assert!(settled, "{name} did not settle within 1.5s (pos={}, vel={})", s.pos, s.vel);
            assert_eq!(s.pos, 1.0);
            assert_eq!(s.vel, 0.0);
        }
    }

    #[test]
    fn bouncy_overshoots_and_snappy_settles_quickly() {
        let mut bouncy = Spring::bouncy();
        bouncy.set_target(1.0);
        let mut b_peak = 0.0f32;
        for _ in 0..60 {
            bouncy.step(0.016);
            b_peak = b_peak.max(bouncy.value());
        }
        assert!(b_peak > 1.08, "expected bouncy overshoot, got {b_peak}");

        let mut snappy = Spring::snappy();
        snappy.set_target(1.0);
        let mut s_peak = 0.0f32;
        let mut settle_frames = 0;
        for i in 1..=60 {
            let active = snappy.step(0.016);
            s_peak = s_peak.max(snappy.value());
            if !active && settle_frames == 0 {
                settle_frames = i;
            }
        }
        assert!(s_peak < 1.10, "expected minimal overshoot on snappy, got {s_peak}");
        assert!(settle_frames > 0 && settle_frames <= 45, "snappy took {settle_frames} frames");
    }

    #[test]
    fn dt_clamp_and_non_positive_dt_are_safe() {
        let mut s = Spring::press();
        s.set_target(100.0);
        assert!(s.step(0.0));
        assert_eq!(s.pos, 0.0);
        assert!(s.step(-5.0));
        assert_eq!(s.pos, 0.0);

        s.step(10.0);
        assert!(s.pos.is_finite() && s.vel.is_finite());
        assert!(s.pos > 0.0 && s.pos < 200.0, "clamped huge dt produced {}", s.pos);
    }

    #[test]
    fn nan_and_inf_inputs_never_poison_state() {
        let mut s = Spring::snappy();
        s.set_target(42.0);
        s.set_target(f32::NAN);
        assert_eq!(s.target, 42.0);
        s.set_target(f32::INFINITY);
        assert_eq!(s.target, 42.0);

        assert!(s.step(f32::INFINITY));
        assert!(s.pos.is_finite() && s.vel.is_finite());

        s.snap(f32::NEG_INFINITY);
        assert_eq!(s.pos, 0.0);
        assert_eq!(s.target, 0.0);
        assert_eq!(s.vel, 0.0);

        s.vel = f32::NAN;
        s.target = 5.0;
        assert!(!s.step(0.016));
        assert_eq!(s.pos, 5.0);
        assert_eq!(s.vel, 0.0);
    }

    #[test]
    fn reduced_motion_snaps_immediately_and_timeout_reflects_activity() {
        let mut pool = SpringPool::with_reduced_motion(false);
        assert_eq!(pool.next_timeout_ms(-1), -1);
        assert_eq!(pool.next_timeout_ms(10_000), 10_000);

        pool.set_target(1, 50.0, SMOOTH);
        assert!(pool.any_active());
        assert_eq!(pool.next_timeout_ms(-1), ACTIVE_TICK_MS);
        assert_eq!(pool.next_timeout_ms(10_000), ACTIVE_TICK_MS);
        assert_eq!(pool.next_timeout_ms(4), 4);

        pool.set_reduced_motion(true);
        assert!(!pool.any_active());
        assert_eq!(pool.get(1), 50.0);
        assert_eq!(pool.next_timeout_ms(-1), -1);

        pool.set_target(2, 99.0, BOUNCY);
        assert_eq!(pool.get(2), 99.0);
        assert!(!pool.any_active());
        assert!(!pool.step(0.016));
    }

    #[test]
    fn tick_resets_clock_when_settled() {
        let mut pool = SpringPool::with_reduced_motion(false);
        pool.snap(7, 0.0);
        pool.set_target(7, 1.0, PRESS);
        assert!(pool.tick());
        assert!(pool.last_tick.is_some());
        for _ in 0..80 {
            if !pool.step(0.016) {
                break;
            }
        }
        assert!(!pool.any_active());
        assert!(pool.last_tick.is_none());
        assert!(!pool.tick());
        assert!(pool.last_tick.is_none());

        // Re-activating starts fresh with nominal 16ms step.
        pool.set_target(7, 2.0, SNAPPY);
        assert!(pool.tick());
        assert!(pool.get(7) > 1.0 && pool.get(7) < 2.0);
    }

    #[test]
    fn spring2d_moves_and_settles() {
        let mut s = Spring2D::new(0.0, 0.0, SNAPPY);
        s.set_target(10.0, -20.0);
        assert!(s.is_active());
        for _ in 0..80 {
            if !s.step(0.016) {
                break;
            }
        }
        assert!(!s.is_active());
        assert_eq!(s.value(), (10.0, -20.0));
    }

    #[test]
    fn zero_stiffness_settles_safely() {
        let mut s = Spring::new(0.0, 0.0, 10.0);
        s.set_target(5.0);
        assert!(!s.step(0.016));
        assert_eq!(s.pos, 5.0);
        assert_eq!(s.vel, 0.0);
    }

    #[test]
    fn nan_slot_reports_active_and_heals_in_pool_tick() {
        let mut pool = SpringPool::with_reduced_motion(false);
        pool.snap(42, 10.0);
        pool.slots[0].1.pos = f32::NAN;
        assert!(pool.slots[0].1.is_active());
        assert!(pool.any_active());
        assert!(!pool.tick());
        assert_eq!(pool.get(42), 10.0);
        assert!(!pool.any_active());
    }

    #[test]
    fn jitter_boundary_16ms_vs_17ms_is_smooth_and_monotonic() {
        let mut s16 = Spring::snappy();
        let mut s17 = Spring::snappy();
        s16.set_target(1.0);
        s17.set_target(1.0);
        s16.step(0.016);
        s17.step(0.017);
        assert!(
            s17.value() > s16.value(),
            "expected dt=0.017 ({}) to travel further than dt=0.016 ({})",
            s17.value(),
            s16.value()
        );
        let rel_diff = (s17.value() - s16.value()).abs() / s16.value();
        assert!(
            rel_diff < 0.15,
            "expected smooth boundary (<15% diff), got {:.2}% (s16={}, s17={})",
            rel_diff * 100.0,
            s16.value(),
            s17.value()
        );
    }
}
