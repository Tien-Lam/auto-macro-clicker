//! Optional run settings: run until stopped, click at the current pointer
//! position, and random variation of waits and click positions.

use std::time::Duration;

use uuid::Uuid;

use crate::{
    model::{InputStep, MacroProfile, MouseButton, PlaybackConfig},
    schema_v2::JSON_SAFE_UNSIGNED_INTEGER_MAX,
};

/// The shortest wait between runs that have no end. It keeps a run of
/// zero-delay steps from flooding the desktop with input.
pub const MIN_UNTIL_STOPPED_DELAY_MS: u64 = 10;
pub const MAX_RANDOM_RADIUS_PX: u32 = 1_000;

/// Presses this close together count as one double-click, so they keep one
/// position and get no random wait between them. These are the Windows defaults.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);
const DOUBLE_CLICK_DISTANCE_PX: u32 = 4;

type Point = (i32, i32);

/// Checks the values themselves. A macro that fails this cannot be saved.
pub fn validate_run_settings(config: &PlaybackConfig) -> Result<(), String> {
    if config.run_until_stopped && config.repeat_delay_ms < MIN_UNTIL_STOPPED_DELAY_MS {
        return Err(format!(
            "a macro that runs until stopped needs at least {MIN_UNTIL_STOPPED_DELAY_MS} ms between runs"
        ));
    }
    if config
        .random_delay_ms
        .is_some_and(|delay| delay > JSON_SAFE_UNSIGNED_INTEGER_MAX)
    {
        return Err("the random extra wait is too long".into());
    }
    if config
        .random_radius_px
        .is_some_and(|radius| radius > MAX_RANDOM_RADIUS_PX)
    {
        return Err(format!(
            "the random click distance can be at most {MAX_RANDOM_RADIUS_PX} pixels"
        ));
    }
    Ok(())
}

/// Also checks the settings against the steps, just before a run.
pub(crate) fn ensure_runnable(profile: &MacroProfile) -> Result<(), String> {
    validate_run_settings(&profile.playback)?;
    let mut enabled = profile.steps.iter().filter(|step| step.is_enabled());
    if profile.playback.run_until_stopped && enabled.clone().next().is_none() {
        return Err("a macro that runs until stopped needs at least one enabled step".into());
    }
    if profile.playback.use_current_position
        && enabled.any(|step| matches!(step, InputStep::MouseMove { .. }))
    {
        return Err(
            "clicking at the current pointer position cannot be combined with Move pointer steps; disable those steps or turn the setting off"
                .into(),
        );
    }
    Ok(())
}

struct Press {
    button: MouseButton,
    recorded: Point,
    offset: Point,
    at: Duration,
}

struct HeldButton {
    button: MouseButton,
    offset: Point,
    point: Point,
}

struct PointerPlacement {
    /// Where the user left the pointer.
    anchor: Point,
    /// Where the last click left it, which differs by the random offset.
    placed: Point,
}

/// Applies the optional settings to one playback.
pub(crate) struct RunVariation<R> {
    use_current_position: bool,
    delay_ms: u64,
    radius_px: u32,
    /// Returns a value from zero to the given maximum, inclusive.
    random: R,
    held: Vec<HeldButton>,
    last_press: Option<Press>,
    pointer: Option<PointerPlacement>,
}

impl<R: FnMut(u64) -> u64> RunVariation<R> {
    pub(crate) fn new(config: &PlaybackConfig, random: R) -> Self {
        Self {
            use_current_position: config.use_current_position,
            delay_ms: config.random_delay_ms.unwrap_or(0),
            radius_px: config.random_radius_px.unwrap_or(0),
            random,
            held: Vec::new(),
            last_press: None,
            pointer: None,
        }
    }

    pub(crate) fn uses_current_position(&self) -> bool {
        self.use_current_position
    }

    /// Every run gets a new position, however short the wait between runs is.
    pub(crate) fn begin_run(&mut self) {
        self.last_press = None;
    }

    /// The random wait to add before `step`. Only a new key or button press
    /// gets one, so hold times and double-clicks keep their timing.
    pub(crate) fn extra_delay(
        &mut self,
        step: &InputStep,
        planned_delay_ms: u64,
        now: Duration,
        input_held: bool,
    ) -> u64 {
        if self.delay_ms == 0 || input_held {
            return 0;
        }
        let is_new_press = match step {
            InputStep::KeyDown { .. } => true,
            InputStep::MouseDown { button, x, y, .. } => {
                let press_at = now.saturating_add(Duration::from_millis(planned_delay_ms));
                self.double_click_offset(*button, (*x, *y), press_at)
                    .is_none()
            }
            _ => false,
        };
        if is_new_press {
            (self.random)(self.delay_ms)
        } else {
            0
        }
    }

