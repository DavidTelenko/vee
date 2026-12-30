use std::io::Cursor;
use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, Result};
use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::imageops::FilterType;
use image::{ExtendedColorType, ImageEncoder, ImageFormat, ImageReader};

/// Maximum pixel dimension (width or height) sent to the terminal.
/// Larger images are downscaled proportionally to keep PTY transmission fast and responsive.
pub const MAX_ENCODED_DIMENSION: u32 = 2048;

/// Minimum target pixel dimension (longest side) when rasterizing small vector SVGs
/// (such as 24×24 icons) so terminal previews remain crisp.
pub const MIN_SVG_PREVIEW_DIMENSION: u32 = 512;

/// Native PNG files at or below this byte size and within [`MAX_ENCODED_DIMENSION`]
/// are transmitted directly without decoding or re-encoding.
pub const MAX_PASSTHROUGH_PNG_BYTES: u64 = 4 * 1024 * 1024;

/// Raster image file extensions handled by `vee-image`.
/// Note: `.svg` is intentionally omitted so vector XML remains editable as source text.
pub const SUPPORTED_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff", "tga", "pbm", "pgm", "ppm",
    "pam", "qoi",
];

/// Lightweight metadata extracted from an image file header without full pixel decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInfo {
    pub width: u32,
    pub height: u32,
    pub format_name: &'static str,
    pub file_size: u64,
}

/// Decoded/normalized PNG payload ready for Kitty Graphics Protocol (`f=100`) transmission.
#[derive(Debug, Clone)]
pub struct PreparedImage {
    pub info: ImageInfo,
    pub png_bytes: Vec<u8>,
    pub encoded_width: u32,
    pub encoded_height: u32,
}

/// Returns `true` if `path` has a recognized raster image extension (case-insensitive).
pub fn is_image_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SUPPORTED_IMAGE_EXTENSIONS.contains(&lower.as_str())
}

/// Returns `true` if `path` has an `.svg` or `.svgz` extension (case-insensitive).
pub fn is_svg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
}

/// Heuristic check for whether in-memory text looks like an SVG document.
pub fn looks_like_svg(text: &str) -> bool {
    let prefix: String = text.chars().take(2048).collect();
    prefix.to_ascii_lowercase().contains("<svg")
}

fn shared_font_resolver() -> &'static resvg::usvg::FontdbResolver {
    static FONT_RESOLVER: OnceLock<resvg::usvg::FontdbResolver> = OnceLock::new();
    FONT_RESOLVER.get_or_init(resvg::usvg::FontdbResolver::system)
}

/// Rasterizes raw SVG (or SVGZ) bytes into a PNG [`PreparedImage`] using `resvg`.
pub fn render_svg_to_png(svg_bytes: &[u8], resources_dir: Option<&Path>) -> Result<PreparedImage> {
    let opt = resvg::usvg::Options {
        resources_dir: resources_dir.map(Path::to_path_buf),
        ..resvg::usvg::Options::default()
    };
    let resolvers = resvg::usvg::Resolvers {
        font: shared_font_resolver(),
        ..resvg::usvg::Resolvers::default()
    };
    let tree = resvg::usvg::Tree::from_data(svg_bytes, &opt, &resolvers)
        .map_err(|e| anyhow::anyhow!("failed to parse SVG: {e}"))?;
    let size = tree.size();
    let src_w = size.width();
    let src_h = size.height();
    if src_w <= 0.0 || src_h <= 0.0 || !src_w.is_finite() || !src_h.is_finite() {
        anyhow::bail!("SVG has invalid dimensions ({src_w}x{src_h})");
    }

    let max_side = src_w.max(src_h);
    let scale = if max_side > MAX_ENCODED_DIMENSION as f32 {
        MAX_ENCODED_DIMENSION as f32 / max_side
    } else if max_side < MIN_SVG_PREVIEW_DIMENSION as f32 {
        MIN_SVG_PREVIEW_DIMENSION as f32 / max_side
    } else {
        1.0
    };
    let px_w = (src_w * scale)
        .round()
        .clamp(1.0, MAX_ENCODED_DIMENSION as f32) as u32;
    let px_h = (src_h * scale)
        .round()
        .clamp(1.0, MAX_ENCODED_DIMENSION as f32) as u32;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(px_w, px_h)
        .ok_or_else(|| anyhow::anyhow!("failed to allocate {px_w}x{px_h} pixmap for SVG"))?;
    let transform =
        resvg::tiny_skia::Transform::from_scale(px_w as f32 / src_w, px_h as f32 / src_h);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let png_bytes = pixmap
        .encode_png()
        .context("failed to encode rendered SVG as PNG")?;

    Ok(PreparedImage {
        info: ImageInfo {
            width: px_w,
            height: px_h,
            format_name: "SVG",
            file_size: svg_bytes.len() as u64,
        },
        png_bytes,
        encoded_width: px_w,
        encoded_height: px_h,
    })
}

