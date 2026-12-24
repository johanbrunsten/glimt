//! The print dialog of Windows, and the way from there to the printer
//! (D-040). Both on a thread of their own, as the dialog does not return until
//! it is closed.

use crate::print::{Job, Phase};
use crate::strings;
use glimt_core::{Detail, PageSize, Strip};
use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{
    CreateDCW, DeleteDC, GetDeviceCaps, SetStretchBltMode, StretchDIBits, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, COLORONCOLOR, DIB_RGB_COLORS, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY,
    RGBQUAD, SRCCOPY, VERTRES,
};
use windows::Win32::Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::Controls::Dialogs::{
    PrintDlgExW, PD_CURRENTPAGE, PD_HIDEPRINTTOFILE, PD_NOSELECTION, PD_PAGENUMS, PD_RESULT_PRINT,
    PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGEXW, PRINTPAGERANGE, START_PAGE_GENERAL,
};

/// Ranges of pages that can be typed in the dialog.
const RANGES: usize = 32;

/// Shows the dialog over `window`. The rest happens in the background.
pub fn start(job: Arc<Job>, window: isize) -> Result<(), String> {
    let body = move || {
        // SAFETY: undone below, on the same thread. The dialog needs it.
        let ready = unsafe { OleInitialize(None) };
        let result = run(&job, window);
        if ready.is_ok() {
            // SAFETY: the other half of the call above.
            unsafe { OleUninitialize() };
        }
        job.set_phase(Phase::Ended(result));
    };
    let thread = std::thread::Builder::new().name("glimt-printing".into());
    thread.spawn(body).map(|_| ()).map_err(|e| e.to_string())
}

fn run(job: &Job, window: isize) -> Result<(), String> {
    let chosen = match &job.output {
        Some(_) => Some((Device::pdf()?, (0..job.pages).collect())),
        None => ask(job, window)?,
    };
    match chosen {
        Some((device, pages)) => print(job, &device, &pages),
        None => Ok(()),
    }
}

/// A printer with its settings, as GDI draws on it.
struct Device(HDC);

