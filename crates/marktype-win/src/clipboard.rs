//! Windows clipboard image extraction (PNG & CF_DIB) and UTF-8 HTML fragments.

use std::io::Cursor;

/// Encode raw RGBA/BGRA DIB pixels or return PNG bytes from clipboard.
pub fn read_clipboard_image_png() -> Result<Option<Vec<u8>>, String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::read_clipboard_image_png()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(None)
    }
}

/// CF_HTML offsets count bytes, including the ASCII header, not characters.
#[cfg(any(test, target_os = "windows"))]
fn html_fragment(bytes: &[u8]) -> Option<&str> {
    let bytes = bytes.split(|b| *b == 0).next()?;
    let data = std::str::from_utf8(bytes).ok()?;
    let field = |prefix: &str| -> Option<usize> {
        data.lines()
            .take(12)
            .find_map(|s| s.strip_prefix(prefix))?
            .trim()
            .parse()
            .ok()
    };
    if let (Some(start), Some(end)) = (field("StartFragment:"), field("EndFragment:"))
        && let Some(fragment) = data.get(start..end)
        && !fragment.trim().is_empty()
    {
        return Some(fragment);
    }
    let (_, body) = data.split_once("<!--StartFragment-->")?;
    let (body, _) = body.split_once("<!--EndFragment-->")?;
    (!body.trim().is_empty()).then_some(body)
}

pub fn read_clipboard_html() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::read_clipboard_html()
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

fn extract_channel(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let shifted = (mask >> shift) as u64;
    if shifted == 0 {
        return 0;
    }
    let val = ((pixel & mask) >> shift) as u64;
    ((val * 255) / shifted) as u8
}

