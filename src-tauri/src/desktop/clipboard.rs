//! The clipboard, as the native window needs it: what a paste would put in a
//! terminal (`read`), and text to copy (`write_text`). The window types
//! files as their quoted paths on This PC and presses the CLI's own
//! image-paste key there. The CLI reads the bitmap off the clipboard itself.
//!
//! What one copy puts there often comes in several formats at once, and
//! `read` takes the first of: files (Explorer's CF_HDROP, Finder's file
//! URLs), text, an image. Text before an image: a spreadsheet's cells come
//! with a picture of themselves, a copied image seldom with text. For an
//! environment paste, `read_attachment` reads the picture as PNG so the
//! window can carry its bytes to the guest.
//!
//! Windows reads the formats itself, through the parsers below that tests
//! hold to hand-made bytes; macOS asks NSPasteboard. Linux, which Luna does
//! not support, has no clipboard here. Never call this from a test: the
//! clipboard is the person's.

use std::path::PathBuf;

/// What is on the clipboard, by what a paste does with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clip {
    Empty,
    Text(String),
    Files(Vec<PathBuf>),
    /// An image format is on offer (a bitmap, a PNG, a TIFF), not read.
    Image,
    Png(Vec<u8>),
}

/// What is on the clipboard now.
pub fn read() -> Result<Clip, String> {
    #[cfg(windows)]
    return win::read(false, false);
    #[cfg(target_os = "macos")]
    return mac::read(false, false);
    #[cfg(not(any(windows, target_os = "macos")))]
    Err("no clipboard on this platform".into())
}

pub fn read_attachment(_allow_attachment: bool) -> Result<Clip, String> {
    #[cfg(windows)]
    return win::read(true, !_allow_attachment);
    #[cfg(target_os = "macos")]
    return mac::read(true, !_allow_attachment);
    #[cfg(not(any(windows, target_os = "macos")))]
    Err("No clipboard on this platform.".into())
}

/// Puts `text` on the clipboard, in place of what was there.
pub fn write_text_if(text: &str, approve: &dyn Fn() -> Option<luna_window::desktop::ClipboardGuard>) -> Result<bool, String> {
    #[cfg(windows)]
    return win::write_text(text, approve);
    #[cfg(target_os = "macos")]
    return mac::write_text(text, approve);
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = text;
        if !approve().is_some_and(|guard| guard()) {
            return Ok(false);
        }
        Err("no clipboard on this platform".into())
    }
}

/// The most bytes of one format read off the clipboard (text, a file list):
/// far past anything a person pastes into a terminal.
pub const MAX_BYTES: usize = 64 << 20;

/// The most files one paste takes as files: past this many, the list is
/// not taken as files, and the clipboard is read for its next format.
pub const MAX_FILES: usize = 1024;

/// The longest path, in UTF-16 units, a paste takes as a file's: the
/// longest Windows has.
pub const MAX_PATH_UNITS: usize = 32_767;

/// Whether a path off the clipboard may be typed into a CLI whole, quoted
/// as luna_window types it where it was copied (its paste.rs `quote`): no
/// control character (CR, LF, tab, NUL, C1 and the rest), which a terminal
/// would act on, and on Windows, whose paths go in double quotes, no `"`,
/// which would end them early; POSIX's single quotes hold one. A list with
/// one such path is not taken as files at all.
pub fn typeable_path(path: &str, windows: bool) -> bool {
    !path.is_empty() && !(windows && path.contains('"')) && !path.chars().any(char::is_control)
}

/// CF_UNICODETEXT's bytes: UTF-16LE up to its NUL.
pub fn utf16_text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// The size of DROPFILES' header: pFiles (4), pt (8), fNC (4), fWide (4).
const DROPFILES_SIZE: usize = 20;

/// CF_HDROP's bytes, a DROPFILES: its header, then at `pFiles`, past the
/// header, the paths, each ended by a NUL and the list by another, in UTF-16
/// when `fWide`, else in the system's ANSI code page, which `ansi` decodes.
/// A list that runs off its end before its closing NUL, a name that does not
/// decode, a path `typeable_path` refuses, more than `MAX_FILES` paths and
/// one longer than `MAX_PATH_UNITS` make it an error, and the clipboard is
/// read for its next format.
pub fn drop_files(bytes: &[u8], ansi: &dyn Fn(&[u8]) -> Option<String>) -> Result<Vec<PathBuf>, String> {
    drop_files_for(bytes, ansi, MAX_FILES, true)
}

