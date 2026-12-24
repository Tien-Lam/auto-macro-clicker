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
    /// The second press of a double-click. The next press is a new click.
    completes_double_click: bool,
}

struct HeldButton {
    button: MouseButton,
    offset: Point,
}

/// Where the app put the pointer for the last press.
#[derive(Clone, Copy)]
struct PointerPlacement {
    /// Where the user points, without the random offset.
    anchor: Point,
    /// Where the press put the pointer.
    placed: Point,
    /// Where the pointer was before that. Windows can still report such a
    /// position for a moment after the press.
    earlier: [Point; 2],
    /// Where the user last left the pointer. Some input devices and programs
    /// put it back there after the app moved it.
    rest: Point,
    /// Such a known position that was read right after the press, if any.
    late: Option<Point>,
}

impl PointerPlacement {
    /// Whether the pointer can be at `actual` without a movement by the user.
    fn is_known(&self, actual: Point) -> bool {
        actual == self.placed || actual == self.rest || self.earlier.contains(&actual)
    }

    /// Where the user points when the pointer is at `actual`. Every movement
    /// since the last press counts, but the app's own positions do not.
    fn anchor_at(&self, actual: Point) -> Point {
        if self.is_known(actual) {
            return self.anchor;
        }
        // After a late reading it is not certain where the movement began.
        let origin = match self.late {
            Some(late) if distance(actual, late) < distance(actual, self.placed) => late,
            _ => self.placed,
        };
        offset_point(self.anchor, difference(actual, origin))
    }
}

/// A step that belongs to the current pointer position.
#[derive(Clone, Copy)]
pub(crate) struct AtPointer {
    /// Where the pointer was when it was last read before the input.
    pub(crate) seen: Point,
    offset: Point,
    /// Only for a press with a random distance, which moves the pointer.
    last: Option<PointerPlacement>,
}

impl AtPointer {
    fn anchor(&self, actual: Point) -> Point {
        self.last
            .as_ref()
            .map_or(actual, |last| last.anchor_at(actual))
    }

    /// The last two different positions before this press. A press that did not
    /// move the pointer must not push out the one before it.
    fn earlier(&self) -> [Point; 2] {
        let Some(last) = &self.last else {
            return [self.seen; 2];
        };
        let mut earlier = last.earlier;
        for position in [last.placed, self.seen] {
            if position != earlier[0] {
                earlier = [position, earlier[0]];
            }
        }
        earlier
    }