/// Rasterizes raw SVG bytes into a PNG file at `out_path` and returns its [`ImageInfo`].
pub fn render_svg_to_png_file(
    svg_bytes: &[u8],
    resources_dir: Option<&Path>,
    out_path: &Path,
) -> Result<ImageInfo> {
    let prepared = render_svg_to_png(svg_bytes, resources_dir)?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create SVG preview dir '{}'", parent.display()))?;
    }
    std::fs::write(out_path, &prepared.png_bytes)
        .with_context(|| format!("failed to write SVG preview '{}'", out_path.display()))?;
    Ok(prepared.info)
}

/// Formats a byte count into a human-readable string (e.g. `12.4 KB`, `3.2 MB`).
pub fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn format_label(fmt: Option<ImageFormat>, path: &Path) -> &'static str {
    match fmt {
        Some(ImageFormat::Png) => "PNG",
        Some(ImageFormat::Jpeg) => "JPEG",
        Some(ImageFormat::Gif) => "GIF",
        Some(ImageFormat::WebP) => "WebP",
        Some(ImageFormat::Bmp) => "BMP",
        Some(ImageFormat::Ico) => "ICO",
        Some(ImageFormat::Tiff) => "TIFF",
        Some(ImageFormat::Tga) => "TGA",
        Some(ImageFormat::Pnm) => "PNM",
        Some(ImageFormat::Qoi) => "QOI",
        _ => match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("png") => "PNG",
            Some("jpg" | "jpeg") => "JPEG",
            Some("gif") => "GIF",
            Some("webp") => "WebP",
            Some("bmp") => "BMP",
            Some("ico") => "ICO",
            Some("tif" | "tiff") => "TIFF",
            Some("tga") => "TGA",
            Some("pbm" | "pgm" | "ppm" | "pam") => "PNM",
            Some("qoi") => "QOI",
            _ => "IMAGE",
        },
    }
}

/// Reads image format and pixel dimensions from file headers without full decoding.
pub fn probe_image_info(path: &Path) -> Result<ImageInfo> {
    let meta = std::fs::metadata(path)
        .with_context(|| format!("failed to stat image '{}'", path.display()))?;
    let file_size = meta.len();
    let reader = ImageReader::open(path)
        .with_context(|| format!("failed to open image '{}'", path.display()))?
        .with_guessed_format()
        .with_context(|| format!("failed to detect image format for '{}'", path.display()))?;
    let fmt = reader.format();
    let (width, height) = reader
        .into_dimensions()
        .with_context(|| format!("failed to read dimensions for '{}'", path.display()))?;
    if width == 0 || height == 0 {
        anyhow::bail!(
            "image '{}' has zero dimensions ({width}x{height})",
            path.display()
        );
    }
    Ok(ImageInfo {
        width,
        height,
        format_name: format_label(fmt, path),
        file_size,
    })
}