impl Device {
    /// Windows' own printer that makes files.
    fn pdf() -> Result<Self, String> {
        // SAFETY: the names are constants that end with a zero.
        let device = unsafe {
            CreateDCW(
                PCWSTR::null(),
                w!("Microsoft Print to PDF"),
                PCWSTR::null(),
                None,
            )
        };
        if device.is_invalid() {
            return Err("there is no Microsoft Print to PDF".into());
        }
        Ok(Self(device))
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

/// Shows the dialog. Returns the printer and the pages (from 0), or `None` if
/// the reader does not want to print after all.
fn ask(job: &Job, window: isize) -> Result<Option<(Device, Vec<usize>)>, String> {
    let last = u32::try_from(job.pages).unwrap_or(u32::MAX).max(1);
    let mut ranges = [PRINTPAGERANGE {
        nFromPage: 1,
        nToPage: last,
    }; RANGES];
    let mut dialog = PRINTDLGEXW {
        lStructSize: size_of::<PRINTDLGEXW>() as u32,
        hwndOwner: HWND(window as *mut _),
        Flags: PD_RETURNDC | PD_USEDEVMODECOPIESANDCOLLATE | PD_NOSELECTION | PD_HIDEPRINTTOFILE,
        nPageRanges: 1,
        nMaxPageRanges: RANGES as u32,
        lpPageRanges: ranges.as_mut_ptr(),
        nMinPage: 1,
        nMaxPage: last,
        nCopies: 1,
        nStartPage: START_PAGE_GENERAL,
        ..Default::default()
    };
    // SAFETY: the structure is filled in as documented, and the ranges and the
    // window live through the call.
    let shown = unsafe { PrintDlgExW(&mut dialog) };
    let device = (!dialog.hDC.is_invalid()).then_some(Device(dialog.hDC));
    for memory in [dialog.hDevMode, dialog.hDevNames] {
        free(memory);
    }
    shown.map_err(|e| e.to_string())?;
    if dialog.dwResultAction != PD_RESULT_PRINT {
        return Ok(None);
    }
    let device = device.ok_or("no printer")?;
    let pages = if dialog.Flags.0 & PD_CURRENTPAGE.0 != 0 {
        vec![job.current]
    } else if dialog.Flags.0 & PD_PAGENUMS.0 != 0 {
        let count = (dialog.nPageRanges as usize).min(RANGES);
        let ranges = ranges[..count].iter();
        ranges
            .flat_map(|r| {
                let (from, to) = (r.nFromPage.min(r.nToPage), r.nFromPage.max(r.nToPage));
                from.max(1) as usize - 1..to.min(last) as usize
            })
            .collect()
    } else {
        (0..job.pages).collect()
    };
    Ok(Some((device, pages)))
}

fn free(memory: HGLOBAL) {
    if !memory.is_invalid() {
        // SAFETY: the dialog has given this memory to us.
        let _ = unsafe { GlobalFree(Some(memory)) };
    }
}

fn print(job: &Job, device: &Device, pages: &[usize]) -> Result<(), String> {
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    // Queues and print servers show the name, and may keep it.
    let name = wide(strings::PRINT_JOB.get().as_ref());
    let output = job.output.as_deref().map(Path::as_os_str).map(wide);
    let document = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: PCWSTR(name.as_ptr()),
        lpszOutput: output
            .as_ref()
            .map_or(PCWSTR::null(), |o| PCWSTR(o.as_ptr())),
        ..Default::default()
    };
    let hdc = device.0;
    // SAFETY: a live device, and names that end with a zero and live on.
    if unsafe { StartDocW(hdc, &document) } <= 0 {
        // As when the reader closes the question for the name of a file.
        let error = std::io::Error::last_os_error();
        const ERROR_CANCELLED: i32 = 1223;
        if error.raw_os_error() == Some(ERROR_CANCELLED) {
            return Ok(());
        }
        return Err(format!("StartDoc: {error}"));
    }
    let result = send(job, hdc, pages);
    // SAFETY: a live device with a document begun above.
    unsafe {
        if result.is_err() || job.is_cancelled() {
            AbortDoc(hdc);
            return result;
        }
        if EndDoc(hdc) <= 0 {
            return Err(format!("EndDoc: {}", std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

fn send(job: &Job, hdc: HDC, pages: &[usize]) -> Result<(), String> {
    // SAFETY: only asks about a live device.
    let ask = |what| unsafe { GetDeviceCaps(Some(hdc), what) }.max(1);
    let dpi = (ask(LOGPIXELSX) as f32, ask(LOGPIXELSY) as f32);
    // The device's own origin is where it can begin to print.
    let room = PageSize {
        width: ask(HORZRES) as f32 / dpi.0 * 72.0,
        height: ask(VERTRES) as f32 / dpi.1 * 72.0,
    };
    let detail = Detail::Paper(Some(dpi.0.min(dpi.1) as u32));
    for page in pages {
        if job.is_cancelled() {
            return Ok(());
        }
        job.set_phase(Phase::Printing {
            page: job.count_page(),
            of: pages.len(),
        });
        // SAFETY: a live device, in a document.
        if unsafe { StartPage(hdc) } <= 0 {
            return Err(format!("StartPage: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: as above. Whole dots are repeated, never blended.
        unsafe { SetStretchBltMode(hdc, COLORONCOLOR) };
        job.draw(*page, room, detail, |strip| put(hdc, dpi, &strip))?;
        // SAFETY: as above, with a page begun.
        if unsafe { EndPage(hdc) } <= 0 {
            return Err(format!("EndPage: {}", std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

/// A bitmap's description with room for 256 shades.
#[repr(C)]
struct Shades {
    header: BITMAPINFOHEADER,
    shades: [RGBQUAD; 256],
}

fn put(hdc: HDC, dpi: (f32, f32), strip: &Strip) -> Result<(), String> {
    let (width, height) = (strip.width as usize, strip.height as usize);
    let channels = if strip.grey { 1 } else { 3 };
    // Rows from the bottom, each a whole number of four bytes, and blue first.
    let stride = (width * channels).next_multiple_of(4);
    let mut bits = vec![0; stride * height];
    let rows = strip.pixels.chunks_exact(width * channels).rev();
    for (to, from) in bits.chunks_exact_mut(stride).zip(rows) {
        to[..from.len()].copy_from_slice(from);
        if !strip.grey {
            for pixel in to[..from.len()].as_chunks_mut::<3>().0 {
                pixel.swap(0, 2);
            }
        }
    }
    let info = Shades {
        header: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: height as i32,
            biPlanes: 1,
            biBitCount: 8 * channels as u16,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        shades: std::array::from_fn(|n| RGBQUAD {
            rgbBlue: n as u8,
            rgbGreen: n as u8,
            rgbRed: n as u8,
            rgbReserved: 0,
        }),
    };
    // Neighbours share an edge, so there is no gap between them.
    let x = |points: f32| (points / 72.0 * dpi.0).round() as i32;
    let y = |points: f32| (points / 72.0 * dpi.1).round() as i32;
    let (left, top, right, bottom) = strip.area;
    let (left, top, right, bottom) = (x(left), y(top), x(right), y(bottom));
    // SAFETY: a live device. `bits` has as many rows of the size that `info`
    // says, and `info` is followed by the shades that 8 bits need.
    let copied = unsafe {
        StretchDIBits(
            hdc,
            left,
            top,
            (right - left).max(1),
            (bottom - top).max(1),
            0,
            0,
            width as i32,
            height as i32,
            Some(bits.as_ptr().cast::<c_void>()),
            std::ptr::from_ref(&info).cast::<BITMAPINFO>(),
            DIB_RGB_COLORS,
            SRCCOPY,
        )
    };
    if copied <= 0 {
        return Err(format!(
            "StretchDIBits: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}
