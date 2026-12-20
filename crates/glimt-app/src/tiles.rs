//! Rendered pieces of pages as textures, with a fixed memory budget.
//!
//! Pages are split into a grid of tiles at every zoom, so a page costs no
//! more memory than what is visible of it. A small *preview* of the whole
//! page is one tile at a low scale.

use eframe::egui::{Context, TextureHandle, TextureId, TextureOptions};
use eframe::epaint::{Color32, ColorImage};
use glimt_core::{PageSize, PixelRect, RenderJob, RgbaImage};
use std::collections::HashMap;

/// Side of a tile in pixels. Smaller tiles repeat more work per page, larger
/// ones leave less to do in parallel and take longer to cancel (D-011).
pub const TILE: u32 = 1024;
/// Longest side of a preview in pixels.
const PREVIEW: f32 = 512.0;
/// Texture memory for tiles and previews. A 5K window needs 59 MB; what is
/// left is for pages just outside it. The whole app then stays within its
/// 500 MB (D-012).
pub const BUDGET: usize = 96 * 1024 * 1024;

/// The job for a page's preview.
pub fn preview(page: usize, size: PageSize) -> RenderJob {
    let scale = PREVIEW / size.width.max(size.height);
    RenderJob::new(page, scale, size.pixels(scale))
}

/// The job for a page's thumbnail, at most `side` pixels wide and high.
pub fn thumbnail(page: usize, size: PageSize, side: f32) -> RenderJob {
    let scale = side / size.width.max(size.height);
    RenderJob::new(page, scale, size.pixels(scale))
}

/// The tiles of a page `whole` pixels large that overlap the pixel range
/// `x.0..x.1`, `y.0..y.1`.
pub fn grid(whole: PixelRect, x: (f64, f64), y: (f64, f64)) -> impl Iterator<Item = PixelRect> {
    let range = |(from, to): (f64, f64), length: u32| {
        // `as` saturates, also for what lies before the page.
        let from = from.max(0.0) as u32;
        if from >= length {
            return 0..0;
        }
        let first = from / TILE;
        let end = (to.max(0.0).ceil() as u32).min(length).div_ceil(TILE);
        first..end
    };
    let columns = range(x, whole.width);
    range(y, whole.height).flat_map(move |row| {
        columns.clone().map(move |column| PixelRect {
            x: column * TILE,
            y: row * TILE,
            width: TILE.min(whole.width - column * TILE),
            height: TILE.min(whole.height - row * TILE),
        })
    })
}

pub fn bytes(job: &RenderJob) -> usize {
    job.area.width as usize * job.area.height as usize * 4
}

struct Entry {
    texture: TextureHandle,
    last_used: u64,
}

/// Least recently used cache of textures.
#[derive(Default)]
pub struct TileCache {
    entries: HashMap<RenderJob, Entry>,
    bytes: usize,
    frame: u64,
}

impl TileCache {
    /// Marks the tile as used in this frame. Returns whether it exists.
    pub fn touch(&mut self, job: &RenderJob) -> bool {
        let frame = self.frame;
        match self.entries.get_mut(job) {
            Some(entry) => {
                entry.last_used = frame;
                true
            }
            None => false,
        }
    }

    pub fn texture(&self, job: &RenderJob) -> Option<TextureId> {
        self.entries.get(job).map(|e| e.texture.id())
    }

    pub fn insert(&mut self, ctx: &Context, job: RenderJob, image: &RgbaImage) {
        let dims = [image.width as usize, image.height as usize];
        // Pages are opaque, so premultiplied equals unmultiplied.
        let image = ColorImage::from_rgba_premultiplied(dims, &image.pixels);
        self.insert_image(ctx, job, image);
    }

    fn insert_image(&mut self, ctx: &Context, job: RenderJob, image: ColorImage) {
        let entry = Entry {
            texture: ctx.load_texture("tile", image, TextureOptions::LINEAR),
            last_used: self.frame,
        };
        if self.entries.insert(job, entry).is_none() {
            self.bytes += bytes(&job);
        }
    }