/// Prepares an image file for Kitty Graphics Protocol (`f=100` PNG) transmission.
///
/// Native PNG files within [`MAX_ENCODED_DIMENSION`] and [`MAX_PASSTHROUGH_PNG_BYTES`] are
/// read directly without re-encoding; other formats or oversized images are decoded,
/// downscaled proportionally if needed, and encoded as fast PNG.
pub fn prepare_image(path: &Path) -> Result<PreparedImage> {
    let meta = std::fs::metadata(path)
        .with_context(|| format!("failed to stat image '{}'", path.display()))?;
    let file_size = meta.len();

    let reader = ImageReader::open(path)
        .with_context(|| format!("failed to open image '{}'", path.display()))?
        .with_guessed_format()
        .with_context(|| format!("failed to detect image format for '{}'", path.display()))?;
    let fmt = reader.format();
    let format_name = format_label(fmt, path);

    // Fast path: native PNG that already fits within size and dimension limits.
    if fmt == Some(ImageFormat::Png) && file_size <= MAX_PASSTHROUGH_PNG_BYTES {
        let (width, height) = reader
            .into_dimensions()
            .with_context(|| format!("failed to read PNG dimensions for '{}'", path.display()))?;
        if width == 0 || height == 0 {
            anyhow::bail!(
                "image '{}' has zero dimensions ({width}x{height})",
                path.display()
            );
        }
        if width <= MAX_ENCODED_DIMENSION && height <= MAX_ENCODED_DIMENSION {
            let png_bytes = std::fs::read(path)
                .with_context(|| format!("failed to read PNG '{}'", path.display()))?;
            return Ok(PreparedImage {
                info: ImageInfo {
                    width,
                    height,
                    format_name,
                    file_size,
                },
                png_bytes,
                encoded_width: width,
                encoded_height: height,
            });
        }
        // Oversized PNG: reopen to decode and downscale.
        return decode_and_encode_png(path, format_name, file_size);
    }

    let decoded = reader
        .decode()
        .with_context(|| format!("failed to decode image '{}'", path.display()))?;
    encode_dynamic_image(decoded, format_name, file_size)
}

fn decode_and_encode_png(
    path: &Path,
    format_name: &'static str,
    file_size: u64,
) -> Result<PreparedImage> {
    let decoded = ImageReader::open(path)
        .with_context(|| format!("failed to reopen image '{}'", path.display()))?
        .with_guessed_format()
        .with_context(|| format!("failed to detect image format for '{}'", path.display()))?
        .decode()
        .with_context(|| format!("failed to decode image '{}'", path.display()))?;
    encode_dynamic_image(decoded, format_name, file_size)
}

