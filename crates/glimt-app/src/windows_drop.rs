//! Files dropped on the window on Windows. winit only takes files that have
//! a path. Attachments from mail programs have none: they come as a list of
//! names (`FileGroupDescriptorW`) and the contents of each (`FileContents`),
//! which are read straight into memory. This replaces winit's drop target,
//! as a window can have only one.
//!
//! The contents are read before `Drop` returns, on the UI thread: after that
//! the other program may take them back.

use crate::drops::{self, Incoming};
use std::cell::Cell;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use windows::core::{implement, Ref, Result, PCWSTR};
use windows::Win32::Foundation::{HGLOBAL, HWND, POINTL, S_OK};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
use windows::Win32::System::Com::{
    IDataObject, IStream, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STREAM_SEEK_SET, TYMED_HGLOBAL,
    TYMED_ISTREAM,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, ReleaseStgMedium, CF_HDROP,
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    DragQueryFileW, CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, FD_ATTRIBUTES, FD_FILESIZE,
    FILEDESCRIPTORW, HDROP,
};

/// More files than this in one drop is a mistake.
const MOST: usize = 100;

/// Takes over what is dropped on the window. On its thread. The target stays
/// registered until the process ends.
pub fn install(window: isize) -> std::result::Result<(), String> {
    let target: IDropTarget = Target::default().into();
    // SAFETY: called on the window's thread with its handle. OLE keeps its
    // own reference to the target.
    unsafe {
        OleInitialize(None).map_err(|e| e.to_string())?;
        RegisterDragDrop(HWND(window as *mut _), &target).map_err(|e| e.to_string())
    }
}

#[implement(IDropTarget)]
#[derive(Default)]
struct Target {
    accepts: Cell<bool>,
}

impl Target {
    /// Tells the other program what a drop would do.
    fn answer(&self, effect: *mut DROPEFFECT) {
        // SAFETY: OLE passes a valid pointer, or null.
        if let Some(effect) = unsafe { effect.as_mut() } {
            *effect = match (self.accepts.get(), *effect) {
                (true, allowed) if allowed.0 & DROPEFFECT_COPY.0 != 0 => DROPEFFECT_COPY,
                // Never a move: the other program would delete its own.
                (true, allowed) if allowed.0 & DROPEFFECT_LINK.0 != 0 => DROPEFFECT_LINK,
                _ => DROPEFFECT_NONE,
            };
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // Only asks for the formats: some programs fetch the file otherwise.
        let known = |d: &IDataObject| has(d, &paths_format()) || has(d, &names_format());
        self.accepts.set(data.as_ref().is_some_and(known));
        self.answer(effect);
        drops::hover(self.accepts.get());
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.answer(effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        drops::hover(false);
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        drops::hover(false);
        // Never unwind into OLE.
        let read = || data.as_ref().map(read).unwrap_or_default();
        let files = catch_unwind(AssertUnwindSafe(read)).unwrap_or_default();
        self.accepts.set(!files.is_empty());
        self.answer(effect);
        drops::arrive(files);
        Ok(())
    }
}

fn format(format: u16, index: i32, medium: i32) -> FORMATETC {
    FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: index,
        tymed: medium as u32,
    }
}

fn named(name: PCWSTR) -> u16 {
    // SAFETY: a constant that ends with a zero. The numbers fit by definition.
    unsafe { RegisterClipboardFormatW(name) as u16 }
}

fn paths_format() -> FORMATETC {
    format(CF_HDROP.0, -1, TYMED_HGLOBAL.0)
}

fn names_format() -> FORMATETC {
    format(named(CFSTR_FILEDESCRIPTORW), -1, TYMED_HGLOBAL.0)
}

fn has(data: &IDataObject, format: &FORMATETC) -> bool {
    // SAFETY: both live through the call.
    unsafe { data.QueryGetData(format) == S_OK }
}

/// What the other program handed over, released when done.
struct Medium(STGMEDIUM);

impl Medium {
    fn get(data: &IDataObject, format: &FORMATETC) -> Result<Self> {
        // SAFETY: both live through the call; the medium is ours after it.
        unsafe { data.GetData(format).map(Self) }
    }

