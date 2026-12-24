//! Finds a reference picture in a captured frame.
//!
//! The answer is the one an exhaustive scan gives. The first position, in rows
//! from the top left, whose summed RGB difference is within the threshold
//! decides that the picture is there. A low threshold already accepts spots
//! beside the picture, so the place is the most similar position that overlaps
//! that first one.
//! Most positions are ruled out without comparing their pixels. The difference
//! between the colour sums of two areas is never more than the summed
//! difference of their pixels, so the sums of a grid of tiles give a lower
//! bound on the error of a position. Coarse tiles are tried first, then finer
//! ones, and the pixels only when no bound rules the position out.
use crate::visual::{MatchResult, Raster};

/// Tile sums and pixels one search may compare, roughly ten seconds of work.
/// The macro acts on the captured frame, so a longer search would judge a
/// screen that may have changed. Reaching it is an error, never a negative
/// match.
const MATCH_BUDGET: u64 = 4_000_000_000;
/// Extra work to find the most similar place once there is a match, roughly
/// one second. Reaching it keeps the best place so far: the picture was found.
const PLACE_BUDGET: u64 = 400_000_000;
/// Work between two cancellation checks during the comparisons.
const CANCEL_INTERVAL: u64 = 65_536;
/// The finest tiles are 4 to 7 pixels wide and high, or the whole reference
/// where that is smaller, so their channel sums fit in 16 bits.
const FINEST_TILE: usize = 4;
/// Each coarser level joins this many tiles in each direction.
const LEVEL_FACTOR: usize = 4;
/// Pixel bytes compared between two checks against the error limit.
const PIXEL_CHUNK_BYTES: usize = 256;
const MAX_PIXEL_DIFFERENCE: u32 = 255 * 3;

type Sum = [u32; 4];

pub(crate) fn match_reference(
    frame: &Raster,
    reference: &Raster,
    threshold: u8,
    cancelled: &dyn Fn() -> bool,
) -> Result<MatchResult, String> {
    search(
        frame,
        reference,
        threshold,
        MATCH_BUDGET,
        PLACE_BUDGET,
        cancelled,
    )
}

fn search(
    frame: &Raster,
    reference: &Raster,
    threshold: u8,
    budget: u64,
    place_budget: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<MatchResult, String> {
    let pixels = frame.rect.validate()?;
    if frame.rgba.len() != pixels * 4 {
        return Err("capture returned invalid pixel data".into());
    }
    let frame_picture = Picture::new(frame);
    let reference_picture = Picture::new(reference);
    let (w, h) = (reference_picture.width, reference_picture.height);
    if w > frame_picture.width || h > frame_picture.height {
        return Err("reference is larger than the search area".into());
    }
    let full_error = 255 * 3 * w as u64 * h as u64;
    let limit = (100 - u64::from(threshold)) * full_error / 100;
    let mut matcher = Matcher::new(frame_picture, reference_picture, limit as u32)?;
    let mut work = Work {
        done: 0,
        next_check: 0,
        budget,
        cancelled,
    };
    for y in 0..=frame_picture.height - h {
        matcher.move_to_row(y, &work)?;
        for x in 0..=frame_picture.width - w {
            if let Some(error) = matcher.error_at(x, y, &mut work)? {
                let first = Found { x, y, error };
                let Found { x, y, error } = matcher.best_near(first, place_budget, &mut work)?;
                return Ok(MatchResult {
                    matched: true,
                    similarity_percent: Some(100.0 - f64::from(error) * 100.0 / full_error as f64),
                    x: Some(frame.rect.x + x as i32),
                    y: Some(frame.rect.y + y as i32),
                });
            }
        }
    }
    Ok(MatchResult {
        matched: false,
        similarity_percent: None,
        x: None,
        y: None,
    })
}

#[derive(Clone, Copy)]
struct Found {
    x: usize,
    y: usize,
    error: u32,
}

struct Work<'a> {
    done: u64,
    next_check: u64,
    budget: u64,
    cancelled: &'a dyn Fn() -> bool,
}
impl Work<'_> {
    fn check_cancelled(&self) -> Result<(), String> {
        if (self.cancelled)() {
            return Err("visual evaluation cancelled".into());
        }
        Ok(())
    }
    #[inline]
    fn add(&mut self, amount: usize) -> Result<(), String> {
        self.done += amount as u64;
        if self.done >= self.next_check {
            self.check_cancelled()?;
            if self.done > self.budget {
                return Err(
                    "visual search budget exceeded; use a smaller region or reference".into(),
                );
            }
            self.next_check = self.done + CANCEL_INTERVAL;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Picture<'a> {
    width: usize,
    height: usize,
    rgba: &'a [u8],
}
impl<'a> Picture<'a> {
    fn new(raster: &'a Raster) -> Self {
        Self {
            width: raster.rect.width as usize,
            height: raster.rect.height as usize,
            rgba: &raster.rgba,
        }
    }
    /// The bytes of `width` pixels of row `y`, starting at column `x`.
    fn row(&self, x: usize, y: usize, width: usize) -> &'a [u8] {
        let start = (y * self.width + x) * 4;
        &self.rgba[start..start + width * 4]
    }
}