fn encode_dynamic_image(
    decoded: image::DynamicImage,
    format_name: &'static str,
    file_size: u64,
) -> Result<PreparedImage> {
    let orig_w = decoded.width();
    let orig_h = decoded.height();
    if orig_w == 0 || orig_h == 0 {
        anyhow::bail!("decoded image has zero dimensions ({orig_w}x{orig_h})");
    }

    let resized = if orig_w > MAX_ENCODED_DIMENSION || orig_h > MAX_ENCODED_DIMENSION {
        decoded.resize(
            MAX_ENCODED_DIMENSION,
            MAX_ENCODED_DIMENSION,
            FilterType::Triangle,
        )
    } else {
        decoded
    };
    let rgba = resized.to_rgba8();
    let encoded_width = rgba.width();
    let encoded_height = rgba.height();

    let mut png_bytes = Vec::new();
    let encoder = PngEncoder::new_with_quality(
        Cursor::new(&mut png_bytes),
        CompressionType::Fast,
        PngFilterType::Sub,
    );
    encoder
        .write_image(
            rgba.as_raw(),
            encoded_width,
            encoded_height,
            ExtendedColorType::Rgba8,
        )
        .context("failed to encode image as PNG")?;

    Ok(PreparedImage {
        info: ImageInfo {
            width: orig_w,
            height: orig_h,
            format_name,
            file_size,
        },
        png_bytes,
        encoded_width,
        encoded_height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use tempfile::tempdir;

    #[test]
    fn recognizes_raster_extensions_and_excludes_svg_and_text() {
        for ext in [
            "png", "PNG", "jpg", "JPEG", "gif", "webp", "bmp", "ico", "tiff", "tga", "qoi",
        ] {
            assert!(is_image_path(Path::new(&format!("photo.{ext}"))), "{ext}");
        }
        for non_img in [
            "diagram.svg",
            "main.rs",
            "README.md",
            "archive.tar.gz",
            "noext",
        ] {
            assert!(!is_image_path(Path::new(non_img)), "{non_img}");
        }
    }

    #[test]
    fn probes_and_prepares_png_passthrough_and_jpeg_reencode() {
        let dir = tempdir().unwrap();
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(32, 16, Rgba([255, 80, 40, 255]));

        let png_path = dir.path().join("sample.png");
        img.save(&png_path).unwrap();
        let raw_png = std::fs::read(&png_path).unwrap();

        let info = probe_image_info(&png_path).unwrap();
        assert_eq!(info.width, 32);
        assert_eq!(info.height, 16);
        assert_eq!(info.format_name, "PNG");
        assert_eq!(info.file_size, raw_png.len() as u64);

        let prepared_png = prepare_image(&png_path).unwrap();
        assert_eq!(
            prepared_png.png_bytes, raw_png,
            "small PNG should pass through directly"
        );
        assert_eq!(prepared_png.encoded_width, 32);
        assert_eq!(prepared_png.encoded_height, 16);

        // Save as JPEG -> must re-encode to valid PNG bytes
        let jpg_path = dir.path().join("sample.jpg");
        image::DynamicImage::ImageRgba8(img)
            .to_rgb8()
            .save(&jpg_path)
            .unwrap();
        let prepared_jpg = prepare_image(&jpg_path).unwrap();
        assert_eq!(prepared_jpg.info.format_name, "JPEG");
        assert_eq!(prepared_jpg.info.width, 32);
        assert_eq!(prepared_jpg.info.height, 16);
        assert!(prepared_jpg.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn formats_file_sizes_readably() {
        assert_eq!(format_file_size(512), "512 B");
        assert_eq!(format_file_size(2048), "2.0 KB");
        assert_eq!(format_file_size(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn renders_svg_to_png_with_upscaling_downscaling_and_error_reporting() {
        assert!(is_svg_path(Path::new("icon.svg")));
        assert!(is_svg_path(Path::new("LOGO.SVGZ")));
        assert!(!is_svg_path(Path::new("photo.png")));
        assert!(looks_like_svg(
            "<?xml version=\"1.0\"?><svg width=\"10\" height=\"10\"/>"
        ));
        assert!(!looks_like_svg("fn main() {}"));

        // Small 24x24 icon upscales to 512x512 crisp PNG
        let small_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">
            <rect x="2" y="2" width="20" height="20" fill="#ff5500"/>
        </svg>"##;
        let prepared = render_svg_to_png(small_svg, None).unwrap();
        assert_eq!(prepared.info.format_name, "SVG");
        assert_eq!(prepared.encoded_width, MIN_SVG_PREVIEW_DIMENSION);
        assert_eq!(prepared.encoded_height, MIN_SVG_PREVIEW_DIMENSION);
        assert!(prepared.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        // Large 4000x2000 SVG downscales proportionally to 2048x1024
        let large_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="2000">
            <circle cx="2000" cy="1000" r="800" fill="#00aa88"/>
        </svg>"##;
        let large = render_svg_to_png(large_svg, None).unwrap();
        assert_eq!(large.encoded_width, MAX_ENCODED_DIMENSION);
        assert_eq!(large.encoded_height, MAX_ENCODED_DIMENSION / 2);

        // Render to PNG file and verify readable by probe_image_info
        let dir = tempdir().unwrap();
        let out = dir.path().join("preview.png");
        let info = render_svg_to_png_file(small_svg, None, &out).unwrap();
        assert_eq!(info.format_name, "SVG");
        assert_eq!(info.width, MIN_SVG_PREVIEW_DIMENSION);
        let probed = probe_image_info(&out).unwrap();
        assert_eq!(probed.width, MIN_SVG_PREVIEW_DIMENSION);
        assert_eq!(probed.format_name, "PNG");

        // Malformed SVG returns an error
        assert!(render_svg_to_png(b"not an svg", None).is_err());
    }
}