fn drop_files_for(bytes: &[u8], ansi: &dyn Fn(&[u8]) -> Option<String>, max_files: usize, typeable: bool) -> Result<Vec<PathBuf>, String> {
    if bytes.len() < DROPFILES_SIZE {
        return Err("a file list too short for its header".into());
    }
    let start = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
    if start < DROPFILES_SIZE {
        return Err(format!("a file list that starts inside its header (at {start})"));
    }
    let wide = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) != 0;
    let list = bytes.get(start..).ok_or("a file list that starts past its end")?;
    let unended = || "a file list without its closing NUL".to_string();
    // Room for one more name of `units`, before it is decoded.
    let take = |names: &Vec<String>, units: usize| {
        if names.len() >= max_files {
            return Err(if typeable {
                format!("a file list of more than {max_files} files")
            } else {
                format!("Paste or drop up to {max_files} files at a time.")
            });
        }
        if units > MAX_PATH_UNITS {
            return Err(format!("a file name longer than {MAX_PATH_UNITS} units"));
        }
        Ok(())
    };
    let mut names = Vec::new();
    if wide {
        let units: Vec<u16> = list.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let mut rest = &units[..];
        loop {
            let end = rest.iter().position(|&u| u == 0).ok_or_else(unended)?;
            if end == 0 {
                break;
            }
            take(&names, end)?;
            names.push(String::from_utf16(&rest[..end]).map_err(|_| "a file name that is not UTF-16".to_string())?);
            rest = &rest[end + 1..];
        }
    } else {
        let mut rest = list;
        loop {
            let end = rest.iter().position(|&b| b == 0).ok_or_else(unended)?;
            if end == 0 {
                break;
            }
            // A code page's byte or two makes one UTF-16 unit at most.
            take(&names, end.div_ceil(2))?;
            let name = ansi(&rest[..end]).ok_or("a file name the code page does not decode")?;
            take(&names, name.encode_utf16().count())?;
            names.push(name);
            rest = &rest[end + 1..];
        }
    }
    if let Some(bad) = names.iter().find(|n| typeable && !typeable_path(n, true)) {
        return Err(format!("a file name with a quote or a control character: {bad:?}"));
    }
    Ok(names.into_iter().map(PathBuf::from).collect())
}

#[cfg(any(windows, target_os = "macos", test))]
fn files_or_text(files: Result<Vec<PathBuf>, String>, text: impl FnOnce() -> Option<String>) -> Result<Option<Clip>, String> {
    match files {
        Ok(files) if !files.is_empty() => Ok(Some(Clip::Files(files))),
        other => match text().filter(|text| !text.is_empty()) {
            Some(text) => Ok(Some(Clip::Text(text))),
            None => other.map(|_| None),
        },
    }
}

#[cfg(any(target_os = "macos", test))]
fn attachment_files(items: impl Iterator<Item = Option<Option<PathBuf>>>) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for path in items.flatten() {
        if files.len() == luna_window::guest_attachment::MAX_FILES {
            return Err("Paste or drop up to 20 files at a time.".into());
        }
        files.push(path.ok_or("A clipboard file could not be resolved.")?);
    }
    Ok(files)
}

#[cfg(any(windows, target_os = "macos"))]
mod picture {
    use image::{DynamicImage, ImageDecoder, ImageEncoder, Limits, RgbaImage};
    use std::io::{self, Write};

    pub(super) const UNREADABLE: &str = "The clipboard picture could not be read.";
    pub(super) const TOO_MANY_PIXELS: &str = "The clipboard picture exceeds 256 MiB when decoded.";
    pub(super) const TOO_LARGE_PNG: &str = "The clipboard picture exceeds 32 MiB as a PNG.";
    pub(super) const MAX_PNG: usize = luna_window::guest_attachment::MAX_FILE as usize;
    pub(super) const MAX_DECODED: u64 = 256 << 20;

    fn limits() -> Limits {
        let mut limits = Limits::default();
        limits.max_alloc = Some(MAX_DECODED);
        limits
    }