struct Matcher<'a> {
    frame: Picture<'a>,
    reference: Picture<'a>,
    limit: u32,
    opaque: OpaqueAreas,
    coarse: Vec<Level<u32>>,
    finest: Level<u16>,
    /// Lower bounds for the tile rows of the last level that was tried, and
    /// room for those of the next one.
    row_bounds: Vec<u32>,
    next_row_bounds: Vec<u32>,
}
impl<'a> Matcher<'a> {
    fn new(frame: Picture<'a>, reference: Picture<'a>, limit: u32) -> Result<Self, String> {
        let mut grid = Grid::finest(&reference);
        let finest = Level::new(&frame, &reference, grid)?;
        let mut coarse = Vec::new();
        while let Some(coarser) = grid.coarser() {
            coarse.push(Level::new(&frame, &reference, coarser)?);
            grid = coarser;
        }
        coarse.reverse();
        let rows = finest.grid.rows;
        Ok(Self {
            frame,
            reference,
            limit,
            opaque: OpaqueAreas::new(frame.width),
            coarse,
            finest,
            row_bounds: vec![0; rows],
            next_row_bounds: vec![0; rows],
        })
    }

    fn move_to_row(&mut self, y: usize, work: &Work) -> Result<(), String> {
        self.opaque.move_to_row(&self.frame, &self.reference, y);
        for level in &mut self.coarse {
            level.move_to_row(&self.frame, y, work)?;
        }
        self.finest.move_to_row(&self.frame, y, work)
    }

    /// The summed RGB difference at a position, or `None` when it is over the
    /// limit or the position covers pixels that were not captured.
    #[inline]
    fn error_at(&mut self, x: usize, y: usize, work: &mut Work) -> Result<Option<u32>, String> {
        work.add(1)?;
        if !self.opaque.contains(x, self.reference.width) {
            return Ok(None);
        }
        if self.first_pixels_exceed_limit(x, y, work)? {
            return Ok(None);
        }
        let mut bound = 0;
        let mut bound_rows = 1;
        self.row_bounds[0] = 0;
        macro_rules! refine {
            ($level:expr) => {
                let level = $level;
                let previous = &self.row_bounds[..bound_rows];
                let next = &mut self.next_row_bounds;
                match level.refine(x, y, self.limit, bound, previous, next, work)? {
                    Some(refined) => bound = refined,
                    None => return Ok(None),
                }
                bound_rows = level.grid.rows;
                std::mem::swap(&mut self.row_bounds, &mut self.next_row_bounds);
            };
        }
        for level in &self.coarse {
            refine!(level);
        }
        refine!(&self.finest);
        self.compare_pixels(x, y, bound, &self.row_bounds[..bound_rows], work)
    }