    /// The step with its position for this run, or `None` to use it unchanged.
    pub(crate) fn place(
        &mut self,
        step: &InputStep,
        now: Duration,
        pointer: impl FnOnce() -> Result<Point, String>,
    ) -> Result<Option<InputStep>, String> {
        if !self.use_current_position && self.radius_px == 0 {
            return Ok(None);
        }
        let point = match step {
            InputStep::MouseDown { button, x, y, .. } => {
                let recorded = (*x, *y);
                let held_offset = self
                    .held
                    .iter()
                    .find(|held| held.button == *button)
                    .or(self.held.last())
                    .map(|held| held.offset);
                let offset = held_offset
                    .or_else(|| self.double_click_offset(*button, recorded, now))
                    .unwrap_or_else(|| self.random_offset());
                let base = if self.use_current_position {
                    self.anchor(pointer()?)
                } else {
                    recorded
                };
                let point = offset_point(base, offset);
                self.held.retain(|held| held.button != *button);
                self.held.push(HeldButton {
                    button: *button,
                    offset,
                    point,
                });
                self.last_press = Some(Press {
                    button: *button,
                    recorded,
                    offset,
                    at: now,
                });
                if self.use_current_position {
                    self.pointer = Some(PointerPlacement {
                        anchor: base,
                        placed: point,
                    });
                }
                point
            }
            InputStep::MouseUp { button, x, y, .. } => {
                let held = self
                    .held
                    .iter()
                    .position(|held| held.button == *button)
                    .map(|index| self.held.remove(index));
                match held {
                    Some(held) if self.use_current_position => held.point,
                    Some(held) => offset_point((*x, *y), held.offset),
                    None if self.use_current_position => pointer()?,
                    None => return Ok(None),
                }
            }
            InputStep::Wheel { .. } if self.use_current_position => pointer()?,
            InputStep::MouseMove { x, y, .. } | InputStep::Wheel { x, y, .. } => {
                // A drag moves as a whole, so its path keeps the press offset.
                let Some(held) = self.held.last() else {
                    return Ok(None);
                };
                offset_point((*x, *y), held.offset)
            }
            InputStep::KeyDown { .. } | InputStep::KeyUp { .. } | InputStep::Wait { .. } => {
                return Ok(None)
            }
        };
        Ok(Some(at_point(step.clone(), point)))
    }

    /// Records where the pointer really is after a click. A screen edge can
    /// stop it short, which must not look as if the user had moved it.
    pub(crate) fn pointer_settled(&mut self, actual: Point) {
        if let Some(pointer) = &mut self.pointer {
            pointer.placed = actual;
        }
    }

    fn anchor(&self, actual: Point) -> Point {
        match &self.pointer {
            Some(pointer) if within(actual, pointer.placed, 1) => pointer.anchor,
            _ => actual,
        }
    }

    fn double_click_offset(
        &self,
        button: MouseButton,
        recorded: Point,
        at: Duration,
    ) -> Option<Point> {
        self.last_press
            .as_ref()
            .filter(|press| {
                press.button == button
                    && within(press.recorded, recorded, DOUBLE_CLICK_DISTANCE_PX)
                    && at.saturating_sub(press.at) <= DOUBLE_CLICK_TIME
            })
            .map(|press| press.offset)
    }

    /// A uniformly random point in the circle around zero.
    fn random_offset(&mut self) -> Point {
        let radius = i64::from(self.radius_px);
        if radius == 0 {
            return (0, 0);
        }
        // Each try succeeds about three times in four.
        for _ in 0..64 {
            let x = (self.random)(radius as u64 * 2) as i64 - radius;
            let y = (self.random)(radius as u64 * 2) as i64 - radius;
            if x * x + y * y <= radius * radius {
                return (x as i32, y as i32);
            }
        }
        (0, 0)
    }
}

/// Version-4 UUIDs come from the system's random source; the low 62 bits are
/// all random.
pub(crate) fn random_up_to(max: u64) -> u64 {
    let bits = Uuid::new_v4().as_u64_pair().1 & (u64::MAX >> 2);
    bits % max.saturating_add(1)
}

fn within(left: Point, right: Point, distance: u32) -> bool {
    left.0.abs_diff(right.0) <= distance && left.1.abs_diff(right.1) <= distance
}