    /// Where the step goes when the pointer is at `actual`.
    fn point(&self, actual: Point) -> Point {
        offset_point(self.anchor(actual), self.offset)
    }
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
    /// The placed step, when it belongs to the pointer position.
    at_pointer: Option<AtPointer>,
    /// That step is a press that moves the pointer.
    moves_pointer: bool,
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
            at_pointer: None,
            moves_pointer: false,
        }
    }

    /// Every run, and every pass of a loop, gets a new position, however short
    /// the wait before it is.
    pub(crate) fn begin_run(&mut self) {
        self.last_press = None;
    }

    /// A step that is a whole double-click never pairs with an earlier click.
    pub(crate) fn begin_step(&mut self, step: &InputStep) {
        if matches!(step, InputStep::Click { clicks: 2, .. }) {
            self.last_press = None;
        }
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
            InputStep::KeyDown { .. } | InputStep::KeyPress { .. } | InputStep::TypeText { .. } => {
                true
            }
            InputStep::MouseDown { button, x, y, .. } | InputStep::Click { button, x, y, .. } => {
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
        self.at_pointer = None;
        self.moves_pointer = false;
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
                let double_click_offset = self.double_click_offset(*button, recorded, now);
                let offset = held_offset
                    .or(double_click_offset)
                    .unwrap_or_else(|| self.random_offset());
                let point = if self.use_current_position {
                    let at_pointer = AtPointer {
                        seen: pointer()?,
                        offset,
                        last: self.pointer,
                    };
                    self.at_pointer = Some(at_pointer);
                    // Without a random distance the app never moves the pointer.
                    self.moves_pointer = self.radius_px > 0;
                    at_pointer.point(at_pointer.seen)
                } else {
                    offset_point(recorded, offset)
                };
                self.held.retain(|held| held.button != *button);
                self.held.push(HeldButton {
                    button: *button,
                    offset,
                });
                self.last_press = Some(Press {
                    button: *button,
                    recorded,
                    offset,
                    at: now,
                    completes_double_click: double_click_offset.is_some(),
                });
                point
            }
            // As with a real mouse, these act wherever the pointer is. Only a
            // press moves it.
            InputStep::MouseUp { button, .. } if self.use_current_position => {
                self.held.retain(|held| held.button != *button);
                self.stay_at(pointer()?)
            }
            InputStep::MouseUp { button, x, y, .. } => {
                let held = self
                    .held
                    .iter()
                    .position(|held| held.button == *button)
                    .map(|index| self.held.remove(index));
                let Some(held) = held else {
                    return Ok(None);
                };
                offset_point((*x, *y), held.offset)
            }
            InputStep::Wheel { .. } if self.use_current_position => self.stay_at(pointer()?),
            InputStep::MouseMove { x, y, .. } | InputStep::Wheel { x, y, .. } => {
                // A drag moves as a whole, so its path keeps the press offset.
                let Some(held) = self.held.last() else {
                    return Ok(None);
                };
                offset_point((*x, *y), held.offset)
            }
            // Playback splits a click step into presses and releases first.
            InputStep::Click { .. }
            | InputStep::KeyDown { .. }
            | InputStep::KeyUp { .. }
            | InputStep::KeyPress { .. }
            | InputStep::TypeText { .. }
            | InputStep::Wait { .. }
            | InputStep::LoopStart { .. }
            | InputStep::LoopEnd { .. }
            | InputStep::SetVariable { .. } => return Ok(None),
        };
        Ok(Some(at_point(step.clone(), point)))
    }

    fn stay_at(&mut self, seen: Point) -> Point {
        self.at_pointer = Some(AtPointer {
            seen,
            offset: (0, 0),
            last: None,
        });
        seen
    }

    /// How to follow the pointer, when the placed step belongs to its position.
    pub(crate) fn at_pointer(&self) -> Option<AtPointer> {
        self.at_pointer
    }

    /// Remembers where a press put the pointer. The pointer is at `settled`
    /// after it.
    ///
    /// `on_screen` gives the point where the pointer stops when a random offset
    /// takes a click past a screen edge. A known earlier position is not a movement
    /// either. Any other point is a movement by the user, which
    /// counts when the next press is placed.
    pub(crate) fn dispatched(
        &mut self,
        press: AtPointer,
        settled: Point,
        on_screen: impl Fn(Point) -> Point,
    ) {
        self.at_pointer = None;
        if !std::mem::take(&mut self.moves_pointer) {
            return;
        }
        let point = press.point(press.seen);
        let mut placement = PointerPlacement {
            anchor: press.anchor(press.seen),
            placed: point,
            earlier: press.earlier(),
            rest: press
                .last
                .filter(|last| last.is_known(press.seen))
                .map_or(press.seen, |last| last.rest),
            late: None,
        };
        // The known positions come first, because a short random distance can
        // put the pointer only one pixel away from them.
        if settled != point {
            if placement.is_known(settled) {
                placement.late = Some(settled);
            }
            placement.placed = [point, on_screen(point)]
                .into_iter()
                .find(|own| placement.late.is_none() && within(settled, *own, 1))
                .map_or_else(|| on_screen(point), |_| settled);
        }
        self.pointer = Some(placement);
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
                    && !press.completes_double_click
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

fn distance(left: Point, right: Point) -> u64 {
    u64::from(left.0.abs_diff(right.0)) + u64::from(left.1.abs_diff(right.1))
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

fn difference(left: Point, right: Point) -> Point {
    (
        left.0.saturating_sub(right.0),
        left.1.saturating_sub(right.1),
    )
}

/// A pointer that never rests is followed this many times before the click.
const MAX_FOLLOWS: usize = 8;

/// Follows the pointer until it has not moved since the target was checked.
/// Returns the step's position and notes the pointer's in `at_pointer`. `check`
/// must refuse a point off the target. It gets both points, because a random
/// offset must not bring a pointer back that the user moved off the target.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn follow_pointer(
    at_pointer: &mut AtPointer,
    mut pointer: impl FnMut() -> Result<Point, String>,
    check: impl Fn(Point) -> Result<(), String>,
) -> Result<Point, String> {
    let mut actual = pointer()?;
    let mut follows = 1;
    loop {
        let placed = at_pointer.point(actual);
        at_pointer.seen = actual;
        check(actual)?;
        if placed != actual {
            check(placed)?;
        }
        let checked = std::mem::replace(&mut actual, pointer()?);
        if actual == checked {
            return Ok(placed);
        }
        if follows == MAX_FOLLOWS {
            check(actual)?;
            return Ok(placed);
        }
        follows += 1;
    }
}

/// The pointer step, at another point.
pub(crate) fn at_point(mut step: InputStep, point: Point) -> InputStep {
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

    /// Ends a step during which the user did not move the pointer.
    fn settled<R: FnMut(u64) -> u64>(variation: &mut RunVariation<R>, actual: Point) {
        let at_pointer = variation.at_pointer().unwrap();
        variation.dispatched(at_pointer, actual, |point| (point.0.max(0), point.1.max(0)));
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
        // A third press starts a new click, however soon it comes.
        assert!(variation.extra_delay(&down(12, 9), 0, at(130), false) > 0);
        placed(&mut variation, &down(12, 9), 130, (0, 0));
        placed(&mut variation, &up(12, 9), 130, (0, 0));
        // So does a press after the double-click time.
        assert!(variation.extra_delay(&down(12, 9), 501, at(130), false) > 0);
        // So is the first press of the next run.
        variation.begin_run();
        assert!(variation.extra_delay(&down(12, 9), 0, at(131), false) > 0);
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
            settled(&mut variation, press);
            // The release does not move the pointer.
            assert_eq!(placed(&mut variation, &up(0, 0), 0, press), press);
            pointer = press;
        }
        variation.begin_run();
        // The user moved it by (197, -63) from where the last click left it.
        let press = placed(&mut variation, &down(0, 0), 0, (300, 40));
        assert_eq!(press, (300, 40));
    }

    #[test]
    fn a_click_after_a_scroll_lands_where_the_user_moved() {
        for radius in [None, Some(5)] {
            let settings = config(|config| {
                config.use_current_position = true;
                config.random_radius_px = radius;
            });
            let mut variation = RunVariation::new(&settings, |max| max / 2);
            placed(&mut variation, &down(0, 0), 0, (100, 100));
            settled(&mut variation, (100, 100));
            placed(&mut variation, &up(0, 0), 0, (100, 100));
            let wheel = InputStep::Wheel {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                delta: 120,
                x: 0,
                y: 0,
            };
            assert_eq!(placed(&mut variation, &wheel, 9, (900, 700)), (900, 700));
            settled(&mut variation, (900, 700));
            let click = placed(&mut variation, &down(0, 0), 900, (900, 700));
            assert_eq!(click, (900, 700));
        }
    }

    #[test]
    fn slow_movement_between_clicks_is_followed_exactly() {
        for radius in [None, Some(5)] {
            let settings = config(|config| {
                config.use_current_position = true;
                config.random_radius_px = radius;
            });
            let mut turn = 0;
            let mut variation = RunVariation::new(&settings, |max| {
                turn += 1;
                max / 2 + turn % 3
            });
            let mut pointer = (100, 100);
            for moved in 1..=50 {
                variation.begin_run();
                pointer.0 += 1;
                let press = placed(&mut variation, &down(0, 0), 0, pointer);
                assert!(within(press, (100 + moved, 100), 3), "{press:?} at {moved}");
                settled(&mut variation, press);
                pointer = press;
            }
        }
    }

    #[test]
    fn fast_movement_and_rounding_do_not_add_up() {
        let settings = config(|config| {
            config.use_current_position = true;
            config.random_radius_px = Some(5);
        });
        // Always 3 pixels right and down, while the user moves 60 per click.
        let mut variation = RunVariation::new(&settings, |max| max / 2 + 3);
        let mut pointer = (0, 0);
        for click in 0..200 {
            variation.begin_run();
            let press = placed(&mut variation, &down(0, 0), 0, pointer);
            assert_eq!(press, (click * 60 + 3, 3));
            settled(&mut variation, press);
            placed(&mut variation, &up(0, 0), 0, press);
            pointer = (press.0 + 60, press.1);
        }

        // A still pointer that lands a pixel short stays put.
        let mut variation = RunVariation::new(&settings, |max| max / 2);
        let mut pointer = (50, 50);
        for _ in 0..20 {
            variation.begin_run();
            assert_eq!(placed(&mut variation, &down(0, 0), 0, pointer), (50, 50));
            pointer = (49, 49);
            settled(&mut variation, pointer);
            placed(&mut variation, &up(0, 0), 0, pointer);
        }
    }

    #[test]
    fn a_move_after_a_late_reading_counts_from_the_nearest_own_position() {
        let settings = config(|config| {
            config.use_current_position = true;
            config.random_radius_px = Some(20);
        });
        // The pointer really stayed at (100, 100), or only the reading was late.
        for (moved_to, expected) in [((103, 100), (123, 100)), ((123, 100), (123, 100))] {
            // Draws the right edge of the circle, so the offset is (20, 0).
            let mut turn = 0;
            let mut variation = RunVariation::new(&settings, |max| {
                turn += 1;
                if turn % 2 == 1 {
                    max
                } else {
                    max / 2
                }
            });
            let press = placed(&mut variation, &down(0, 0), 0, (100, 100));
            assert_eq!(press, (120, 100));
            settled(&mut variation, (100, 100));
            variation.begin_run();
            assert_eq!(
                placed(&mut variation, &down(0, 0), 0, moved_to),
                expected,
                "{moved_to:?}"
            );
        }
    }

    #[test]
    fn a_move_during_the_click_is_not_taken_for_a_screen_edge() {
        let settings = config(|config| config.use_current_position = true);
        let mut variation = RunVariation::new(&settings, |max| max);
        placed(&mut variation, &down(0, 0), 0, (100, 100));
        settled(&mut variation, (140, 100));
        placed(&mut variation, &up(0, 0), 0, (140, 100));
        assert_eq!(
            placed(&mut variation, &down(0, 0), 0, (140, 100)),
            (140, 100)
        );
    }

    #[test]
    fn a_move_shorter_than_the_random_distance_is_still_a_user_move() {
        let settings = config(|config| {
            config.use_current_position = true;
            config.random_radius_px = Some(100);
        });
        // Draws the middle of the range, so the offset is zero.
        let mut variation = RunVariation::new(&settings, |max| max / 2);
        placed(&mut variation, &down(0, 0), 0, (100, 100));
        settled(&mut variation, (180, 100));
        placed(&mut variation, &up(0, 0), 0, (180, 100));
        variation.begin_run();
        assert_eq!(
            placed(&mut variation, &down(0, 0), 0, (180, 100)),
            (180, 100)
        );
    }

    #[test]
    fn a_pointer_stopped_by_a_screen_edge_is_not_a_user_move() {
        let settings = config(|config| {
            config.use_current_position = true;
            config.random_radius_px = Some(5);
        });
        let mut variation = RunVariation::new(&settings, |max| max / 2 - 3);
        assert_eq!(placed(&mut variation, &down(0, 0), 0, (1, 50)), (-2, 47));
        settled(&mut variation, (0, 47));
        placed(&mut variation, &up(0, 0), 0, (0, 47));
        variation.begin_run();
        assert_eq!(placed(&mut variation, &down(0, 0), 0, (0, 47)), (-2, 47));
    }

    /// Follows the pointer for a press at `point` that was placed at `seen`.
    fn follow(
        point: Point,
        seen: Point,
        pointer: impl FnMut() -> Result<Point, String>,
        check: impl Fn(Point) -> Result<(), String>,
    ) -> Result<(Point, Point), String> {
        let mut at_pointer = AtPointer {
            seen,
            offset: difference(point, seen),
            last: None,
        };
        let point = follow_pointer(&mut at_pointer, pointer, check)?;
        Ok((point, at_pointer.seen))
    }

    #[test]
    fn a_random_offset_never_brings_the_pointer_back_into_the_target() {
        let check = |point: Point| {
            if point.0 < 500 {
                Ok(())
            } else {
                Err("off target".to_string())
            }
        };
        // The user is 60 pixels off the target, and the offset would undo that.
        assert!(follow((480, 0), (560, 0), || Ok((560, 0)), check).is_err());
        assert!(follow((400, 0), (480, 0), || Ok((560, 0)), check).is_err());
        // An offset may not leave the target either.
        assert!(follow((510, 0), (480, 0), || Ok((480, 0)), check).is_err());
        assert_eq!(
            follow((470, 0), (480, 0), || Ok((490, 0)), check),
            Ok(((480, 0), (490, 0)))
        );
    }

    #[test]
    fn the_target_is_checked_again_after_every_move() {
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            Ok((reads.get().min(3) * 10, 0))
        };
        let checked = std::cell::RefCell::new(Vec::new());
        let check = |point| {
            checked.borrow_mut().push(point);
            Ok(())
        };
        assert_eq!(follow((0, 0), (0, 0), read, check), Ok(((30, 0), (30, 0))));
        assert_eq!(*checked.borrow(), [(10, 0), (20, 0), (30, 0)]);

        // A pointer that never rests fails the run only when it leaves the target.
        for (edge, allowed) in [(100, true), (9, false)] {
            let mut x = 0;
            let read = || {
                x += 1;
                Ok((x, 0))
            };
            let check = |point: Point| {
                if point.0 < edge {
                    Ok(())
                } else {
                    Err("off target".to_string())
                }
            };
            let result = follow((0, 0), (0, 0), read, check);
            assert_eq!(result.is_ok(), allowed);
        }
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