    /// The most similar position that overlaps `first`, the earliest of equals.
    /// Every position before `first` is over the limit, so the scan goes on
    /// from there, and each better position lowers the limit for the rest.
    fn best_near(&mut self, first: Found, budget: u64, work: &mut Work) -> Result<Found, String> {
        let (w, h) = (self.reference.width, self.reference.height);
        let left = (first.x + 1).saturating_sub(w);
        let right = (first.x + w - 1).min(self.frame.width - w);
        let bottom = (first.y + h - 1).min(self.frame.height - h);
        work.budget = work.done + budget;
        let mut best = first;
        for y in first.y..=bottom {
            self.move_to_row(y, work)?;
            let start = if y == first.y { first.x + 1 } else { left };
            for x in start..=right {
                if best.error == 0 {
                    return Ok(best);
                }
                self.limit = best.error - 1;
                match self.error_at(x, y, work) {
                    Ok(Some(error)) => best = Found { x, y, error },
                    Ok(None) => {}
                    Err(error) => {
                        work.check_cancelled()?;
                        return if work.done > work.budget {
                            Ok(best)
                        } else {
                            Err(error)
                        };
                    }
                }
            }
        }
        Ok(best)
    }

    /// Fine patterns can have the same tile sums and different pixels. With a
    /// strict threshold, a few pixels are enough to rule those out.
    #[inline]
    fn first_pixels_exceed_limit(
        &self,
        x: usize,
        y: usize,
        work: &mut Work,
    ) -> Result<bool, String> {
        let width = self.reference.width.min(PIXEL_CHUNK_BYTES / 4);
        if width as u32 * MAX_PIXEL_DIFFERENCE <= self.limit {
            return Ok(false);
        }
        work.add(width)?;
        let captured = self.frame.row(x, y, width);
        let expected = self.reference.row(0, 0, width);
        Ok(byte_difference(captured, expected) > self.limit)
    }

    /// Replace the bound of each tile row by the error of its pixels until the
    /// total passes the limit or every pixel has been compared.
    fn compare_pixels(
        &self,
        x: usize,
        y: usize,
        bound: u32,
        row_bounds: &[u32],
        work: &mut Work,
    ) -> Result<Option<u32>, String> {
        let width = self.reference.width;
        let tile_height = self.finest.grid.tile_height;
        let mut error = 0;
        let mut remaining = bound;
        for row in 0..self.reference.height {
            if row % tile_height == 0 {
                remaining -= row_bounds.get(row / tile_height).copied().unwrap_or(0);
            }
            let captured = self.frame.row(x, y + row, width);
            let expected = self.reference.row(0, row, width);
            for (a, b) in captured
                .chunks(PIXEL_CHUNK_BYTES)
                .zip(expected.chunks(PIXEL_CHUNK_BYTES))
            {
                work.add(a.len() / 4)?;
                error += byte_difference(a, b);
                if error > self.limit {
                    return Ok(None);
                }
            }
            // The rows of a tile only replace its bound once all are compared.
            if (row + 1) % tile_height == 0 && error + remaining > self.limit {
                return Ok(None);
            }
        }
        Ok(Some(error))
    }
}

/// Both sides are opaque here, so the alpha bytes add nothing.
fn byte_difference(a: &[u8], b: &[u8]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum()
}

/// Finds positions that cover pixels which were not captured, such as the gaps
/// between monitors.
struct OpaqueAreas {
    /// Opaque pixels directly above and including the last row, by column.
    heights: Vec<usize>,
    /// Columns in a row, ending at each column, that are opaque over the
    /// height of the reference.
    widths: Vec<usize>,
    next_row: usize,
}
impl OpaqueAreas {
    fn new(width: usize) -> Self {
        Self {
            heights: vec![0; width],
            widths: vec![0; width],
            next_row: 0,
        }
    }
    fn move_to_row(&mut self, frame: &Picture, reference: &Picture, y: usize) {
        while self.next_row < y + reference.height {
            let row = frame.row(0, self.next_row, frame.width);
            for (height, pixel) in self.heights.iter_mut().zip(row.chunks_exact(4)) {
                *height = if pixel[3] == 255 { *height + 1 } else { 0 };
            }
            self.next_row += 1;
        }
        let mut run = 0;
        for (width, height) in self.widths.iter_mut().zip(&self.heights) {
            run = if *height >= reference.height {
                run + 1
            } else {
                0
            };
            *width = run;
        }
    }
    #[inline]
    fn contains(&self, x: usize, width: usize) -> bool {
        self.widths[x + width - 1] >= width
    }
}