    fn decode_error(error: image::ImageError) -> &'static str {
        if matches!(error, image::ImageError::Limits(_)) {
            TOO_MANY_PIXELS
        } else {
            UNREADABLE
        }
    }

    fn check_bytes(width: u32, height: u32, bytes_per_pixel: u64) -> Result<(), &'static str> {
        if u64::from(width).saturating_mul(u64::from(height)).saturating_mul(bytes_per_pixel) > MAX_DECODED {
            return Err(TOO_MANY_PIXELS);
        }
        Ok(())
    }

    pub(super) fn decode(mut decoder: impl ImageDecoder) -> Result<RgbaImage, String> {
        let (width, height) = decoder.dimensions();
        check_bytes(width, height, 4)?;
        if decoder.total_bytes() > MAX_DECODED {
            return Err(TOO_MANY_PIXELS.into());
        }
        decoder.set_limits(limits()).map_err(decode_error)?;
        Ok(DynamicImage::from_decoder(decoder).map_err(decode_error)?.into_rgba8())
    }

    #[derive(Default)]
    struct Bounded {
        png: Vec<u8>,
        too_large: bool,
    }

    impl Write for Bounded {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.len() > MAX_PNG - self.png.len() {
                self.too_large = true;
                return Err(io::Error::other(TOO_LARGE_PNG));
            }
            self.png.write(data)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    pub(super) fn png(bytes: Vec<u8>) -> Result<super::Clip, String> {
        if bytes.len() > MAX_PNG {
            return Err(TOO_LARGE_PNG.into());
        }
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR") || bytes.len() < 33 {
            return Err(UNREADABLE.into());
        }
        let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        check_bytes(width, height, 4)?;
        let decoder = image::codecs::png::PngDecoder::with_limits(io::Cursor::new(&bytes), limits()).map_err(decode_error)?;
        if decoder.total_bytes() > MAX_DECODED {
            return Err(TOO_MANY_PIXELS.into());
        }
        Ok(super::Clip::Png(bytes))
    }

    pub(super) fn encode(rgba: RgbaImage) -> Result<super::Clip, String> {
        let mut out = Bounded::default();
        if image::codecs::png::PngEncoder::new(&mut out)
            .write_image(&rgba, rgba.width(), rgba.height(), image::ExtendedColorType::Rgba8)
            .is_err()
        {
            return Err(if out.too_large { TOO_LARGE_PNG } else { "The clipboard picture could not be encoded as PNG." }.into());
        }
        Ok(super::Clip::Png(out.png))
    }
}

