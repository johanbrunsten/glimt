//! Pages as pictures for a printer (D-040).
//!
//! A page is drawn by the same engine as on screen, on a thread of its own,
//! and handed over in strips from the top of the paper and down. Whoever
//! prints takes one strip at a time, so a page never has to fit in memory.

use crate::cancel::CancelToken;
use crate::engine::{Area, EngineError, PageSize, PixelRect, PreparedPage, RgbaImage};
use crate::worker::{guarded, Shared};
use std::ops::Range;
use std::sync::mpsc::{sync_channel, Receiver, Sender, SyncSender};
use std::sync::{Mutex, PoisonError};

/// Dots per inch. Text is sharper with more, but pictures in colour are not,
/// and they are what takes room on the way to the printer.
const COLOUR: u32 = 300;
const GREY: u32 = 600;
/// For the preview in the system's dialog.
const PREVIEW: u32 = 110;
/// Enough to see whether there is any colour on a page.
const PROBE: u32 = 72;
/// The largest piece rendered at once: a whole A4 page in grey.
const STRIP_PIXELS: u64 = 40_000_000;
/// Larger sheets than this (A2 in grey) get half the detail.
const PAGE_PIXELS: f64 = 150_000_000.0;
/// Channels that differ less than this look grey.
const TINT: u8 = 6;