/// Equal tiles from the top left of the reference. Pixels to the right of and
/// below the grid have no bound and are only compared one by one.
#[derive(Clone, Copy)]
struct Grid {
    columns: usize,
    rows: usize,
    tile_width: usize,
    tile_height: usize,
}
impl Grid {
    fn finest(reference: &Picture) -> Self {
        // Counts that divide evenly leave more coarser levels to try first.
        let tiles = |size: usize| {
            let count = (size / FINEST_TILE).max(1);
            let mut unit = 1;
            while unit < 64 && unit * LEVEL_FACTOR <= count {
                unit *= LEVEL_FACTOR;
            }
            count - count % unit
        };
        let (columns, rows) = (tiles(reference.width), tiles(reference.height));
        Self {
            columns,
            rows,
            tile_width: reference.width / columns,
            tile_height: reference.height / rows,
        }
    }
    fn coarser(&self) -> Option<Self> {
        let join = |count: usize, size: usize| {
            if count.is_multiple_of(LEVEL_FACTOR) {
                (count / LEVEL_FACTOR, size * LEVEL_FACTOR)
            } else {
                (count, size)
            }
        };
        let (columns, tile_width) = join(self.columns, self.tile_width);
        let (rows, tile_height) = join(self.rows, self.tile_height);
        (columns != self.columns || rows != self.rows).then_some(Self {
            columns,
            rows,
            tile_width,
            tile_height,
        })
    }
}

/// The channel sums of one grid, for the reference and around the current row
/// of the frame. `T` holds one channel sum of a tile.
struct Level<T> {
    grid: Grid,
    reference: Vec<[T; 4]>,
    /// Tile sums for every column of the last `kept_rows` frame rows. Row `y`
    /// is stored at `y % kept_rows`. In a row, the sums that start a whole
    /// number of tiles apart are neighbours, because a position needs those.
    sums: Vec<[T; 4]>,
    kept_rows: usize,
    /// How many tiles fit next to each other in a frame row.
    tiles_across: usize,
    /// Sums of single columns over the height of a tile.
    columns: Vec<Sum>,
    next_row: usize,
}
trait ChannelSum: Copy + Default {
    fn store(sum: Sum) -> [Self; 4];
    fn difference(self, other: Self) -> u32;
}
impl ChannelSum for u16 {
    fn store(sum: Sum) -> [Self; 4] {
        sum.map(|channel| channel as u16)
    }
    #[inline]
    fn difference(self, other: Self) -> u32 {
        self.abs_diff(other).into()
    }
}
impl ChannelSum for u32 {
    fn store(sum: Sum) -> [Self; 4] {
        sum
    }
    #[inline]
    fn difference(self, other: Self) -> u32 {
        self.abs_diff(other)
    }
}
/// RGB with the alpha byte left out.
fn channels(pixel: &[u8]) -> Sum {
    [
        u32::from(pixel[0]),
        u32::from(pixel[1]),
        u32::from(pixel[2]),
        0,
    ]
}
fn slide(sum: &mut Sum, add: Sum, remove: Sum) {
    for channel in 0..4 {
        sum[channel] = sum[channel] + add[channel] - remove[channel];
    }
}
impl<T: ChannelSum> Level<T> {
    fn new(frame: &Picture, reference: &Picture, grid: Grid) -> Result<Self, String> {
        let mut tiles = Vec::with_capacity(grid.columns * grid.rows);
        for row in 0..grid.rows {
            for column in 0..grid.columns {
                let mut sum = [0; 4];
                for y in 0..grid.tile_height {
                    let pixels = reference.row(
                        column * grid.tile_width,
                        row * grid.tile_height + y,
                        grid.tile_width,
                    );
                    for pixel in pixels.chunks_exact(4) {
                        slide(&mut sum, channels(pixel), [0; 4]);
                    }
                }
                tiles.push(T::store(sum));
            }
        }
        let kept_rows = (grid.rows - 1) * grid.tile_height + 1;
        let tiles_across = frame.width / grid.tile_width;
        // Tall references on wide frames keep many rows.
        let length = kept_rows * tiles_across * grid.tile_width;
        let mut sums = Vec::new();
        sums.try_reserve_exact(length).map_err(|_| {
            "not enough memory for this visual search; use a smaller region or reference"
        })?;
        sums.resize(length, [T::default(); 4]);
        Ok(Self {
            grid,
            reference: tiles,
            sums,
            kept_rows,
            tiles_across,
            columns: vec![[0; 4]; frame.width],
            next_row: 0,
        })
    }

