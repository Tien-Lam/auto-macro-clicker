//! Some fonts, such as Consolas, draw a slash or a dot inside a zero. The engine
//! reads those zeros as 8, 6, @ or e, so the mark is erased before it reads.

/// Fainter pixels are not part of a letter.
const MIN_DARKNESS: u8 = 32;
/// Letter heights, in enlarged pixels, whose inside is worth looking at.
const HEIGHTS: std::ops::RangeInclusive<usize> = 12..=400;
/// The slash of a zero climbs at least 0.55 pixels per column, even in text of 12
/// pixels. The middle bar of a small B or 8 climbs less than 0.4.
const MIN_CLIMB: f32 = 0.45;

/// Erases the mark inside every zero that has one. `grey` is dark text on white.
/// Stops early when cancelled.
pub(super) fn open_zeros(grey: &mut [u8], width: usize, cancelled: &dyn Fn() -> bool) {
    let height = grey.len() / width;
    let mut seen = vec![false; grey.len()];
    let mut blot = Vec::new();
    for start in 0..grey.len() {
        if seen[start] || 255 - grey[start] < MIN_DARKNESS {
            continue;
        }
        if cancelled() {
            return;
        }
        // Everything that touches, however faintly.
        seen[start] = true;
        blot.clear();
        blot.push(start);
        let mut next = 0;
        while next < blot.len() {
            let (x, y) = (blot[next] % width, blot[next] / width);
            next += 1;
            for near_y in y.saturating_sub(1)..(y + 2).min(height) {
                for near_x in x.saturating_sub(1)..(x + 2).min(width) {
                    let at = near_y * width + near_x;
                    if !seen[at] && 255 - grey[at] >= MIN_DARKNESS {
                        seen[at] = true;
                        blot.push(at);
                    }
                }
            }
        }
        let darkest = blot.iter().map(|at| 255 - grey[*at]).max().unwrap_or(0);
        let blot = Shape::new(&blot, width);
        if !HEIGHTS.contains(&blot.height) {
            continue;
        }
        // Small gaps are grey, and neighbours touch faintly: both only show when
        // just the darker pixels count as ink.
        for eighths in [2, 3, 4, 5, 6] {
            let limit = (darkest as u32 * eighths / 8) as u8;
            let solid = blot.pick(|at| 255 - grey[at] > limit);
            for letter in solid.parts(true) {
                if cancelled() {
                    return;
                }
                for at in letter.mark_in_zero(|at| 255 - grey[at] > limit) {
                    grey[at] = 255;
                }
            }
        }
    }
}

/// Some pixels of the picture, as a grid over the box around them.
struct Shape {
    /// Position of the top left corner, and the width of the whole picture.
    corner: usize,
    stride: usize,
    width: usize,
    height: usize,
    filled: Vec<bool>,
}