    fn memory(&self) -> Option<HGLOBAL> {
        if self.0.tymed != TYMED_HGLOBAL.0 as u32 {
            return None;
        }
        // SAFETY: `tymed` says which part of the union is valid.
        Some(unsafe { self.0.u.hGlobal })
    }

    fn stream(&self) -> Option<&IStream> {
        if self.0.tymed != TYMED_ISTREAM.0 as u32 {
            return None;
        }
        // SAFETY: as above.
        unsafe { (*self.0.u.pstm).as_ref() }
    }

    /// A copy of the memory, if that is what it is.
    fn bytes(&self) -> Option<Vec<u8>> {
        let memory = self.memory()?;
        // SAFETY: the block is at least `GlobalSize` long and stays put
        // while it is locked.
        unsafe {
            let size = GlobalSize(memory);
            let start = GlobalLock(memory).cast::<u8>();
            if start.is_null() || size as u64 > drops::LARGEST {
                return None;
            }
            let bytes = std::slice::from_raw_parts(start, size).to_vec();
            let _ = GlobalUnlock(memory);
            Some(bytes)
        }
    }
}

impl Drop for Medium {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        unsafe { ReleaseStgMedium(&mut self.0) };
    }
}

/// All files in a drop: paths if there are any, else attachments.
fn read(data: &IDataObject) -> Vec<Incoming> {
    let files = paths(data);
    if files.is_empty() {
        attachments(data)
    } else {
        files
    }
}

fn paths(data: &IDataObject) -> Vec<Incoming> {
    let medium = Medium::get(data, &paths_format()).ok();
    let Some(memory) = medium.as_ref().and_then(Medium::memory) else {
        return Vec::new();
    };
    let list = HDROP(memory.0);
    // SAFETY: the list lives as long as the medium. The buffer has room for
    // the zero at the end.
    unsafe {
        let count = DragQueryFileW(list, u32::MAX, None);
        (0..count)
            .map(|i| {
                let length = DragQueryFileW(list, i, None) as usize;
                let mut path = vec![0; length + 1];
                DragQueryFileW(list, i, Some(&mut path));
                Incoming::File(OsString::from_wide(&path[..length]).into())
            })
            .collect()
    }
}

fn attachments(data: &IDataObject) -> Vec<Incoming> {
    let list = Medium::get(data, &names_format()).ok();
    let Some(list) = list.and_then(|m| m.bytes()) else {
        return Vec::new();
    };
    let files = descriptors(&list);
    let alone = files.len() == 1;
    let mut found = Vec::new();
    for (index, file) in (0..).zip(files) {
        let (flags, attributes) = (file.dwFlags, file.dwFileAttributes);
        let known = |flag: i32| flags & flag as u32 != 0;
        if known(FD_ATTRIBUTES.0) && attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            continue;
        }
        let size = u64::from(file.nFileSizeHigh) << 32 | u64::from(file.nFileSizeLow);
        let size = known(FD_FILESIZE.0).then_some(size);
        let letters = file.cFileName;
        let end = letters.iter().position(|c| *c == 0);
        let name = String::from_utf16_lossy(&letters[..end.unwrap_or(letters.len())]);
        let mut contents = contents(data, index, size);
        if contents.is_err() && alone {
            // Some programs do not number a single file.
            contents = self::contents(data, -1, size);
        }
        found.push(Incoming::Attachment {
            name: drops::shown_name(&name),
            contents,
        });
    }
    found
}

/// The entries of a `FILEGROUPDESCRIPTORW`, no more than there is room for.
fn descriptors(list: &[u8]) -> Vec<FILEDESCRIPTORW> {
    let Some((count, entries)) = list.split_first_chunk::<4>() else {
        return Vec::new();
    };
    let count = u32::from_le_bytes(*count) as usize;
    let (entries, _) = entries.as_chunks::<{ size_of::<FILEDESCRIPTORW>() }>();
    entries
        .iter()
        .take(count.min(MOST))
        // SAFETY: the chunk has the size of the struct, which is plain
        // numbers.
        .map(|entry| unsafe { entry.as_ptr().cast::<FILEDESCRIPTORW>().read_unaligned() })
        .collect()
}