    /// Compute the tile sums that positions in frame row `y` need.
    fn move_to_row(&mut self, frame: &Picture, y: usize, work: &Work) -> Result<(), String> {
        while self.next_row < y + self.kept_rows {
            work.check_cancelled()?;
            self.add_row(frame);
        }
        Ok(())
    }

    fn add_row(&mut self, frame: &Picture) {
        let (y, height) = (self.next_row, self.grid.tile_height);
        if y == 0 {
            for row in 0..height {
                let pixels = frame.row(0, row, frame.width);
                for (sum, pixel) in self.columns.iter_mut().zip(pixels.chunks_exact(4)) {
                    slide(sum, channels(pixel), [0; 4]);
                }
            }
        } else {
            let above = frame.row(0, y - 1, frame.width).chunks_exact(4);
            let below = frame.row(0, y + height - 1, frame.width).chunks_exact(4);
            for ((sum, above), below) in self.columns.iter_mut().zip(above).zip(below) {
                slide(sum, channels(below), channels(above));
            }
        }
        let width = self.grid.tile_width;
        let row_length = self.tiles_across * width;
        let start = y % self.kept_rows * row_length;
        let sums = &mut self.sums[start..start + row_length];
        let mut sum = [0; 4];
        for column in &self.columns[..width] {
            slide(&mut sum, *column, [0; 4]);
        }
        sums[0] = T::store(sum);
        let (mut offset, mut tile) = (0, 0);
        for (left, right) in self.columns.iter().zip(&self.columns[width..]) {
            slide(&mut sum, *right, *left);
            offset += 1;
            if offset == width {
                (offset, tile) = (0, tile + 1);
            }
            sums[offset * self.tiles_across + tile] = T::store(sum);
        }
        self.next_row += 1;
    }

