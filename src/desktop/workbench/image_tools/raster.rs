//! Non-destructive image edits. Work on one bounded raster at a time and keep
//! uploads byte-for-byte identical unless the user enabled a transformation.

use super::tr_image;
use crate::desktop::media::{ImagePayload, MediaFormat};
use crate::preferences::Preferences;
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader,
    codecs::jpeg::JpegEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
    imageops::FilterType as ResizeFilter,
};
use std::borrow::Cow;
use std::io::Cursor;

const MAX_PIXELS: u64 = 32_000_000;
const MAX_SIDE: u32 = 32_768;
pub(in crate::desktop::workbench) const MAX_SOURCE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop::workbench) struct UploadOptions {
    pub compress: bool,
    pub webp: bool,
    pub max_width: u32,
    pub quality: u8,
}

impl UploadOptions {
    pub fn saved(prefs: &Preferences) -> Self {
        Self {
            compress: prefs.upload_compress,
            webp: prefs.upload_webp,
            max_width: prefs
                .upload_max_width
                .min(crate::image_size::MAX_IMAGE_WIDTH),
            quality: 82,
        }
    }

    pub fn effective_quality(self) -> u8 {
        if self.quality == 0 {
            82
        } else {
            self.quality.clamp(50, 95)
        }
    }

    pub fn enabled(self) -> bool {
        self.compress || self.webp || self.max_width > 0
    }