impl Shape {
    /// `pixels` must not be empty.
    fn new(pixels: &[usize], stride: usize) -> Self {
        let (mut left, mut right, mut top, mut bottom) = (usize::MAX, 0, usize::MAX, 0);
        for at in pixels {
            let (x, y) = (at % stride, at / stride);
            (left, right) = (left.min(x), right.max(x));
            (top, bottom) = (top.min(y), bottom.max(y));
        }
        let (width, height) = (right - left + 1, bottom - top + 1);
        let mut filled = vec![false; width * height];
        for at in pixels {
            filled[(at / stride - top) * width + at % stride - left] = true;
        }
        Self {
            corner: top * stride + left,
            stride,
            width,
            height,
            filled,
        }
    }
    fn picture_position(&self, at: usize) -> usize {
        self.corner + at / self.width * self.stride + at % self.width
    }
    fn pixels(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.filled.len())
            .filter(|at| self.filled[*at])
            .map(|at| self.picture_position(at))
    }
    fn pick(&self, keep: impl Fn(usize) -> bool) -> Self {
        let mut picked = Self {
            filled: self.filled.clone(),
            ..*self
        };
        for at in 0..picked.filled.len() {
            picked.filled[at] = picked.filled[at] && keep(self.picture_position(at));
        }
        picked
    }
    /// Splits into parts that touch, also across corners when `diagonal`.
    fn parts(&self, diagonal: bool) -> Vec<Self> {
        let mut left_over = self.filled.clone();
        let mut parts = Vec::new();
        for start in 0..left_over.len() {
            if !std::mem::take(&mut left_over[start]) {
                continue;
            }
            let mut part = vec![start];
            let mut next = 0;
            while next < part.len() {
                let (x, y) = (part[next] % self.width, part[next] / self.width);
                next += 1;
                for near_y in y.saturating_sub(1)..(y + 2).min(self.height) {
                    for near_x in x.saturating_sub(1)..(x + 2).min(self.width) {
                        let at = near_y * self.width + near_x;
                        if (diagonal || near_x == x || near_y == y)
                            && std::mem::take(&mut left_over[at])
                        {
                            part.push(at);
                        }
                    }
                }
            }
            let part: Vec<_> = part.iter().map(|at| self.picture_position(*at)).collect();
            parts.push(Self::new(&part, self.stride));
        }
        parts
    }

    /// The pixels to erase when this is the ring of a zero with a mark in it.
    /// `ink` tells whether any pixel of the picture is dark enough to be ink.
    fn mark_in_zero(&self, ink: impl Fn(usize) -> bool) -> Vec<usize> {
        let (width, height) = (self.width, self.height);
        // Narrower than ©, wider than a crossed line.
        if !HEIGHTS.contains(&height) || width * 20 < height * 7 || width * 10 > height * 9 {
            return Vec::new();
        }
        let mut gaps = Self {
            filled: self.filled.iter().map(|filled| !filled).collect(),
            ..*self
        }
        .parts(false);
        let own = (self.corner % self.stride, self.corner / self.stride);
        let inside = |gap: &Self| {
            let (x, y) = (gap.corner % self.stride, gap.corner / self.stride);
            x > own.0
                && y > own.1
                && x + gap.width < own.0 + width
                && y + gap.height < own.1 + height
        };
        // A zero bulges outwards all around. An 8, & or % does not.
        let outside = gaps.iter().filter(|gap| !inside(gap));
        let mut solid = vec![true; width * height];
        for at in outside.flat_map(|gap| gap.pixels().collect::<Vec<_>>()) {
            let (x, y) = (at % self.stride - own.0, at / self.stride - own.1);
            solid[y * width + x] = false;
        }
        let area = solid.iter().filter(|solid| **solid).count();
        if !bulges(&solid, width) || area * 100 > width * height * 93 {
            return Vec::new();
        }
        let speck = (width * height / 200).max(1);
        gaps.retain(|gap| inside(gap) && gap.pixels().count() > speck);
        let marked = match &gaps[..] {
            // A dot or a short slash that does not touch the ring.
            [gap] => gap.pixels().any(&ink),
            // A slash from the lower left to the upper right.
            [first, second] => {
                let (a, b) = (first.middle(), second.middle());
                let (upper, lower) = if a.1 < b.1 {
                    (first, second)
                } else {
                    (second, first)
                };
                (a.0 - b.0) * (a.1 - b.1) > 0.0
                    && climb_between(upper, lower).is_some_and(|climb| climb > MIN_CLIMB)
            }
            _ => false,
        };
        if !marked {
            return Vec::new();
        }
        oval(&gaps)
    }
    fn middle(&self) -> (f32, f32) {
        let (mut x, mut y, mut count) = (0, 0, 0);
        for at in self.pixels() {
            (x, y, count) = (x + at % self.stride, y + at / self.stride, count + 1);
        }
        (x as f32 / count as f32, y as f32 / count as f32)
    }
}

/// How steeply the ink between two gaps rises to the right, in pixels per column.
/// None when no two columns show both gaps, as in a %.
fn climb_between(upper: &Shape, lower: &Shape) -> Option<f32> {
    let row = |at: usize| at / upper.stride;
    let middles: Vec<(f32, f32)> = (upper.corner % upper.stride..)
        .take(upper.width)
        .filter_map(|x| {
            let above = upper.pixels().filter(|at| at % upper.stride == x).max()?;
            let below = lower.pixels().filter(|at| at % upper.stride == x).min()?;
            Some((x as f32, (row(above) + row(below)) as f32 / 2.0))
        })
        .collect();
    let count = middles.len() as f32;
    let x = middles.iter().map(|middle| middle.0).sum::<f32>() / count;
    let y = middles.iter().map(|middle| middle.1).sum::<f32>() / count;
    let spread: f32 = middles.iter().map(|middle| (middle.0 - x).powi(2)).sum();
    let fall: f32 = middles.iter().map(|m| (m.0 - x) * (m.1 - y)).sum();
    (middles.len() > 1).then(|| -fall / spread)
}

/// Whether the rows grow longer down to the middle and shorter after it, give or
/// take a pixel. An 8 has a waist there.
fn bulges(solid: &[bool], width: usize) -> bool {
    let height = solid.len() / width;
    let slack = 1 + width / 20;
    let length = |y: usize| (0..width).filter(|x| solid[y * width + x]).count();
    let grows = |rows: &mut dyn Iterator<Item = usize>| {
        let mut longest = 0;
        rows.map(length).all(|length| {
            longest = longest.max(length);
            length + slack >= longest
        })
    };
    grows(&mut (0..height / 2)) && grows(&mut (height / 2..height).rev())
}