    /// Replace a coarser level's bounds by this level's, one coarser tile row
    /// at a time, and return the new total, or `None` once it is over the
    /// limit.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn refine(
        &self,
        x: usize,
        y: usize,
        limit: u32,
        mut bound: u32,
        coarser: &[u32],
        row_bounds: &mut [u32],
        work: &mut Work,
    ) -> Result<Option<u32>, String> {
        let joined = self.grid.rows / coarser.len();
        let row_length = self.tiles_across * self.grid.tile_width;
        let column = x % self.grid.tile_width * self.tiles_across + x / self.grid.tile_width;
        for (joined_row, coarser_bound) in coarser.iter().enumerate() {
            bound -= coarser_bound;
            let first_row = joined_row * joined;
            let joined_bounds = &mut row_bounds[first_row..first_row + joined];
            for (row, row_bound) in (first_row..).zip(joined_bounds) {
                let stored = (y + row * self.grid.tile_height) % self.kept_rows;
                let sums = &self.sums[stored * row_length + column..][..self.grid.columns];
                let start = row * self.grid.columns;
                let reference = &self.reference[start..start + self.grid.columns];
                *row_bound = reference
                    .as_flattened()
                    .iter()
                    .zip(sums.as_flattened())
                    .map(|(a, b)| a.difference(*b))
                    .sum();
                bound += *row_bound;
                work.add(self.grid.columns)?;
            }
            if bound > limit {
                return Ok(None);
            }
        }
        Ok(Some(bound))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual::Rect;
    use std::cell::Cell;

    fn raster(width: usize, height: usize, pixel: impl FnMut(usize) -> [u8; 4]) -> Raster {
        Raster {
            rect: Rect {
                x: -5,
                y: 10,
                width: width as u32,
                height: height as u32,
            },
            rgba: (0..width * height).flat_map(pixel).collect(),
        }
    }
    fn pixels(pixels: &[[u8; 4]]) -> Raster {
        raster(pixels.len(), 1, |index| pixels[index])
    }
    fn crop(source: &Raster, x: usize, y: usize, width: usize, height: usize) -> Raster {
        let source = Picture::new(source);
        raster(width, height, |index| {
            let pixel = source.row(x + index % width, y + index / width, 1);
            [pixel[0], pixel[1], pixel[2], 255]
        })
    }
    /// A small repeatable generator (xorshift).
    struct Random(u64);
    impl Random {
        fn below(&mut self, end: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 32) as usize % end
        }
    }
    /// The definition of a match: compare every pixel at every position.
    fn exhaustive(frame: &Raster, reference: &Raster, threshold: u8) -> Option<(i32, i32, f64)> {
        let (f, r) = (Picture::new(frame), Picture::new(reference));
        let full = (255 * 3 * r.width * r.height) as u64;
        let mut matches = Vec::new();
        for y in 0..=f.height - r.height {
            for x in 0..=f.width - r.width {
                let mut error = 0u64;
                let mut opaque = true;
                for row in 0..r.height {
                    let captured = f.row(x, y + row, r.width).chunks_exact(4);
                    for (a, b) in captured.zip(r.row(0, row, r.width).chunks_exact(4)) {
                        opaque &= a[3] == 255;
                        for channel in 0..3 {
                            error += u64::from(a[channel].abs_diff(b[channel]));
                        }
                    }
                }
                if opaque && error * 100 <= (100 - u64::from(threshold)) * full {
                    matches.push((x, y, error));
                }
            }
        }
        let &(first_x, first_y, _) = matches.first()?;
        let (x, y, error) = matches
            .into_iter()
            .filter(|(x, y, _)| x.abs_diff(first_x) < r.width && y - first_y < r.height)
            .min_by_key(|(_, _, error)| *error)?;
        Some((
            frame.rect.x + x as i32,
            frame.rect.y + y as i32,
            100.0 - error as f64 * 100.0 / full as f64,
        ))
    }

    #[test]
    fn exact_translation_negative_threshold_and_cancellation() {
        let reference = pixels(&[[100, 100, 100, 255]]);
        let frame = pixels(&[[0, 0, 0, 255], [100, 100, 100, 255]]);
        let result = match_reference(&frame, &reference, 100, &|| false).unwrap();
        assert!(result.matched);
        assert_eq!(result.x, Some(-4));
        assert_eq!(result.similarity_percent, Some(100.0));
        let frame = pixels(&[[90, 90, 90, 255]]);
        assert!(
            !match_reference(&frame, &reference, 97, &|| false)
                .unwrap()
                .matched
        );
        assert!(
            match_reference(&frame, &reference, 96, &|| false)
                .unwrap()
                .matched
        );
        assert!(match_reference(&frame, &reference, 96, &|| true).is_err());
        assert!(
            !match_reference(&pixels(&[[100, 100, 100, 0]]), &reference, 1, &|| false)
                .unwrap()
                .matched
        );
    }

    #[test]
    fn agrees_with_an_exhaustive_search() {
        let mut random = Random(88_172_645_463_325_252);
        let (mut found, mut missing) = (0, 0);
        for case in 0..600 {
            let (width, height) = (1 + random.below(40), 1 + random.below(40));
            let levels = 2 + random.below(30);
            let holes = case % 5 == 0;
            let frame = raster(width, height, |_| {
                let mut value = || (random.below(levels) * 255 / (levels - 1)) as u8;
                let colour = [value(), value(), value()];
                let alpha = if holes && random.below(50) == 0 {
                    0
                } else {
                    255
                };
                [colour[0], colour[1], colour[2], alpha]
            });
            let (w, h) = (1 + random.below(width), 1 + random.below(height));
            let (x, y) = (random.below(width - w + 1), random.below(height - h + 1));
            let mut reference = crop(&frame, x, y, w, h);
            let noise = 1 + random.below(120);
            for pixel in reference.rgba.chunks_exact_mut(4) {
                for channel in &mut pixel[..3] {
                    *channel = channel.saturating_add(random.below(noise) as u8);
                }
            }
            let threshold = 1 + random.below(100) as u8;
            let result = match_reference(&frame, &reference, threshold, &|| false).unwrap();
            let expected = exhaustive(&frame, &reference, threshold);
            assert_eq!(result.matched, expected.is_some(), "case {case}");
            assert_eq!(result.x, expected.map(|e| e.0), "case {case}");
            assert_eq!(result.y, expected.map(|e| e.1), "case {case}");
            assert_eq!(
                result.similarity_percent,
                expected.map(|e| e.2),
                "case {case}"
            );
            if result.matched {
                found += 1;
            } else {
                missing += 1;
            }
        }
        assert!(
            found > 100 && missing > 100,
            "{found} found, {missing} missing"
        );
    }

    /// A white full-HD page with lines of dark marks.
    fn page(seed: u64) -> Raster {
        let mut random = Random(seed);
        let (width, height) = (1920, 1080);
        let mut page = raster(width, height, |_| [255; 4]);
        for line in (4..height - 14).step_by(18) {
            for mark in (0..width - 8).step_by(4) {
                let (top, tall) = (line + random.below(6), 1 + random.below(8));
                for y in top..top + tall {
                    let start = (y * width + mark + random.below(2)) * 4;
                    page.rgba[start..start + 8]
                        .copy_from_slice(&[40, 40, 40, 255, 40, 40, 40, 255]);
                }
            }
        }
        page
    }

    #[test]
    fn a_whole_screen_search_finishes_without_the_picture() {
        let screen = page(1);
        let missing = raster(32, 32, |_| [0, 0, 0, 255]);
        let result = match_reference(&screen, &missing, 95, &|| false).unwrap();
        assert!(!result.matched);
        let corner = crop(&screen, 0, 980, 1920, 100);
        let present = crop(&screen, 1888, 1048, 32, 32);
        let result = match_reference(&corner, &present, 100, &|| false).unwrap();
        assert_eq!((result.x, result.y), (Some(1883), Some(78)));
    }

    #[test]
    fn agrees_with_an_exhaustive_search_for_large_and_thin_references() {
        let screen = page(1);
        let other = page(2);
        for (w, h) in [(70, 66), (128, 9), (3, 130), (1, 200), (200, 1)] {
            let frame = crop(&screen, 40, 30, w + 25, h + 20);
            let near = crop(&frame, 17, 11, w, h);
            let missing = crop(&other, 300, 200, w, h);
            for reference in [near, missing] {
                for threshold in [100, 95, 85, 75] {
                    let result = match_reference(&frame, &reference, threshold, &|| false).unwrap();
                    let found = result.matched.then(|| {
                        (
                            result.x.unwrap(),
                            result.y.unwrap(),
                            result.similarity_percent.unwrap(),
                        )
                    });
                    assert_eq!(
                        found,
                        exhaustive(&frame, &reference, threshold),
                        "{w}x{h} at {threshold}%"
                    );
                }
            }
        }
    }

    #[test]
    fn rules_out_positions_with_little_work() {
        // A detailed picture of a similar page needs less than a tenth of the
        // pixel comparisons.
        let frame = crop(&page(1), 0, 0, 480, 270);
        let missing = crop(&page(2), 700, 300, 64, 64);
        let positions = 417 * 207;
        let result = search(&frame, &missing, 95, positions * 64 * 64 / 10, 0, &|| false).unwrap();
        assert!(!result.matched);

        // The two phases of a checkerboard have equal tile sums everywhere.
        let checks = |width: usize, height: usize, period: usize| {
            raster(width, height, |index| {
                let light = (index % width / period + index / width / period).is_multiple_of(2);
                let value = if light { 255 } else { 0 };
                [value, value, value, 255]
            })
        };
        let result = search(
            &checks(480, 270, 1),
            &checks(64, 64, 2),
            100,
            positions * 100,
            0,
            &|| false,
        )
        .unwrap();
        assert!(!result.matched);
    }

    #[test]
    fn stops_at_the_first_check_that_reports_cancellation() {
        let screen = page(1);
        let missing = crop(&page(2), 700, 300, 64, 64);
        for stop_at in [1, 2, 100, 400] {
            let checks = Cell::new(0);
            let error = match_reference(&screen, &missing, 95, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= stop_at
            })
            .unwrap_err();
            assert!(error.contains("cancelled"));
            assert_eq!(checks.get(), stop_at);
        }
    }

    #[test]
    fn an_exhausted_budget_is_an_error_not_a_mismatch() {
        let screen = page(1);
        let missing = crop(&page(2), 700, 300, 32, 32);
        let error = search(&screen, &missing, 95, 100_000, 0, &|| false).unwrap_err();
        assert!(error.contains("budget exceeded"));
    }

    /// A picture of a button with a shaded face on a plain window.
    fn button(frame: (usize, usize), at: (usize, usize), size: usize) -> Raster {
        raster(frame.0, frame.1, |index| {
            let (x, y) = (index % frame.0, index / frame.0);
            if x < at.0 || y < at.1 || x >= at.0 + size || y >= at.1 + size {
                return [240, 240, 240, 255];
            }
            let shade = ((x - at.0 + 2 * (y - at.1)) * 160 / (3 * size)) as u8;
            [30 + shade, 90, 200 - shade, 255]
        })
    }

    #[test]
    fn a_low_threshold_still_gives_the_place_of_the_picture() {
        let frame = button((200, 150), (90, 60), 32);
        let reference = crop(&frame, 90, 60, 32, 32);
        for threshold in [100, 95, 80, 60, 50] {
            let result = match_reference(&frame, &reference, threshold, &|| false).unwrap();
            assert_eq!(
                (result.x, result.y, result.similarity_percent),
                (Some(85), Some(70), Some(100.0)),
                "{threshold}%"
            );
        }
        // A picture further on, that does not overlap the first match, is not taken.
        let mut two = button((200, 150), (20, 20), 32);
        for (pixel, other) in two.rgba.chunks_exact_mut(4).zip(frame.rgba.chunks_exact(4)) {
            if pixel[0] == 240 {
                pixel.copy_from_slice(other);
            } else {
                pixel[1] += 9;
            }
        }
        let result = match_reference(&two, &reference, 80, &|| false).unwrap();
        assert_eq!((result.x, result.y), (Some(15), Some(30)));
    }

    #[test]
    fn a_spent_place_budget_keeps_the_match_but_cancelling_does_not() {
        let frame = button((200, 150), (90, 60), 32);
        let reference = crop(&frame, 90, 60, 32, 32);
        let result = search(&frame, &reference, 80, MATCH_BUDGET, 0, &|| false).unwrap();
        assert!(result.matched);
        assert!(result.similarity_percent.unwrap() >= 80.0);
        let checks = Cell::new(0);
        let count = |stop_at| {
            checks.set(0);
            let checks = &checks;
            move || {
                checks.set(checks.get() + 1);
                checks.get() >= stop_at
            }
        };
        match_reference(&frame, &reference, 80, &count(usize::MAX)).unwrap();
        let last = checks.get();
        assert!(match_reference(&frame, &reference, 80, &count(last)).is_err());
    }
}