/// Helper to convert top-down or bottom-up 24/32-bpp DIB payload into PNG bytes.
pub fn dib_to_png(dib_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if dib_bytes.len() < 40 {
        return Err("DIB header too short".into());
    }
    let header_size = u32::from_le_bytes(dib_bytes[0..4].try_into().unwrap()) as usize;
    if header_size < 40 || dib_bytes.len() < header_size {
        return Err("Invalid DIB header size".into());
    }
    let width = i32::from_le_bytes(dib_bytes[4..8].try_into().unwrap());
    let height_raw = i32::from_le_bytes(dib_bytes[8..12].try_into().unwrap());
    let bit_count = u16::from_le_bytes(dib_bytes[14..16].try_into().unwrap());
    let compression = u32::from_le_bytes(dib_bytes[16..20].try_into().unwrap());
    let clr_used = u32::from_le_bytes(dib_bytes[32..36].try_into().unwrap()) as usize;

    if width <= 0 || height_raw == 0 {
        return Err("Invalid DIB dimensions".into());
    }
    let top_down = height_raw < 0;
    let height = height_raw.unsigned_abs();
    let width_u = width as u32;

    if (compression == 3 || compression == 6) && header_size > 40 && header_size < 52 {
        return Err("Invalid BITFIELDS DIB header size".into());
    }
    if compression == 6 && header_size > 40 && header_size < 56 {
        return Err("Invalid ALPHABITFIELDS DIB header size".into());
    }

    // Only uncompressed BI_RGB (0), BI_BITFIELDS (3), or BI_ALPHABITFIELDS (6) supported directly
    let mask_bytes = match (compression, header_size) {
        (3, 40) => 12usize,
        (6, 40) => 16usize,
        _ => 0usize,
    };
    let palette_bytes = clr_used
        .checked_mul(4)
        .ok_or_else(|| "DIB palette overflow".to_string())?;
    let pixel_offset = header_size
        .checked_add(mask_bytes)
        .and_then(|v| v.checked_add(palette_bytes))
        .ok_or_else(|| "DIB header offset overflow".to_string())?;
    if dib_bytes.len() < pixel_offset {
        return Err("DIB payload truncated".into());
    }

    let (r_mask, g_mask, b_mask, a_mask) = if compression == 3 || compression == 6 {
        let read_u32 =
            |off: usize| -> u32 { u32::from_le_bytes(dib_bytes[off..off + 4].try_into().unwrap()) };
        let r = read_u32(40);
        let g = read_u32(44);
        let b = read_u32(48);
        let a = if compression == 6 || header_size >= 56 {
            read_u32(52)
        } else {
            let rem = !(r | g | b);
            if (rem & 0xFF00_0000) == 0xFF00_0000 {
                0xFF00_0000
            } else {
                0
            }
        };
        (r, g, b, a)
    } else {
        (
            0x00FF_0000u32,
            0x0000_FF00u32,
            0x0000_00FFu32,
            0xFF00_0000u32,
        )
    };
    let pixels = &dib_bytes[pixel_offset..];

    let w_usize = usize::try_from(width_u).map_err(|_| "DIB width overflow".to_string())?;
    let h_usize = usize::try_from(height).map_err(|_| "DIB height overflow".to_string())?;
    let rgba_len = w_usize
        .checked_mul(h_usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "DIB dimensions overflow".to_string())?;
    if rgba_len > 256 * 1024 * 1024 {
        return Err("DIB dimensions exceed 256 MiB safety limit".into());
    }
    let mut rgba = vec![0u8; rgba_len];
    match bit_count {
        32 if compression == 0 || compression == 3 || compression == 6 => {
            let row_bytes = w_usize
                .checked_mul(4)
                .ok_or_else(|| "DIB row stride overflow".to_string())?;
            let total_src = row_bytes
                .checked_mul(h_usize)
                .ok_or_else(|| "DIB source buffer overflow".to_string())?;
            if pixels.len() < total_src {
                return Err("32-bit DIB pixel buffer truncated".into());
            }
            let mut any_non_zero_alpha = false;
            for y in 0..h_usize {
                let src_y = if top_down { y } else { h_usize - 1 - y };
                let src_row = &pixels[src_y * row_bytes..(src_y + 1) * row_bytes];
                let dst_row = &mut rgba[y * row_bytes..(y + 1) * row_bytes];
                for x in 0..w_usize {
                    let px = u32::from_le_bytes(src_row[x * 4..x * 4 + 4].try_into().unwrap());
                    let r = extract_channel(px, r_mask);
                    let g = extract_channel(px, g_mask);
                    let b = extract_channel(px, b_mask);
                    let a = extract_channel(px, a_mask);
                    if a != 0 {
                        any_non_zero_alpha = true;
                    }
                    dst_row[x * 4] = r;
                    dst_row[x * 4 + 1] = g;
                    dst_row[x * 4 + 2] = b;
                    dst_row[x * 4 + 3] = a;
                }
            }
            if !any_non_zero_alpha {
                for px in rgba.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
        }
        24 if compression == 0 => {
            let unpadded = w_usize
                .checked_mul(3)
                .ok_or_else(|| "DIB row stride overflow".to_string())?;
            let row_stride = unpadded
                .checked_add(3)
                .map(|n| (n / 4) * 4)
                .ok_or_else(|| "DIB row stride overflow".to_string())?;
            let total_src = row_stride
                .checked_mul(h_usize)
                .ok_or_else(|| "DIB source buffer overflow".to_string())?;
            if pixels.len() < total_src {
                return Err("24-bit DIB pixel buffer truncated".into());
            }
            for y in 0..h_usize {
                let src_y = if top_down { y } else { h_usize - 1 - y };
                let src_row = &pixels[src_y * row_stride..];
                let dst_row = &mut rgba[y * w_usize * 4..(y + 1) * w_usize * 4];
                for x in 0..w_usize {
                    dst_row[x * 4] = src_row[x * 3 + 2];
                    dst_row[x * 4 + 1] = src_row[x * 3 + 1];
                    dst_row[x * 4 + 2] = src_row[x * 3];
                    dst_row[x * 4 + 3] = 255;
                }
            }
        }
        other => {
            return Err(format!(
                "Unsupported DIB bit count {other} / compression {compression}"
            ));
        }
    }

    let img = image::RgbaImage::from_raw(width_u, height, rgba)
        .ok_or_else(|| "Failed to construct RGBA image".to_string())?;
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(target_os = "windows")]
mod win_impl {
    use super::dib_to_png;
    use windows::Win32::Foundation::{HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::core::w;

    const CF_DIB: u32 = 8;

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    struct GlobalLockGuard(HGLOBAL);
    impl Drop for GlobalLockGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = GlobalUnlock(self.0);
            }
        }
    }

    unsafe fn read_hglobal_bytes(handle: HANDLE) -> Option<Vec<u8>> {
        let hglobal = HGLOBAL(handle.0);
        if hglobal.is_invalid() {
            return None;
        }
        let size = unsafe { GlobalSize(hglobal) };
        if size == 0 {
            return None;
        }
        let ptr = unsafe { GlobalLock(hglobal) };
        if ptr.is_null() {
            return None;
        }
        let _lock = GlobalLockGuard(hglobal);
        let slice = unsafe { std::slice::from_raw_parts(ptr as *const u8, size) };
        Some(slice.to_vec())
    }

    pub fn read_clipboard_html() -> Option<String> {
        // Keep ownership with the clipboard. The global lock is released
        // before the clipboard is closed, including on early return.
        unsafe {
            let format = RegisterClipboardFormatW(w!("HTML Format"));
            if format == 0 || IsClipboardFormatAvailable(format).is_err() {
                return None;
            }
            OpenClipboard(None).ok()?;
            let _guard = ClipboardGuard;
            let handle = GetClipboardData(format).ok()?;
            if handle.is_invalid() || GlobalSize(HGLOBAL(handle.0)) > 4 * 1024 * 1024 {
                return None;
            }
            super::html_fragment(&read_hglobal_bytes(handle)?).map(str::to_owned)
        }
    }

    pub fn read_clipboard_image_png() -> Result<Option<Vec<u8>>, String> {
        unsafe {
            if OpenClipboard(None).is_err() {
                return Ok(None);
            }
            let _guard = ClipboardGuard;

            let png_fmt = RegisterClipboardFormatW(w!("PNG"));
            if png_fmt != 0
                && IsClipboardFormatAvailable(png_fmt).is_ok()
                && let Ok(handle) = GetClipboardData(png_fmt)
                && let Some(bytes) = read_hglobal_bytes(handle)
            {
                return Ok(Some(bytes));
            }

            if IsClipboardFormatAvailable(CF_DIB).is_ok()
                && let Ok(handle) = GetClipboardData(CF_DIB)
                && let Some(dib) = read_hglobal_bytes(handle)
            {
                return dib_to_png(&dib).map(Some);
            }
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_clipboard_offsets_are_bytes_and_markers_are_optional() {
        let header = |a, b| {
            format!("Version:1.0\r\nStartFragment:{a:010}\r\nEndFragment:{b:010}\r\n<html>例")
        };
        let start = header(0, 0).len();
        let text = "<b>标题🌱</b>";
        let data = format!("{}{text}</html>\0\x01", header(start, start + text.len()));
        assert_eq!(html_fragment(data.as_bytes()), Some(text));
        assert_eq!(
            html_fragment(format!("{}甲", header(start + 1, start + 3)).as_bytes()),
            None
        );
        assert_eq!(
            html_fragment(
                b"StartFragment:-1\nEndFragment:-1\n<!--StartFragment-->ok<!--EndFragment-->"
            ),
            Some("ok")
        );
        assert_eq!(html_fragment(b"\xff"), None);
    }

    fn make_dib_header(width: i32, height: i32, bpp: u16) -> Vec<u8> {
        let mut buf = vec![0u8; 40];
        buf[0..4].copy_from_slice(&40u32.to_le_bytes());
        buf[4..8].copy_from_slice(&width.to_le_bytes());
        buf[8..12].copy_from_slice(&height.to_le_bytes());
        buf[12..14].copy_from_slice(&1u16.to_le_bytes());
        buf[14..16].copy_from_slice(&bpp.to_le_bytes());
        buf
    }

    #[test]
    fn dib_to_png_converts_24_and_32_bit_bitmaps() {
        // 2x2 24-bit bottom-up DIB (each row padded to 8 bytes)
        let mut dib24 = make_dib_header(2, 2, 24);
        dib24.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0]); // row 0 + 2 padding bytes
        dib24.extend_from_slice(&[0, 0, 255, 255, 255, 255, 0, 0]); // row 1 + 2 padding bytes
        let png24 = dib_to_png(&dib24).unwrap();
        assert!(png24.starts_with(b"\x89PNG\r\n\x1a\n"));

        // 2x1 32-bit top-down DIB
        let mut dib32 = make_dib_header(2, -1, 32);
        dib32.extend_from_slice(&[10, 20, 30, 0, 40, 50, 60, 0]);
        let png32 = dib_to_png(&dib32).unwrap();
        assert!(png32.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn dib_to_png_rejects_truncated_headers() {
        assert!(dib_to_png(&[1, 2, 3]).is_err());
    }

    #[test]
    fn dib_to_png_rejects_dimension_overflow_without_panicking() {
        let mut huge = make_dib_header(i32::MAX, i32::MIN, 32);
        huge.extend_from_slice(&[0u8; 32]);
        let err = dib_to_png(&huge).unwrap_err();
        assert!(err.contains("overflow") || err.contains("limit"));
    }

    #[test]
    fn dib_to_png_preserves_fully_transparent_rows_when_image_has_alpha() {
        // 1x2 top-down 32-bit BGRA: row 0 transparent, row 1 opaque
        let mut dib = make_dib_header(1, -2, 32);
        dib.extend_from_slice(&[10, 20, 30, 0]);
        dib.extend_from_slice(&[40, 50, 60, 255]);
        let png = dib_to_png(&dib).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10, 0]);
        assert_eq!(img.get_pixel(0, 1).0, [60, 50, 40, 255]);
    }

    #[test]
    fn dib_to_png_decodes_bi_bitfields_masks_and_bi_clr_used_offset() {
        let mut dib = make_dib_header(1, -1, 32);
        dib[16..20].copy_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
        dib[32..36].copy_from_slice(&1u32.to_le_bytes()); // biClrUsed = 1 palette entry (4 bytes)
        dib.extend_from_slice(&0x0000_00FFu32.to_le_bytes()); // R mask
        dib.extend_from_slice(&0x0000_FF00u32.to_le_bytes()); // G mask
        dib.extend_from_slice(&0x00FF_0000u32.to_le_bytes()); // B mask
        dib.extend_from_slice(&[99, 99, 99, 99]); // skipped palette entry
        dib.extend_from_slice(&[12, 34, 56, 200]); // RGBA pixel matching those masks
        let png = dib_to_png(&dib).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [12, 34, 56, 200]);
    }
}