/// Every pixel inside the oval that the gaps are part of.
fn oval(gaps: &[Shape]) -> Vec<usize> {
    let Some(stride) = gaps.first().map(|gap| gap.stride) else {
        return Vec::new();
    };
    let mut points: Vec<(i64, i64)> = gaps
        .iter()
        .flat_map(Shape::pixels)
        .map(|at| ((at % stride) as i64, (at / stride) as i64))
        .collect();
    // The ends of a slash hide two corners. Left there, they make the zero a 6.
    // A zero is the same on both sides, so the other corners show their shape.
    let sides = points.iter().map(|point| point.0);
    let sum = sides.clone().min().unwrap_or(0) + sides.max().unwrap_or(0);
    let mirrored: Vec<_> = points.iter().map(|(x, y)| (sum - x, *y)).collect();
    points.extend(mirrored);
    points.sort_unstable();
    let turn = |a: (i64, i64), b: (i64, i64), c: (i64, i64)| {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    };
    let half = |points: &mut dyn Iterator<Item = (i64, i64)>| {
        let mut hull: Vec<(i64, i64)> = Vec::new();
        for point in points {
            while hull.len() > 1 && turn(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0 {
                hull.pop();
            }
            hull.push(point);
        }
        hull.pop();
        hull
    };
    let mut hull = half(&mut points.iter().copied());
    hull.extend(half(&mut points.iter().rev().copied()));
    let (left, right) = (points[0].0, points[points.len() - 1].0);
    let top = points.iter().map(|point| point.1).min().unwrap_or(0);
    let bottom = points.iter().map(|point| point.1).max().unwrap_or(0);
    let mut inside = Vec::new();
    for y in top..=bottom {
        for x in left..=right {
            let edges = hull.iter().zip(hull.iter().cycle().skip(1));
            if edges.into_iter().all(|(a, b)| turn(*a, *b, (x, y)) >= 0) {
                inside.push(y as usize * stride + x as usize);
            }
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: i32 = 60;
    /// Draws every pixel that `ink` picks, by its distance from the middle.
    fn picture(ink: impl Fn(f32, f32) -> bool) -> Vec<u8> {
        let pixel = |at: i32| {
            let (x, y) = (at % SIDE - SIDE / 2, at / SIDE - SIDE / 2);
            if ink(x as f32, y as f32) {
                40
            } else {
                255
            }
        };
        (0..SIDE * SIDE).map(pixel).collect()
    }
    fn ring(x: f32, y: f32, (width, height): (f32, f32)) -> bool {
        let oval = |w: f32, h: f32| (x / w).powi(2) + (y / h).powi(2) <= 1.0;
        oval(width, height) && !oval(width - 4.0, height - 4.0)
    }
    const ZERO: (f32, f32) = (12.0, 20.0);

    #[test]
    fn a_slash_or_dot_in_a_zero_is_erased() {
        let plain = picture(|x, y| ring(x, y, ZERO));
        let slash = |x: f32, y: f32| (y + 1.6 * x).abs() < 3.0 && x.abs() < 9.0 && y.abs() < 15.0;
        let dot = |x: f32, y: f32| x.abs() < 3.0 && y.abs() < 5.0;
        for mark in [&slash as &dyn Fn(f32, f32) -> bool, &dot] {
            let mut marked = picture(|x, y| ring(x, y, ZERO) || mark(x, y));
            assert_ne!(marked, plain);
            open_zeros(&mut marked, SIDE as usize, &|| false);
            let different = marked.iter().zip(&plain).filter(|(a, b)| a != b).count();
            assert!(different < 20, "{different} pixels differ");
        }
    }
    #[test]
    fn other_shapes_stay_as_they_are() {
        let eight =
            |x: f32, y: f32| ring(x, y - 9.0, (11.0, 11.0)) || ring(x * 1.1, y + 9.0, (11.0, 11.0));
        // A bar straight through the middle.
        let theta = |x: f32, y: f32| ring(x, y, ZERO) || (x.abs() < 10.0 && y.abs() < 2.0);
        let copyright = |x: f32, y: f32| ring(x, y, (20.0, 20.0)) || (x.abs() + y.abs() < 6.0);
        let percent = |x: f32, y: f32| {
            ring(x + 8.0, y + 9.0, (8.0, 9.0))
                || ring(x - 8.0, y - 9.0, (8.0, 9.0))
                || (y + 1.6 * x).abs() < 2.0
        };
        let block = |x: f32, y: f32| x.abs() < 8.0 && y.abs() < 14.0;
        let shapes: [&dyn Fn(f32, f32) -> bool; 6] = [
            &|x, y| ring(x, y, ZERO),
            &eight,
            &theta,
            &copyright,
            &percent,
            &block,
        ];
        for (index, shape) in shapes.iter().enumerate() {
            let before = picture(shape);
            let mut after = before.clone();
            open_zeros(&mut after, SIDE as usize, &|| false);
            assert!(before == after, "shape {index} changed");
        }
        open_zeros(&mut [], 1, &|| false);
        open_zeros(&mut [0; 9], 3, &|| false);
    }
}