/// A `file://` URL's path, percent-decoded: what a pasteboard's file URL
/// names when macOS cannot resolve it itself.
pub fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit))?;
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::core::w;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
    use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MB_ERR_INVALID_CHARS};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
        SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};

    const CF_DIB: u32 = 8;
    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;
    const CF_DIBV5: u32 = 17;

    /// The clipboard, open for as long as this lives. Another program may
    /// hold it for a moment: a few tries before giving up.
    struct Open;

    impl Open {
        /// Opened for `owner`: none to read; a window of this thread's to
        /// write (`Owner`).
        fn new(owner: Option<HWND>) -> Result<Open, String> {
            let mut last = String::new();
            for _ in 0..10 {
                // SAFETY: a window of this thread's or none; closed again by
                // Drop on this thread.
                match unsafe { OpenClipboard(owner) } {
                    Ok(()) => return Ok(Open),
                    Err(e) => last = e.to_string(),
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(format!("the clipboard is held by another program: {last}"))
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: opened by this thread in `Open::new`.
            let _ = unsafe { CloseClipboard() };
        }
    }

    /// A message-only window that owns the clipboard while text is put
    /// there. Opened with no owner, EmptyClipboard leaves the clipboard
    /// owned by none, and SetClipboardData may then fail (OpenClipboard's
    /// remarks). Destroyed once the clipboard is closed; what was set stays,
    /// as none of it is rendered late.
    struct Owner(HWND);

    impl Owner {
        fn new() -> Result<Owner, String> {
            // SAFETY: a window of the system's STATIC class, under
            // HWND_MESSAGE, destroyed by Drop on this thread.
            let made = unsafe {
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)
            };
            made.map(Owner).map_err(|e| format!("no window to own the clipboard: {e}"))
        }
    }

    impl Drop for Owner {
        fn drop(&mut self) {
            // SAFETY: made by this thread in `Owner::new`.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    /// A format's bytes, if the clipboard has it and they are no more than
    /// `MAX_BYTES`. With the clipboard open.
    fn bytes(open: &Open, format: u32) -> Option<Vec<u8>> {
        format_bytes(open, format, MAX_BYTES, "The clipboard format could not be read.", "The clipboard format is too large.").ok()
    }

    fn format_bytes(
        _open: &Open,
        format: u32,
        limit: usize,
        unreadable: &'static str,
        large: &'static str,
    ) -> Result<Vec<u8>, &'static str> {
        // SAFETY: the clipboard is open; the handle it gives is its own and
        // stays valid until it is closed, and is only read here, locked.
        unsafe {
            IsClipboardFormatAvailable(format).map_err(|_| unreadable)?;
            let handle = GetClipboardData(format).map_err(|_| unreadable)?;
            let global = HGLOBAL(handle.0);
            let size = GlobalSize(global);
            if size > limit {
                return Err(large);
            }
            let at = GlobalLock(global) as *const u8;
            if at.is_null() {
                return Err(unreadable);
            }
            let header = if matches!(format, CF_DIB | CF_DIBV5) { 14 } else { 0 };
            let mut copy = Vec::with_capacity(size + header);
            copy.extend_from_slice(std::slice::from_raw_parts(at, size));
            let _ = GlobalUnlock(global);
            Ok(copy)
        }
    }

    /// Bytes in the system's ANSI code page, decoded; None where they do not
    /// decode.
    fn ansi(bytes: &[u8]) -> Option<String> {
        // SAFETY: the input is a slice; the output buffer is of the size the
        // first call gave.
        unsafe {
            let n = MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, bytes, None);
            if n <= 0 {
                return None;
            }
            let mut wide = vec![0u16; n as usize];
            let n = MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide));
            if n <= 0 {
                return None;
            }
            String::from_utf16(&wide[..n as usize]).ok()
        }
    }

    /// The first format that reads; one that does not (a file list that
    /// does not parse) gives way to the next. An image is only looked for:
    /// a bitmap (CF_DIB, CF_DIBV5, and CF_BITMAP, which Windows makes of
    /// them and they of it) or a browser's PNG on offer, none of it read.
    pub fn read(attachment: bool, busy: bool) -> Result<Clip, String> {
        let open = Open::new(None)?;
        // SAFETY: asks about a format; reads nothing of it.
        let offered = |format: u32| format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok();
        if busy {
            if let Some(text) = bytes(&open, CF_UNICODETEXT).map(|data| utf16_text(&data)).filter(|text| !text.is_empty()) {
                return Ok(Clip::Text(text));
            }
            // SAFETY: a constant format name. Looking for a format reads no pixels or paths.
            let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
            return Ok(if [CF_HDROP, CF_DIBV5, CF_DIB, png].into_iter().any(offered) { Clip::Image } else { Clip::Empty });
        }
        let files = if attachment && offered(CF_HDROP) {
            bytes(&open, CF_HDROP)
                .ok_or_else(|| "The clipboard's file list could not be read.".to_owned())
                .and_then(|data| drop_files_for(&data, &ansi, luna_window::guest_attachment::MAX_FILES, false))
        } else {
            Ok(bytes(&open, CF_HDROP).and_then(|b| drop_files(&b, &ansi).ok()).unwrap_or_default())
        };
        if let Some(clip) = files_or_text(files, || bytes(&open, CF_UNICODETEXT).map(|b| utf16_text(&b)))? {
            return Ok(clip);
        }
        // SAFETY: a constant name.
        let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
        if attachment {
            if offered(png) {
                let data = format_bytes(&open, png, picture::MAX_PNG, picture::UNREADABLE, picture::TOO_LARGE_PNG)?;
                drop(open);
                return picture::png(data);
            }
            if let Some(format) = [CF_DIBV5, CF_DIB].into_iter().find(|format| offered(*format)) {
                // A DIB may include a color profile in addition to pixels.
                let limit = picture::MAX_DECODED as usize + (1 << 20);
                let data = format_bytes(&open, format, limit, picture::UNREADABLE, "The clipboard bitmap data is too large.")?;
                drop(open);
                return dib(data);
            }
        }
        if [CF_DIBV5, CF_DIB, png].into_iter().any(offered) {
            return Ok(Clip::Image);
        }
        Ok(Clip::Empty)
    }

    fn dib(mut data: Vec<u8>) -> Result<Clip, String> {
        use image::codecs::bmp::BmpDecoder;
        use std::io::Cursor;
        let packed_bitfields = matches!(data.get(..4), Some([108 | 124, 0, 0, 0])) && data.get(16..20) == Some(&[3, 0, 0, 0]);
        let decoder = if packed_bitfields {
            // V4/V5 keep the bit masks inside the header. In DIB mode the
            // BMP decoder skips another three masks, so give it the pixel
            // offset in an explicit BMP file header.
            let colors = u32::from_le_bytes(data.get(32..36).ok_or(picture::UNREADABLE)?.try_into().unwrap());
            let offset = u64::from(data[0]) + 4 * u64::from(colors);
            if offset > data.len() as u64 {
                return Err(picture::UNREADABLE.into());
            }
            let mut file_header = [0; 14];
            file_header[..2].copy_from_slice(b"BM");
            file_header[2..6].copy_from_slice(&((data.len() + 14) as u32).to_le_bytes());
            file_header[10..14].copy_from_slice(&((offset + 14) as u32).to_le_bytes());
            data.reserve_exact(14);
            drop(data.splice(..0, file_header));
            BmpDecoder::new(Cursor::new(data))
        } else {
            BmpDecoder::new_without_file_header(Cursor::new(data))
        }
        .map_err(|_| picture::UNREADABLE)?;
        let mut rgba = picture::decode(decoder)?;
        // Windows screen captures can leave the entire alpha channel zero.
        if rgba.pixels().all(|pixel| pixel[3] == 0) {
            for pixel in rgba.pixels_mut() {
                pixel[3] = 255;
            }
        }
        picture::encode(rgba)
    }

    #[cfg(test)]
    #[test]
    fn a_clipboard_dib_becomes_png_without_opening_the_clipboard() {
        let mut data = vec![0; 44];
        data[0] = 40;
        data[4] = 1;
        data[8] = 1;
        data[12] = 1;
        data[14] = 24;
        data[40..43].copy_from_slice(&[11, 22, 33]);
        let Clip::Png(bytes) = dib(data.clone()).unwrap() else { panic!("expected PNG") };
        let pixels = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap().into_rgb8();
        assert_eq!(pixels.as_raw(), &[33, 22, 11]);
        data[4..8].copy_from_slice(&11_520i32.to_le_bytes());
        data[8..12].copy_from_slice(&11_520i32.to_le_bytes());
        assert!(matches!(dib(data), Err(reason) if reason == picture::TOO_MANY_PIXELS));
    }

    #[cfg(test)]
    #[test]
    fn clipboard_dib_and_dibv5_keep_wide_screenshots_opaque() {
        let width = 11_520u32;
        for header in [40usize, 124] {
            let mut data = vec![0; header + width as usize * 4];
            data[..4].copy_from_slice(&(header as u32).to_le_bytes());
            data[4..8].copy_from_slice(&width.to_le_bytes());
            data[8] = 1;
            data[12] = 1;
            data[14] = 32;
            if header == 124 {
                data[16] = 3; // BI_BITFIELDS, with an explicit alpha mask.
                for (offset, mask) in [(40, 0x00ff0000u32), (44, 0x0000ff00), (48, 0x000000ff), (52, 0xff000000)] {
                    data[offset..offset + 4].copy_from_slice(&mask.to_le_bytes());
                }
            }
            data[header..header + 4].copy_from_slice(&[11, 22, 33, 0]);
            let Clip::Png(bytes) = dib(data).unwrap() else { panic!("expected PNG") };
            let pixels = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap().into_rgba8();
            assert_eq!(pixels.dimensions(), (width, 1));
            assert_eq!(&pixels.as_raw()[..4], &[33, 22, 11, 255]);
            assert!(pixels.pixels().all(|pixel| pixel[3] == 255));
        }
    }

    pub fn write_text(text: &str, approve: &dyn Fn() -> Option<luna_window::desktop::ClipboardGuard>) -> Result<bool, String> {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        // Made and filled before the clipboard is touched: a failure here
        // leaves what is there as it was.
        // SAFETY: the memory is filled under its lock; freed here unless
        // SetClipboardData takes it, after which it is the system's.
        let global = unsafe {
            let global = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).map_err(|e| e.to_string())?;
            let at = GlobalLock(global) as *mut u16;
            if at.is_null() {
                let _ = GlobalFree(Some(global));
                return Err("could not lock the clipboard's memory".into());
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), at, units.len());
            let _ = GlobalUnlock(global);
            global
        };
        let free = || {
            // SAFETY: not taken by the clipboard.
            let _ = unsafe { GlobalFree(Some(global)) };
        };
        // The authorization can wait for GPUI. Never hold the clipboard
        // open across that wait.
        let Some(allowed) = approve() else {
            free();
            return Ok(false);
        };
        let owner = match Owner::new() {
            Ok(owner) => owner,
            Err(e) => {
                free();
                return Err(e);
            }
        };
        // Closed before the owner goes (dropped in reverse order).
        let _open = match Open::new(Some(owner.0)) {
            Ok(open) => open,
            Err(e) => {
                free();
                return Err(e);
            }
        };
        // Opening can retry. Authority must still hold when we replace the
        // old contents.
        if !allowed() {
            free();
            return Ok(false);
        }
        // SAFETY: the clipboard is open on this thread, owned by `owner`.
        unsafe {
            if let Err(e) = EmptyClipboard() {
                free();
                return Err(e.to_string());
            }
            if let Err(e) = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(global.0))) {
                free();
                return Err(e.to_string());
            }
        }
        Ok(true)
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF};
    use objc2_foundation::{NSString, NSURL};

    /// A file URL's path. Finder's are file reference URLs
    /// (`file:///.file/id=…`), which only NSURL resolves.
    fn file_path(url: &str) -> Option<PathBuf> {
        // SAFETY: plain Foundation calls on objects made and held here.
        #[allow(unused_unsafe)]
        let resolved = unsafe {
            NSURL::URLWithString(&NSString::from_str(url)).and_then(|u| u.filePathURL()).and_then(|u| u.path()).map(|p| p.to_string())
        };
        resolved.map(PathBuf::from).or_else(|| file_url_path(url))
    }

    pub fn read(attachment: bool, busy: bool) -> Result<Clip, String> {
        // SAFETY: the general pasteboard, read on the calling thread; the
        // type names are AppKit's constants.
        #[allow(unused_unsafe)]
        unsafe {
            let pb = NSPasteboard::generalPasteboard();
            let text = || pb.stringForType(NSPasteboardTypeString).map(|text| text.to_string());
            let picture =
                || pb.types().is_some_and(|types| types.containsObject(NSPasteboardTypePNG) || types.containsObject(NSPasteboardTypeTIFF));
            if busy {
                if let Some(text) = text().filter(|text| !text.is_empty()) {
                    return Ok(Clip::Text(text));
                }
                let files = pb.types().is_some_and(|types| types.containsObject(NSPasteboardTypeFileURL));
                return Ok(if files || picture() { Clip::Image } else { Clip::Empty });
            }
            let fits = |f: &PathBuf| f.to_str().is_some_and(|f| typeable_path(f, false) && f.encode_utf16().count() <= MAX_PATH_UNITS);
            let files = match pb.pasteboardItems() {
                Some(items) if attachment => attachment_files((0..items.count()).map(|i| {
                    let item = items.objectAtIndex(i);
                    item.types()
                        .containsObject(NSPasteboardTypeFileURL)
                        .then(|| item.stringForType(NSPasteboardTypeFileURL).and_then(|url| file_path(&url.to_string())))
                })),
                Some(items) if items.count() <= MAX_FILES => {
                    let files: Vec<_> = (0..items.count())
                        .filter_map(|i| {
                            items.objectAtIndex(i).stringForType(NSPasteboardTypeFileURL).and_then(|url| file_path(&url.to_string()))
                        })
                        .collect();
                    Ok(if files.iter().all(fits) { files } else { Vec::new() })
                }
                _ => Ok(Vec::new()),
            };
            if let Some(clip) = files_or_text(files, text)? {
                return Ok(clip);
            }
            if attachment {
                if let Some(data) = pb.dataForType(NSPasteboardTypePNG) {
                    if data.length() > picture::MAX_PNG {
                        return Err(picture::TOO_LARGE_PNG.into());
                    }
                    return picture::png(data.to_vec());
                }
                if let Some(data) = pb.dataForType(NSPasteboardTypeTIFF) {
                    if data.length() > MAX_BYTES {
                        return Err("The clipboard TIFF data is too large.".into());
                    }
                    let bytes = data.to_vec();
                    drop(data);
                    let decoder = image::codecs::tiff::TiffDecoder::new(std::io::Cursor::new(bytes)).map_err(|_| picture::UNREADABLE)?;
                    let rgba = picture::decode(decoder)?;
                    return picture::encode(rgba);
                }
            }
            // A PNG, or the TIFF a screenshot or an image app's copy is: on
            // offer, none of it read.
            if picture() {
                return Ok(Clip::Image);
            }
            Ok(Clip::Empty)
        }
    }

    pub fn write_text(text: &str, approve: &dyn Fn() -> Option<luna_window::desktop::ClipboardGuard>) -> Result<bool, String> {
        let text = NSString::from_str(text);
        let Some(allowed) = approve() else { return Ok(false) };
        // SAFETY: as in `read`.
        #[allow(unused_unsafe)]
        unsafe {
            let pb = NSPasteboard::generalPasteboard();
            if !allowed() {
                return Ok(false);
            }
            pb.clearContents();
            if pb.setString_forType(&text, NSPasteboardTypeString) {
                Ok(true)
            } else {
                Err("the pasteboard refused the text".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revoked_osc_copy_leaves_the_clipboard_alone() {
        assert_eq!(write_text_if("never published", &|| None), Ok(false));
    }

    #[test]
    fn attachment_clipboard_counts_file_items_and_preserves_text_on_a_bad_list() {
        let files = attachment_files(std::iter::repeat_n(None, 45).chain([Some(Some(PathBuf::from("a.png")))]));
        assert_eq!(files.unwrap(), [PathBuf::from("a.png")]);
        let oversized = || attachment_files((0..21).map(|_| Some(Some(PathBuf::from("a.png")))));
        for files in [oversized(), attachment_files([Some(None)].into_iter())] {
            assert!(matches!(files_or_text(files, || Some("fallback".into())), Ok(Some(Clip::Text(text))) if text == "fallback"));
        }
    }

    #[test]
    fn clipboard_unreadable_files_allow_offered_text() {
        let malformed = || drop_files_for(&[], &|_| None, luna_window::guest_attachment::MAX_FILES, false);
        assert!(matches!(files_or_text(malformed(), || Some("offered text".into())), Ok(Some(Clip::Text(text))) if text == "offered text"));
        assert!(files_or_text(malformed(), || None).is_err());
        assert!(matches!(
            files_or_text(Ok(vec![PathBuf::from("chosen.png")]), || panic!("text was read before an available file")),
            Ok(Some(Clip::Files(_)))
        ));
    }

    fn le32(v: u32) -> [u8; 4] {
        v.to_le_bytes()
    }

    /// A DROPFILES of `names`, wide or not.
    fn dropfiles(names: &[&str], wide: bool) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(le32(20));
        b.extend([0; 12]);
        b.extend(le32(wide as u32));
        for n in names {
            if wide {
                b.extend(n.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            } else {
                b.extend(n.bytes().chain([0]));
            }
        }
        b.extend(if wide { vec![0, 0] } else { vec![0] });
        b
    }

    #[test]
    fn clipboard_attachment_file_count_is_bounded_before_upload() {
        let names = [r"C:\file.png"; 21];
        let max = luna_window::guest_attachment::MAX_FILES;
        assert_eq!(drop_files_for(&dropfiles(&names[..max], true), &latin1, max, false).unwrap().len(), max);
        assert!(drop_files_for(&dropfiles(&names, true), &latin1, max, false).unwrap_err().contains("20 files"));
    }

    /// The ANSI code page as Windows-1252 has it, as far as the tests go:
    /// Latin-1 for the bytes they use.
    fn latin1(bytes: &[u8]) -> Option<String> {
        Some(bytes.iter().map(|&b| char::from(b)).collect())
    }

    #[test]
    fn a_file_list_gives_every_path_it_holds() {
        let names = [r"C:\Users\a\Pictures\shot 1.png", r"D:\Bücher\notes.md"];
        let got = drop_files(&dropfiles(&names, true), &latin1).unwrap();
        assert_eq!(got, names.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert_eq!(drop_files(&dropfiles(&[r"C:\a.txt"], false), &latin1).unwrap(), [PathBuf::from(r"C:\a.txt")]);
        assert!(drop_files(&dropfiles(&[], true), &latin1).unwrap().is_empty());
        // ANSI names go through the code page, not as UTF-8.
        let mut ansi = dropfiles(&[], false);
        ansi.truncate(20);
        ansi.extend(b"C:\\B\xfccher\0\0");
        assert_eq!(drop_files(&ansi, &latin1).unwrap(), [PathBuf::from(r"C:\Bücher")]);
    }

    #[test]
    fn a_file_list_that_breaks_its_own_layout_is_refused() {
        assert!(drop_files(&[0; 8], &latin1).is_err());
        let mut past = dropfiles(&["x"], true);
        past[0..4].copy_from_slice(&le32(4096));
        assert!(drop_files(&past, &latin1).is_err());
        // pFiles inside the header: the header read as names.
        let mut inside = dropfiles(&["x"], true);
        inside[0..4].copy_from_slice(&le32(4));
        assert!(drop_files(&inside, &latin1).unwrap_err().contains("inside its header"));
        // No closing NUL: the last name, or the list, runs off the end.
        let mut open = dropfiles(&[r"C:\a"], true);
        open.truncate(open.len() - 2);
        assert!(drop_files(&open, &latin1).unwrap_err().contains("closing NUL"));
        open.truncate(open.len() - 2);
        assert!(drop_files(&open, &latin1).unwrap_err().contains("closing NUL"));
        let mut open = dropfiles(&[r"C:\a"], false);
        open.truncate(open.len() - 2);
        assert!(drop_files(&open, &latin1).is_err());
        // A lone surrogate is no path.
        let mut odd = dropfiles(&[], true);
        odd.truncate(20);
        odd.extend([0x00, 0xD8, 0, 0, 0, 0]);
        assert!(drop_files(&odd, &latin1).is_err());
    }

    #[test]
    fn a_path_that_cannot_be_typed_in_quotes_is_no_file() {
        for bad in ["C:\\a\"b.txt", "C:\\a\rb", "C:\\a\nb", "C:\\a\tb", "C:\\a\u{1b}[2J", "C:\\a\u{85}b"] {
            assert!(!typeable_path(bad, true), "{bad:?}");
            assert!(drop_files(&dropfiles(&[r"C:\fine.txt", bad], true), &latin1).is_err(), "{bad:?}");
        }
        assert!(typeable_path(r"C:\Users\a b\c'd (1).png", true));
        assert!(!typeable_path("", true));
        // POSIX's single quotes hold a double quote; a control character is
        // still no path.
        assert!(typeable_path("/Users/a/say \"hi\".png", false));
        assert!(!typeable_path("/Users/a/x\ny.png", false));
        assert!(!typeable_path("", false));
    }

    #[test]
    fn a_file_list_past_the_caps_is_no_files() {
        let names: Vec<String> = (0..MAX_FILES).map(|i| format!(r"C:\f{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(drop_files(&dropfiles(&refs, true), &latin1).unwrap().len(), MAX_FILES);
        let mut more = refs.clone();
        more.push(r"C:\one-too-many");
        for wide in [true, false] {
            assert!(drop_files(&dropfiles(&more, wide), &latin1).unwrap_err().contains("more than"), "wide: {wide}");
        }
        // One path at the longest Windows has, and one unit over it.
        let longest = format!(r"C:\{}", "a".repeat(MAX_PATH_UNITS - 3));
        assert_eq!(drop_files(&dropfiles(&[&longest], true), &latin1).unwrap().len(), 1);
        let over = format!("{longest}a");
        for wide in [true, false] {
            assert!(drop_files(&dropfiles(&[&over], wide), &latin1).unwrap_err().contains("longer than"), "wide: {wide}");
        }
    }

    #[test]
    fn text_stops_at_its_nul() {
        let bytes: Vec<u8> = "héllo\0junk".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(utf16_text(&bytes), "héllo");
        assert_eq!(utf16_text(&[]), "");
    }

    #[test]
    fn a_file_url_names_its_path_decoded() {
        assert_eq!(file_url_path("file:///Users/a/My%20Shot.png"), Some(PathBuf::from("/Users/a/My Shot.png")));
        assert_eq!(file_url_path("file://localhost/tmp/x"), Some(PathBuf::from("/tmp/x")));
        assert_eq!(file_url_path("file:///tmp/%C3%A9t%C3%A9"), Some(PathBuf::from("/tmp/été")));
        assert_eq!(file_url_path("https://example.com/x"), None);
        assert_eq!(file_url_path("file:///bad%zz"), None);
        assert_eq!(file_url_path("file:///cut%2"), None);
    }
}