    /// Ends the frame: drops the least recently used tiles over budget, but
    /// never any that were used in this frame.
    pub fn end_frame(&mut self, budget: usize) {
        if self.bytes > budget {
            let mut old: Vec<_> = self
                .entries
                .iter()
                .filter(|(_, e)| e.last_used < self.frame)
                .map(|(job, e)| (e.last_used, *job))
                .collect();
            old.sort_unstable_by_key(|(used, _)| *used);
            for (_, job) in old {
                if self.bytes <= budget {
                    break;
                }
                self.entries.remove(&job);
                self.bytes -= bytes(&job);
            }
        }
        self.frame += 1;
    }

    /// Drops everything but the tiles that `keep` accepts.
    pub fn retain(&mut self, keep: impl Fn(&RenderJob) -> bool) {
        self.entries.retain(|job, _| keep(job));
        self.bytes = self.entries.keys().map(bytes).sum();
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    #[cfg(test)]
    pub fn insert_blank(&mut self, ctx: &Context, job: RenderJob) {
        self.insert_image(ctx, job, ColorImage::filled([1, 1], Color32::WHITE));
    }
}

/// Paper, shown where nothing is rendered yet.
pub const PAPER: Color32 = Color32::WHITE;

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: PixelRect = PixelRect {
        x: 0,
        y: 0,
        width: 2200,
        height: 3100,
    };

    #[test]
    fn grid_covers_exactly_the_range() {
        let all: Vec<_> = grid(WHOLE, (-1e9, 1e9), (-1e9, 1e9)).collect();
        assert_eq!(all.len(), 3 * 4);
        let area: u32 = all.iter().map(|t| t.width * t.height).sum();
        assert_eq!(area, 2200 * 3100);
        let last = all[11];
        assert_eq!(
            (last.x, last.y, last.width, last.height),
            (2048, 3072, 152, 28)
        );

        let some: Vec<_> = grid(WHOLE, (1023.0, 1024.5), (1024.0, 2048.0)).collect();
        assert_eq!(some.len(), 2);
        assert!(some.iter().all(|t| t.y == 1024));
        assert_eq!(grid(WHOLE, (0.0, 10.0), (-500.0, -1.0)).count(), 0);
        assert_eq!(grid(WHOLE, (0.0, 10.0), (3100.0, 4000.0)).count(), 0);
    }

    #[test]
    fn a_preview_is_one_tile() {
        let a0 = PageSize {
            width: 3370.0,
            height: 2384.0,
        };
        let job = preview(3, a0);
        assert_eq!(job.page, 3);
        assert_eq!((job.area.width, job.area.height), (512, 362));
        assert_eq!(grid(job.area, (0.0, 1e9), (0.0, 1e9)).count(), 1);
    }

    #[test]
    fn evicts_the_least_recently_used_but_not_what_is_on_screen() {
        let ctx = Context::default();
        let mut cache = TileCache::default();
        let job = |page| {
            let area = PixelRect {
                width: TILE,
                height: TILE,
                ..WHOLE
            };
            RenderJob::new(page, 1.0, area)
        };
        let one = bytes(&job(0));
        for page in 0..4 {
            cache.insert_blank(&ctx, job(page));
            cache.end_frame(10 * one);
        }
        assert_eq!(cache.bytes(), 4 * one);
        // Page 0 is the oldest but was just used.
        assert!(cache.touch(&job(0)));
        cache.end_frame(2 * one);
        let left = |c: &TileCache| -> Vec<usize> {
            (0..4).filter(|p| c.texture(&job(*p)).is_some()).collect()
        };
        assert_eq!(left(&cache), [0, 3]);
        // Over budget, but all of it is in use.
        assert!(cache.touch(&job(0)) && cache.touch(&job(3)));
        cache.end_frame(0);
        assert_eq!(left(&cache), [0, 3]);
        cache.end_frame(0);
        assert_eq!(cache.bytes(), 0);
    }
}