fn contents(
    data: &IDataObject,
    index: i32,
    size: Option<u64>,
) -> std::result::Result<Vec<u8>, String> {
    if size.is_some_and(|size| size > drops::LARGEST) {
        return Err("too large".into());
    }
    let format = format(
        named(CFSTR_FILECONTENTS),
        index,
        TYMED_ISTREAM.0 | TYMED_HGLOBAL.0,
    );
    let medium = Medium::get(data, &format).map_err(|e| e.to_string())?;
    if let Some(stream) = medium.stream() {
        return read_stream(stream);
    }
    let mut bytes = medium.bytes().ok_or("neither a stream nor memory")?;
    // Memory blocks are rounded up.
    if let Some(size) = size.and_then(|size| usize::try_from(size).ok()) {
        bytes.truncate(size);
    }
    Ok(bytes)
}

fn read_stream(stream: &IStream) -> std::result::Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut part = vec![0u8; 1 << 18];
    // SAFETY: `part` is as long as we say, and `got` lives through the call.
    unsafe {
        // Not all streams can, and those are at the start.
        let _ = stream.Seek(0, STREAM_SEEK_SET, None);
        loop {
            let mut got = 0;
            stream
                .Read(part.as_mut_ptr().cast(), part.len() as u32, Some(&mut got))
                .ok()
                .map_err(|e| e.to_string())?;
            if got == 0 {
                return Ok(bytes);
            }
            bytes.extend_from_slice(&part[..part.len().min(got as usize)]);
            if bytes.len() as u64 > drops::LARGEST {
                return Err("too large".into());
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::mem::ManuallyDrop;
    use windows::core::{BOOL, HRESULT};
    use windows::Win32::Foundation::{DV_E_FORMATETC, E_NOTIMPL};
    use windows::Win32::System::Com::{
        IAdviseSink, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM_0,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GMEM_MOVEABLE};
    use windows::Win32::UI::Shell::SHCreateMemStream;

    /// What a mail program offers while an attachment is dragged.
    #[implement(IDataObject)]
    struct Mail {
        files: Vec<(&'static str, &'static [u8])>,
        paths: Vec<&'static str>,
        streams: bool,
        numbered: bool,
    }

    fn memory(bytes: &[u8]) -> STGMEDIUM {
        unsafe {
            let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
            let start = GlobalLock(block).cast::<u8>();
            start.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            let _ = GlobalUnlock(block);
            STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: block },
                pUnkForRelease: ManuallyDrop::new(None),
            }
        }
    }

    impl IDataObject_Impl for Mail_Impl {
        fn GetData(&self, format: *const FORMATETC) -> Result<STGMEDIUM> {
            let format = unsafe { &*format };
            if format.cfFormat == CF_HDROP.0 && !self.paths.is_empty() {
                // A DROPFILES of 20 bytes, with wide letters.
                let mut list = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
                let text = self.paths.join("\0") + "\0\0";
                list.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
                return Ok(memory(&list));
            }
            if format.cfFormat == named(CFSTR_FILEDESCRIPTORW) && !self.files.is_empty() {
                let mut list = (self.files.len() as u32).to_le_bytes().to_vec();
                for (name, contents) in &self.files {
                    let mut entry = FILEDESCRIPTORW {
                        dwFlags: FD_FILESIZE.0 as u32,
                        nFileSizeLow: contents.len() as u32,
                        ..Default::default()
                    };
                    let mut letters = [0; 260];
                    for (to, from) in letters.iter_mut().zip(name.encode_utf16()) {
                        *to = from;
                    }
                    entry.cFileName = letters;
                    let start = (&raw const entry).cast::<u8>();
                    let size = size_of::<FILEDESCRIPTORW>();
                    list.extend(unsafe { std::slice::from_raw_parts(start, size) });
                }
                return Ok(memory(&list));
            }
            let index = match format.lindex {
                -1 if !self.numbered => Some(0),
                index if self.numbered => usize::try_from(index).ok(),
                _ => None,
            };
            let file = index.and_then(|i| self.files.get(i));
            match file.filter(|_| format.cfFormat == named(CFSTR_FILECONTENTS)) {
                Some((_, contents)) if self.streams => Ok(STGMEDIUM {
                    tymed: TYMED_ISTREAM.0 as u32,
                    u: STGMEDIUM_0 {
                        pstm: ManuallyDrop::new(unsafe { SHCreateMemStream(Some(contents)) }),
                    },
                    pUnkForRelease: ManuallyDrop::new(None),
                }),
                Some((_, contents)) => Ok(memory(contents)),
                None => Err(DV_E_FORMATETC.into()),
            }
        }

        fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
            let format = unsafe { &*format };
            let known = (format.cfFormat == CF_HDROP.0 && !self.paths.is_empty())
                || (format.cfFormat == named(CFSTR_FILEDESCRIPTORW) && !self.files.is_empty());
            if known {
                S_OK
            } else {
                DV_E_FORMATETC
            }
        }

        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
            E_NOTIMPL
        }
        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumFormatEtc(&self, _: u32) -> Result<IEnumFORMATETC> {
            Err(E_NOTIMPL.into())
        }
        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
            Err(E_NOTIMPL.into())
        }
        fn DUnadvise(&self, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
            Err(E_NOTIMPL.into())
        }
    }

    fn mail(files: &[(&'static str, &'static [u8])], streams: bool) -> Mail {
        Mail {
            files: files.to_vec(),
            paths: Vec::new(),
            streams,
            numbered: true,
        }
    }

    fn attached(data: Mail) -> Vec<(String, Vec<u8>)> {
        read(&data.into())
            .into_iter()
            .map(|file| match file {
                Incoming::Attachment { name, contents } => (name, contents.unwrap()),
                Incoming::File(path) => panic!("{}", path.display()),
            })
            .collect()
    }

    #[test]
    fn attachments_come_as_streams_or_memory() {
        // Longer than one read.
        static LONG: [u8; 700_000] = [7; 700_000];
        for streams in [true, false] {
            let files: [(&str, &[u8]); 2] = [("Årsrapport.pdf", b"%PDF-1.4"), ("b.pdf", &LONG)];
            let got = attached(mail(&files, streams));
            assert_eq!(got.len(), 2);
            assert_eq!(got[0], ("Årsrapport.pdf".into(), b"%PDF-1.4".to_vec()));
            assert_eq!(got[1].0, "b.pdf");
            assert!(got[1].1 == LONG, "streams: {streams}");
        }
    }

    #[test]
    fn a_single_attachment_need_not_be_numbered() {
        let mut data = mail(&[("a.pdf", b"%PDF")], true);
        data.numbered = false;
        assert_eq!(attached(data), [("a.pdf".into(), b"%PDF".to_vec())]);
    }

    #[test]
    fn files_with_a_path_are_opened_from_there() {
        let mut data = mail(&[("a.pdf", b"%PDF")], true);
        data.paths = vec!["C:\\Mapp\\Å.pdf", "D:\\b.pdf"];
        let got = read(&data.into());
        let paths: Vec<_> = got
            .iter()
            .map(|file| match file {
                Incoming::File(path) => path.to_str().unwrap(),
                Incoming::Attachment { name, .. } => panic!("{name}"),
            })
            .collect();
        assert_eq!(paths, ["C:\\Mapp\\Å.pdf", "D:\\b.pdf"]);
    }

    #[test]
    fn a_short_list_is_not_read_past_its_end() {
        assert!(descriptors(&[]).is_empty());
        assert!(descriptors(&[9, 0, 0, 0, 1, 2, 3]).is_empty());
        let mut list = vec![0; 4 + size_of::<FILEDESCRIPTORW>()];
        list[0] = 200;
        assert_eq!(descriptors(&list).len(), 1);
    }

    #[test]
    fn the_target_accepts_files_and_nothing_else() {
        let target: IDropTarget = Target::default().into();
        let keys = MODIFIERKEYS_FLAGS(0);
        let enter = |data: Mail, allowed| unsafe {
            let data: IDataObject = data.into();
            let mut effect = allowed;
            target
                .DragEnter(&data, keys, POINTL::default(), &mut effect)
                .unwrap();
            effect
        };
        let file = || mail(&[("a.pdf", b"%PDF")], true);
        assert_eq!(enter(file(), DROPEFFECT_COPY), DROPEFFECT_COPY);
        assert_eq!(enter(file(), DROPEFFECT(2)), DROPEFFECT_NONE);
        assert_eq!(enter(mail(&[], true), DROPEFFECT_COPY), DROPEFFECT_NONE);
    }
}