    pub fn prepare(
        self,
        payload: &ImagePayload,
        english: bool,
    ) -> Result<Cow<'_, ImagePayload>, String> {
        if !self.enabled() || !editable(payload) {
            return Ok(Cow::Borrowed(payload));
        }
        let edit = Edit {
            output: self,
            ..Default::default()
        };
        let result = edit.process(payload, english)?;
        Ok(Cow::Owned(result.payload))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Crop {
    pub x: u32,
    pub y: u32,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Edit {
    pub crop: Crop,
    pub turns: u8,
    pub output: UploadOptions,
}

pub(super) struct Edited {
    pub payload: ImagePayload,
    pub original: (u32, u32),
    pub size: (u32, u32),
}

// An APNG acTL chunk must precede IDAT. WebP's animation feature bit is
// in the first byte of the VP8X payload. Do not silently flatten animations.
fn editable(payload: &ImagePayload) -> bool {
    let b = payload.bytes.as_slice();
    match payload.format {
        MediaFormat::Svg | MediaFormat::Gif => false,
        MediaFormat::Png => {
            let mut at = 8;
            while let Some(chunk) = b.get(at..at + 8) {
                match &chunk[4..8] {
                    b"acTL" => return false,
                    b"IDAT" => break,
                    _ => {
                        let len = u32::from_be_bytes(chunk[..4].try_into().unwrap()) as usize;
                        if len > b.len() {
                            break;
                        }
                        at += 12 + len;
                    }
                }
            }
            true
        }
        MediaFormat::Webp => {
            !(b.get(12..16) == Some(b"VP8X") && b.get(20).is_some_and(|f| f & 2 != 0))
        }
        MediaFormat::Jpeg => true,
    }
}

fn decode(payload: &ImagePayload, english: bool) -> Result<DynamicImage, String> {
    let bad = tr_image(
        english,
        "图片损坏或无法解码。",
        "The image could not be decoded.",
    );
    let too_large = tr_image(
        english,
        "图片过大，无法安全处理。",
        "Image exceeds the editing size limit.",
    );
    if payload.bytes.len() > MAX_SOURCE_BYTES {
        return Err(too_large.into());
    }
    if !editable(payload) {
        return Err(tr_image(
            english,
            "只能编辑静态 PNG、JPEG 或 WebP 图片。",
            "Edit a still PNG, JPEG or WebP image.",
        )
        .into());
    }
    let format = match payload.format {
        MediaFormat::Jpeg => ImageFormat::Jpeg,
        MediaFormat::Png => ImageFormat::Png,
        MediaFormat::Webp => ImageFormat::WebP,
        _ => unreachable!(),
    };
    let mut reader = ImageReader::with_format(Cursor::new(&payload.bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| bad)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return Err(too_large.into());
    }
    let orientation = decoder.orientation().map_err(|_| bad)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| bad)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn encode(
    image: DynamicImage,
    format: MediaFormat,
    compress: bool,
    quality: u8,
) -> image::ImageResult<Vec<u8>> {
    let mut bytes = Vec::new();
    match format {
        MediaFormat::Jpeg => {
            JpegEncoder::new_with_quality(&mut bytes, if compress { quality } else { 94 })
                .encode_image(&image.into_rgb8())?;
        }
        MediaFormat::Png => {
            let compression = if compress {
                CompressionType::Best
            } else {
                CompressionType::Default
            };
            // Keep grayscale and 16-bit PNG samples at their original depth.
            PngEncoder::new_with_quality(&mut bytes, compression, FilterType::Adaptive)
                .write_image(
                    image.as_bytes(),
                    image.width(),
                    image.height(),
                    image.color().into(),
                )?;
        }
        MediaFormat::Webp => {
            let rgba = image.into_rgba8();
            image::codecs::webp::WebPEncoder::new_lossless(&mut bytes).write_image(
                &rgba,
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )?;
        }
        _ => unreachable!(),
    }
    Ok(bytes)
}

impl Edit {
    pub fn process(self, source: &ImagePayload, english: bool) -> Result<Edited, String> {
        let mut image = decode(source, english)?;
        let original = (image.width(), image.height());
        let crop = self.crop;
        let w = crop
            .width
            .unwrap_or_else(|| original.0.saturating_sub(crop.x));
        let h = crop
            .height
            .unwrap_or_else(|| original.1.saturating_sub(crop.y));
        if w == 0
            || h == 0
            || crop.x.checked_add(w).is_none_or(|end| end > original.0)
            || crop.y.checked_add(h).is_none_or(|end| end > original.1)
        {
            let msg = tr_image(
                english,
                "裁剪区域超出原图范围",
                "Crop exceeds original dimensions",
            );
            return Err(format!("{msg} ({} × {} px)", original.0, original.1));
        }
        let crop_needed = (w, h) != original;
        if crop_needed {
            image = image.crop_imm(crop.x, crop.y, w, h);
        }
        image = match self.turns % 4 {
            1 => image.rotate90(),
            2 => image.rotate180(),
            3 => image.rotate270(),
            _ => image,
        };
        let max_w = self.output.max_width;
        let resize = max_w > 0 && image.width() > max_w;
        if resize {
            let h = (f64::from(image.height()) * f64::from(max_w) / f64::from(image.width()))
                .round() as u32;
            image = image.resize_exact(max_w, h.max(1), ResizeFilter::Lanczos3);
        }
        let size = (image.width(), image.height());
        let format = if self.output.webp {
            MediaFormat::Webp
        } else {
            source.format
        };
        let same =
            format == source.format && !crop_needed && !resize && self.turns.is_multiple_of(4);
        if same && !self.output.compress {
            return Ok(Edited {
                payload: source.clone(),
                original,
                size,
            });
        }
        let bytes = encode(
            image,
            format,
            self.output.compress,
            self.output.effective_quality(),
        )
        .map_err(|_| tr_image(english, "图片编码失败。", "Could not encode this image."))?;
        let payload = if same && bytes.len() >= source.bytes.len() {
            source.clone()
        } else {
            ImagePayload {
                bytes,
                format,
                alt: source.alt.clone(),
                original_name: None,
            }
        };
        Ok(Edited {
            payload,
            original,
            size,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn sample() -> ImagePayload {
        let image = RgbaImage::from_fn(12, 8, |x, y| Rgba([x as u8, y as u8, 200, 80]));
        ImagePayload {
            bytes: encode(DynamicImage::ImageRgba8(image), MediaFormat::Png, false, 82).unwrap(),
            format: MediaFormat::Png,
            alt: "图注".into(),
            original_name: None,
        }
    }

    #[test]
    fn crop_before_rotation_preserves_order_and_alpha_in_webp() {
        let original = sample();
        let edit = Edit {
            crop: Crop {
                x: 2,
                y: 3,
                width: Some(7),
                height: Some(4),
            },
            turns: 1,
            output: UploadOptions {
                webp: true,
                ..Default::default()
            },
        };
        let copy = edit.process(&original, true).unwrap();
        assert_eq!(copy.original, (12, 8));
        assert_eq!(copy.size, (4, 7));
        assert_eq!(copy.payload.format, MediaFormat::Webp);
        let image = decode(&copy.payload, true).unwrap().to_rgba8();
        assert_eq!(image.get_pixel(0, 0), &Rgba([2, 6, 200, 80]));
        assert_eq!(original, sample());
        assert_eq!(copy.payload.alt, "图注");
    }

    #[test]
    fn rotating_a_high_depth_png_does_not_discard_precision() {
        let original =
            image::ImageBuffer::from_fn(3, 2, |x, y| image::Luma([1000 + (x * 10 + y) as u16]));
        let mut source = sample();
        source.bytes = encode(
            DynamicImage::ImageLuma16(original.clone()),
            MediaFormat::Png,
            false,
            90,
        )
        .unwrap();
        let result = Edit {
            turns: 1,
            ..Default::default()
        }
        .process(&source, true)
        .unwrap();
        let decoded = decode(&result.payload, true).unwrap();
        assert_eq!(decoded.color(), image::ColorType::L16);
        assert_eq!(decoded.into_luma16(), image::imageops::rotate90(&original));
    }

    #[test]
    fn compression_never_upscales_or_enlarges_an_unchanged_format() {
        let source = sample();
        let mut settings = UploadOptions::default();
        assert!(matches!(
            settings.prepare(&source, true),
            Ok(Cow::Borrowed(_))
        ));
        settings.max_width = 500;
        settings.compress = true;
        let unchanged = settings.prepare(&source, true).unwrap();
        assert!(unchanged.bytes.len() <= source.bytes.len());
        settings.max_width = 6;
        let scaled = settings.prepare(&source, true).unwrap();
        let image = decode(&scaled, true).unwrap();
        assert_eq!((image.width(), image.height()), (6, 4));
    }

    #[test]
    fn invalid_bounds_and_malformed_images_do_not_create_an_output() {
        let mut source = sample();
        for crop in [
            Crop {
                x: 12,
                ..Default::default()
            },
            Crop {
                height: Some(0),
                ..Default::default()
            },
            Crop {
                y: u32::MAX,
                height: Some(1),
                ..Default::default()
            },
        ] {
            assert!(
                Edit {
                    crop,
                    ..Default::default()
                }
                .process(&source, true)
                .is_err()
            );
        }
        source.bytes.clear();
        assert!(Edit::default().process(&source, false).is_err());
    }

    #[test]
    fn uploading_animations_and_svg_keeps_the_original_bytes() {
        let settings = UploadOptions {
            webp: true,
            compress: true,
            max_width: 10,
            quality: 0,
        };
        for (fmt, bytes) in [
            (MediaFormat::Gif, b"GIF89a".as_slice()),
            (MediaFormat::Svg, b"<svg/>"),
            (MediaFormat::Png, b"\x89PNG\r\n\x1a\n\0\0\0\x08acTL"),
            (MediaFormat::Webp, b"RIFF\0\0\0\0WEBPVP8X\0\0\0\0\x02"),
        ] {
            let source = ImagePayload {
                format: fmt,
                bytes: bytes.to_vec(),
                ..sample()
            };
            assert_eq!(settings.prepare(&source, true).unwrap().as_ref(), &source);
            assert!(Edit::default().process(&source, true).is_err());
        }
    }
}