/// Where a page goes on the paper, in points from the top left corner of
/// what the printer can print on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// At most 1: a page is made smaller to fit, but never larger.
    pub scale: f32,
    /// A quarter turn anticlockwise.
    pub turned: bool,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Placement {
    /// In the middle, turned if the page is then larger. `None` if either
    /// has no size.
    pub fn new(page: PageSize, room: PageSize) -> Option<Self> {
        let sides = [page.width, page.height, room.width, room.height];
        if !sides.iter().all(|side| side.is_finite() && *side > 0.0) {
            return None;
        }
        let fit = |width: f32, height: f32| (room.width / width).min(room.height / height).min(1.0);
        let (straight, across) = (fit(page.width, page.height), fit(page.height, page.width));
        let turned = across > straight * 1.01;
        let (scale, width, height) = if turned {
            (across, page.height * across, page.width * across)
        } else {
            (straight, page.width * straight, page.height * straight)
        };
        Some(Self {
            scale,
            turned,
            left: (room.width - width) / 2.0,
            top: (room.height - height) / 2.0,
            width,
            height,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Preview,
    /// With the resolution of the printer, if it is known.
    Paper(Option<u32>),
}

impl Detail {
    /// Whole dots of the printer become one, or lines get uneven.
    fn dpi(self, limit: u32) -> u32 {
        match self {
            Self::Preview => PREVIEW,
            Self::Paper(Some(printer)) if printer > 0 => printer / printer.div_ceil(limit),
            Self::Paper(_) => limit,
        }
    }
}

/// A part of a page, without the white around it.
#[derive(Clone, PartialEq)]
pub struct Strip {
    /// Left, top, right and bottom, as in [`Placement`].
    pub area: Area,
    pub width: u32,
    pub height: u32,
    /// One byte for each pixel, or else three: red, green and blue. Rows from
    /// the top, without padding.
    pub grey: bool,
    pub pixels: Vec<u8>,
}

pub(crate) struct Request {
    page: usize,
    room: PageSize,
    detail: Detail,
    cancel: CancelToken,
    strips: SyncSender<Result<Strip, EngineError>>,
}

/// Draws pages of one document for a printer. The document stays open until
/// this is dropped, also if its worker goes before.
pub struct PagePrinter {
    requests: Sender<Request>,
    current: Mutex<CancelToken>,
}

impl PagePrinter {
    pub(crate) fn new(requests: Sender<Request>) -> Self {
        Self {
            requests,
            current: Mutex::new(CancelToken::default()),
        }
    }

    /// The strips of a page, as they become ready; none if it is empty. An
    /// error is the last. Dropping this stops the page.
    pub fn page(&self, page: usize, room: PageSize, detail: Detail) -> Strips {
        // None waits in line: the drawing goes on when one has been taken.
        let (strips, receiver) = sync_channel(0);
        let cancel = CancelToken::default();
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = cancel.clone();
        let sent = self.requests.send(Request {
            page,
            room,
            detail,
            cancel: cancel.clone(),
            strips,
        });
        Strips {
            receiver,
            cancel,
            gone: sent.is_err(),
        }
    }

    /// Stops the page being drawn.
    pub fn cancel(&self) {
        let current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        current.cancel();
    }
}

impl Drop for PagePrinter {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub struct Strips {
    receiver: Receiver<Result<Strip, EngineError>>,
    cancel: CancelToken,
    gone: bool,
}

impl Iterator for Strips {
    type Item = Result<Strip, EngineError>;

    fn next(&mut self) -> Option<Self::Item> {
        if std::mem::take(&mut self.gone) {
            return Some(Err(EngineError::Cancelled));
        }
        self.receiver.recv().ok()
    }
}

impl Drop for Strips {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// The body of the printer's thread. Ends when the [`PagePrinter`] is gone.
pub(crate) fn print_thread(shared: &Shared, requests: &Receiver<Request>) {
    while let Ok(request) = requests.recv() {
        let result = shared
            .page_to_print(request.page)
            .and_then(|page| guarded(|| draw(&*page, &request)));
        if let Err(e) = result {
            let _ = request.strips.send(Err(e));
        }
    }
}

fn draw(page: &dyn PreparedPage, request: &Request) -> Result<(), EngineError> {
    let cancel = &request.cancel;
    let place = Placement::new(page.size(), request.room)
        .ok_or_else(|| EngineError::Render("no room on the paper".into()))?;
    let scale = |dpi: u32| place.scale * dpi as f32 / 72.0;
    let mut dpi = PREVIEW;
    if request.detail != Detail::Preview {
        let probe = scale(PROBE);
        let small = page.render(probe, page.size().pixels(probe), cancel)?;
        let coloured = small.pixels.as_chunks::<4>().0.iter().any(|p| tinted(p));
        dpi = request.detail.dpi(if coloured { COLOUR } else { GREY });
        let inch = |points: f32| f64::from(points) / 72.0 * f64::from(dpi);
        if inch(place.width) * inch(place.height) > PAGE_PIXELS {
            dpi = dpi.div_ceil(2);
        }
    }
    let scale = scale(dpi);
    let whole = page.size().pixels(scale);
    if page.shares_picture(scale, false) {
        page.unpack(scale, cancel)?;
    }
    let (width, height) = if place.turned {
        (whole.height, whole.width)
    } else {
        (whole.width, whole.height)
    };
    let rows = u32::try_from(STRIP_PIXELS / u64::from(width)).unwrap_or(u32::MAX);
    let rows = rows.clamp(1, height);
    let mut top = 0;
    while top < height {
        let end = (top + rows).min(height);
        let area = if place.turned {
            // The right edge of the page is at the top of the paper.
            PixelRect {
                x: whole.width - end,
                y: 0,
                width: end - top,
                height: whole.height,
            }
        } else {
            PixelRect {
                x: 0,
                y: top,
                width: whole.width,
                height: end - top,
            }
        };
        let image = page.render(scale, area, cancel)?;
        let sheet = Sheet {
            image: &image,
            turned: place.turned,
        };
        if let Some((columns, lines)) = sheet.inked() {
            let x = |pixel: u32| place.left + place.width * pixel as f32 / width as f32;
            let y = |pixel: u32| place.top + place.height * (top + pixel) as f32 / height as f32;
            let area = (
                x(columns.start),
                y(lines.start),
                x(columns.end),
                y(lines.end),
            );
            let strip = sheet.cut(columns, lines, area);
            drop(image);
            if request.strips.send(Ok(strip)).is_err() {
                return Err(EngineError::Cancelled);
            }
        }
        top = end;
    }
    Ok(())
}

/// Whether a pixel would lose its colour in grey.
fn tinted(pixel: &[u8]) -> bool {
    let (r, g, b) = (pixel[0], pixel[1], pixel[2]);
    r.max(g).max(b) - r.min(g).min(b) > TINT
}

/// A rendered part of a page, as it lies on the paper.
struct Sheet<'a> {
    image: &'a RgbaImage,
    turned: bool,
}

impl Sheet<'_> {
    fn size(&self) -> (u32, u32) {
        if self.turned {
            (self.image.height, self.image.width)
        } else {
            (self.image.width, self.image.height)
        }
    }

    /// Red, green, blue and alpha of a row, from the left.
    fn row(&self, y: u32) -> impl DoubleEndedIterator<Item = &[u8]> + ExactSizeIterator {
        let width = self.image.width as usize;
        let (first, step) = if self.turned {
            (width - 1 - y as usize, width)
        } else {
            (y as usize * width, 1)
        };
        let count = self.size().0 as usize;
        (0..count).map(move |x| {
            let at = (first + x * step) * 4;
            &self.image.pixels[at..at + 4]
        })
    }

    /// The columns and rows with anything but white.
    fn inked(&self) -> Option<(Range<u32>, Range<u32>)> {
        let (width, height) = self.size();
        let ink = |pixel: &&[u8]| pixel[..3] != [255; 3];
        let (mut left, mut right) = (width, 0);
        let (mut top, mut bottom) = (height, 0);
        for y in 0..height {
            // Only what can make the area larger is looked at.
            if let Some(x) = self.row(y).position(|p| ink(&p)) {
                left = left.min(x as u32);
                let after = self.row(y).rev().position(|p| ink(&p)).unwrap_or(0);
                right = right.max(width - after as u32);
                top = top.min(y);
                bottom = y + 1;
            }
        }
        (top < bottom).then_some((left..right, top..bottom))
    }

    fn cut(&self, columns: Range<u32>, lines: Range<u32>, area: Area) -> Strip {
        let (width, height) = (columns.end - columns.start, lines.end - lines.start);
        let part = |y: u32| {
            let row = self.row(y).skip(columns.start as usize);
            row.take(width as usize)
        };
        let grey = !lines.clone().any(|y| part(y).any(tinted));
        let size = width as usize * height as usize;
        let mut pixels = Vec::with_capacity(if grey { size } else { size * 3 });
        for y in lines {
            for p in part(y) {
                if grey {
                    let [r, g, b] = [p[0], p[1], p[2]].map(u32::from);
                    // The weights add up to 256, so white stays white.
                    pixels.push(((r * 77 + g * 150 + b * 29) >> 8) as u8);
                } else {
                    pixels.extend_from_slice(&p[..3]);
                }
            }
        }
        Strip {
            area,
            width,
            height,
            grey,
            pixels,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn size(width: f32, height: f32) -> PageSize {
        PageSize { width, height }
    }

    fn placed(page: PageSize, room: PageSize) -> Placement {
        Placement::new(page, room).unwrap_or(Placement {
            scale: 0.0,
            turned: false,
            left: 0.0,
            top: 0.0,
            width: 0.0,
            height: 0.0,
        })
    }

    #[test]
    fn pages_shrink_to_fit_but_never_grow() {
        let small = placed(size(200.0, 300.0), size(600.0, 800.0));
        assert_eq!((small.scale, small.turned), (1.0, false));
        assert_eq!((small.left, small.top), (200.0, 250.0));
        let large = placed(size(1200.0, 1600.0), size(600.0, 800.0));
        assert_eq!((large.scale, large.left, large.top), (0.5, 0.0, 0.0));
    }

    #[test]
    fn wide_pages_are_turned_when_that_makes_them_larger() {
        let wide = placed(size(842.0, 595.0), PageSize::A4);
        assert_eq!((wide.scale, wide.turned), (1.0, true));
        assert_eq!((wide.width, wide.height), (595.0, 842.0));
        // Small enough either way.
        assert!(!placed(size(300.0, 200.0), PageSize::A4).turned);
    }

    #[test]
    fn nothing_fits_without_room() {
        assert_eq!(Placement::new(PageSize::A4, size(0.0, 10.0)), None);
        assert_eq!(Placement::new(size(0.0, 10.0), PageSize::A4), None);
    }

    #[test]
    fn dots_of_the_printer_are_not_split() {
        let dpi = |printer, limit| Detail::Paper(printer).dpi(limit);
        assert_eq!((dpi(None, GREY), dpi(None, COLOUR)), (600, 300));
        assert_eq!((dpi(Some(1200), GREY), dpi(Some(1200), COLOUR)), (600, 300));
        assert_eq!((dpi(Some(720), GREY), dpi(Some(720), COLOUR)), (360, 240));
        assert_eq!((dpi(Some(203), GREY), dpi(Some(203), COLOUR)), (203, 203));
    }

    /// Three wide and two high: a black, a red and a white one over whites.
    fn picture() -> RgbaImage {
        let mut pixels = vec![255; 24];
        pixels[..8].copy_from_slice(&[0, 0, 0, 255, 200, 0, 0, 255]);
        RgbaImage {
            width: 3,
            height: 2,
            pixels,
        }
    }

    #[test]
    fn white_is_left_out_and_colour_is_kept() {
        let image = picture();
        let sheet = Sheet {
            image: &image,
            turned: false,
        };
        assert_eq!(sheet.inked(), Some((0..2, 0..1)));
        let area = (0.0, 0.0, 2.0, 1.0);
        let strip = sheet.cut(0..2, 0..1, area);
        assert_eq!(
            (strip.grey, &*strip.pixels),
            (false, &[0, 0, 0, 200, 0, 0][..])
        );
        let strip = sheet.cut(0..1, 0..2, area);
        assert_eq!((strip.grey, &*strip.pixels), (true, &[0, 255][..]));
    }

    #[test]
    fn a_turned_page_has_its_right_edge_up() {
        let image = picture();
        let sheet = Sheet {
            image: &image,
            turned: true,
        };
        assert_eq!(sheet.size(), (2, 3));
        // White, red and black, from the top along the left edge.
        assert_eq!(sheet.inked(), Some((0..1, 1..3)));
        let strip = sheet.cut(0..1, 1..3, (0.0, 0.0, 1.0, 1.0));
        assert_eq!(strip.pixels, [200, 0, 0, 0, 0, 0]);
    }
}