fn offset_point(point: Point, offset: Point) -> Point {
    (
        point.0.saturating_add(offset.0),
        point.1.saturating_add(offset.1),
    )
}

fn at_point(mut step: InputStep, point: Point) -> InputStep {
    if let InputStep::MouseMove { x, y, .. }
    | InputStep::MouseDown { x, y, .. }
    | InputStep::MouseUp { x, y, .. }
    | InputStep::Wheel { x, y, .. } = &mut step
    {
        (*x, *y) = point;
    }
    step
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::new_step_id;

    fn config(patch: impl FnOnce(&mut PlaybackConfig)) -> PlaybackConfig {
        let mut config = PlaybackConfig::default();
        patch(&mut config);
        config
    }

    fn down(x: i32, y: i32) -> InputStep {
        InputStep::MouseDown {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            button: MouseButton::Left,
            x,
            y,
        }
    }

    fn up(x: i32, y: i32) -> InputStep {
        InputStep::MouseUp {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            button: MouseButton::Left,
            x,
            y,
        }
    }

    fn mouse_move(x: i32, y: i32) -> InputStep {
        InputStep::MouseMove {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            x,
            y,
        }
    }

    fn point(step: &InputStep) -> Point {
        match step {
            InputStep::MouseMove { x, y, .. }
            | InputStep::MouseDown { x, y, .. }
            | InputStep::MouseUp { x, y, .. }
            | InputStep::Wheel { x, y, .. } => (*x, *y),
            _ => panic!("not a pointer step"),
        }
    }

    fn placed<R: FnMut(u64) -> u64>(
        variation: &mut RunVariation<R>,
        step: &InputStep,
        at_ms: u64,
        pointer: Point,
    ) -> Point {
        let now = Duration::from_millis(at_ms);
        let step = variation
            .place(step, now, || Ok(pointer))
            .unwrap()
            .unwrap_or_else(|| step.clone());
        point(&step)
    }

    #[test]
    fn default_settings_change_nothing_and_ask_for_no_randomness() {
        let mut variation = RunVariation::new(&PlaybackConfig::default(), |_| {
            panic!("defaults must not draw random numbers")
        });
        let step = down(5, 6);
        assert_eq!(variation.extra_delay(&step, 0, Duration::ZERO, false), 0);
        let result = variation.place(&step, Duration::ZERO, || panic!("no pointer read"));
        assert!(result.unwrap().is_none());
    }

    #[test]
    fn random_positions_stay_in_the_circle_and_press_matches_release() {
        let settings = config(|config| config.random_radius_px = Some(10));
        let mut variation = RunVariation::new(&settings, random_up_to);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..500 {
            variation.begin_run();
            let press = placed(&mut variation, &down(100, -50), 0, (0, 0));
            let release = placed(&mut variation, &up(100, -50), 0, (0, 0));
            assert_eq!(press, release);
            let (x, y) = (press.0 - 100, press.1 + 50);
            assert!(x * x + y * y <= 100, "{x},{y}");
            seen.insert(press);
        }
        assert!(seen.len() > 50, "only {} positions", seen.len());
    }

    #[test]
    fn a_double_click_keeps_one_position_and_gets_no_wait_inside() {
        let settings = config(|config| {
            config.random_radius_px = Some(10);
            config.random_delay_ms = Some(1_000);
        });
        let mut draws = 0;
        let mut variation = RunVariation::new(&settings, |max| {
            draws += 1;
            // Alternates between two offsets inside the circle.
            (max / 2 + draws % 4).min(max)
        });
        let at = Duration::from_millis;
        assert!(variation.extra_delay(&down(10, 10), 0, at(0), false) > 0);
        let first = placed(&mut variation, &down(10, 10), 0, (0, 0));
        placed(&mut variation, &up(10, 10), 0, (0, 0));
        assert_eq!(variation.extra_delay(&down(12, 9), 100, at(20), false), 0);
        let second = placed(&mut variation, &down(12, 9), 120, (0, 0));
        assert_eq!((second.0 - 12, second.1 - 9), (first.0 - 10, first.1 - 10));
        placed(&mut variation, &up(12, 9), 120, (0, 0));
        // A later press at the same place is a new click.
        assert!(variation.extra_delay(&down(12, 9), 501, at(120), false) > 0);
        // So is the first press of the next run.
        variation.begin_run();
        assert!(variation.extra_delay(&down(12, 9), 0, at(121), false) > 0);
    }

    #[test]
    fn random_waits_leave_releases_moves_and_held_input_alone() {
        let settings = config(|config| config.random_delay_ms = Some(50));
        let mut variation = RunVariation::new(&settings, |max| max);
        let key = InputStep::KeyDown {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            vk: 65,
            scan_code: 30,
            extended: false,
            label: "A".into(),
        };
        assert_eq!(variation.extra_delay(&key, 0, Duration::ZERO, false), 50);
        assert_eq!(variation.extra_delay(&key, 0, Duration::ZERO, true), 0);
        for step in [up(0, 0), mouse_move(0, 0)] {
            assert_eq!(variation.extra_delay(&step, 0, Duration::ZERO, false), 0);
        }
    }

    #[test]
    fn a_drag_moves_as_a_whole() {
        let settings = config(|config| config.random_radius_px = Some(5));
        let mut variation = RunVariation::new(&settings, |max| max / 2 + 2);
        assert_eq!(
            placed(&mut variation, &mouse_move(0, 0), 0, (0, 0)),
            (0, 0),
            "moves without a held button stay as recorded"
        );
        assert_eq!(placed(&mut variation, &down(10, 10), 0, (0, 0)), (12, 12));
        assert_eq!(
            placed(&mut variation, &mouse_move(50, 60), 5, (0, 0)),
            (52, 62)
        );
        assert_eq!(placed(&mut variation, &up(90, 95), 9, (0, 0)), (92, 97));
        assert_eq!(
            placed(&mut variation, &mouse_move(1, 1), 10, (0, 0)),
            (1, 1)
        );
    }

    #[test]
    fn current_position_follows_the_user_without_drifting_by_the_offset() {
        let settings = config(|config| {
            config.use_current_position = true;
            config.random_radius_px = Some(5);
        });
        let mut variation = RunVariation::new(&settings, |max| max / 2 + 3);
        let mut pointer = (100, 100);
        for _ in 0..20 {
            variation.begin_run();
            let press = placed(&mut variation, &down(0, 0), 0, pointer);
            assert_eq!(press, (103, 103));
            // The release goes to the press even if the user moved meanwhile.
            assert_eq!(placed(&mut variation, &up(0, 0), 0, (400, 400)), press);
            variation.pointer_settled(press);
            pointer = press;
        }
        variation.begin_run();
        assert_eq!(placed(&mut variation, &down(0, 0), 0, (300, 40)), (303, 43));
    }

    #[test]
    fn a_pointer_stopped_by_a_screen_edge_is_not_a_user_move() {
        let settings = config(|config| {
            config.use_current_position = true;
            config.random_radius_px = Some(5);
        });
        let mut variation = RunVariation::new(&settings, |max| max / 2 - 3);
        assert_eq!(placed(&mut variation, &down(0, 0), 0, (1, 50)), (-2, 47));
        placed(&mut variation, &up(0, 0), 0, (0, 47));
        variation.pointer_settled((0, 47));
        variation.begin_run();
        assert_eq!(placed(&mut variation, &down(0, 0), 0, (0, 47)), (-2, 47));
    }

    #[test]
    fn invalid_values_and_combinations_are_refused() {
        let until_stopped = |delay| {
            config(|config| {
                config.run_until_stopped = true;
                config.repeat_delay_ms = delay;
            })
        };
        assert!(validate_run_settings(&PlaybackConfig::default()).is_ok());
        assert!(validate_run_settings(&until_stopped(MIN_UNTIL_STOPPED_DELAY_MS)).is_ok());
        assert!(validate_run_settings(&until_stopped(MIN_UNTIL_STOPPED_DELAY_MS - 1)).is_err());
        for invalid in [
            config(|config| config.random_radius_px = Some(MAX_RANDOM_RADIUS_PX + 1)),
            config(|config| config.random_delay_ms = Some(JSON_SAFE_UNSIGNED_INTEGER_MAX + 1)),
        ] {
            assert!(validate_run_settings(&invalid).is_err());
        }

        let mut profile = MacroProfile::empty("Endless");
        profile.playback = until_stopped(MIN_UNTIL_STOPPED_DELAY_MS);
        assert!(ensure_runnable(&profile).unwrap_err().contains("enabled"));
        profile.steps = vec![mouse_move(1, 1), down(1, 1), up(1, 1)];
        assert!(ensure_runnable(&profile).is_ok());
        profile.playback.use_current_position = true;
        assert!(ensure_runnable(&profile)
            .unwrap_err()
            .contains("Move pointer"));
        if let InputStep::MouseMove { enabled, .. } = &mut profile.steps[0] {
            *enabled = false;
        }
        assert!(ensure_runnable(&profile).is_ok());
    }
}
