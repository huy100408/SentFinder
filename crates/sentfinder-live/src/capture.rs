#[cfg(any(windows, target_os = "macos"))]
use anyhow::Context;
use anyhow::{Result, bail, ensure};
use image::{DynamicImage, ExtendedColorType, RgbaImage, codecs::jpeg::JpegEncoder, imageops};

/// The output size budget in bytes, exclusive.
pub const MAX_JPEG_BYTES: usize = 200_000;

/// Capture the primary display and return JPEG bytes and their encoded dimensions.
pub fn capture_jpeg(max_w: u32) -> Result<(Vec<u8>, u32, u32)> {
    ensure!(max_w > 0, "JPEG width must be positive");
    encode_jpeg(capture_image()?, max_w)
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn capture_image() -> Result<RgbaImage> {
    #[cfg(target_os = "macos")]
    // SAFETY: Core Graphics' permission preflight takes no arguments and has no preconditions.
    if !unsafe { objc2_core_graphics::CGPreflightScreenCaptureAccess() } {
        bail!(
            "Screen Recording permission is required. Grant it in System Settings → Privacy & Security → Screen Recording, then restart SentFinder."
        );
    }

    for monitor in
        xcap::Monitor::all().context("could not enumerate displays in this desktop session")?
    {
        if monitor
            .is_primary()
            .context("could not identify the primary display")?
        {
            return monitor
                .capture_image()
                .context("could not capture the primary display");
        }
    }
    bail!("no primary display available in this desktop session")
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn capture_image() -> Result<RgbaImage> {
    bail!("live screen capture is currently supported on Windows and macOS only")
}

pub(crate) fn encode_jpeg(image: RgbaImage, max_w: u32) -> Result<(Vec<u8>, u32, u32)> {
    ensure!(
        max_w > 0 && image.width() > 0 && image.height() > 0,
        "invalid JPEG dimensions"
    );
    let max_w = max_w.min(u16::MAX.into());
    let image = DynamicImage::ImageRgba8(image);
    let mut rgb = if image.width() > max_w || image.height() > u16::MAX.into() {
        image.thumbnail(max_w, u16::MAX.into()).into_rgb8()
    } else {
        image.into_rgb8()
    };
    loop {
        let (w, h) = rgb.dimensions();
        let mut bytes = Vec::new();
        for quality in [60, 45] {
            bytes.clear();
            JpegEncoder::new_with_quality(&mut bytes, quality).encode(
                rgb.as_raw(),
                w,
                h,
                ExtendedColorType::Rgb8,
            )?;
            if bytes.len() < MAX_JPEG_BYTES {
                return Ok((bytes, w, h));
            }
        }
        // On noisy/high-detail screens prefer lower resolution to an unbounded transfer.
        rgb = DynamicImage::ImageRgb8(rgb)
            .thumbnail((w * 3 / 4).max(1), (h * 3 / 4).max(1))
            .into_rgb8();
    }
}

/// A compact RGB thumbnail signature, with tolerance for tiny changes (e.g. a cursor).
pub(crate) struct Signature {
    dimensions: (u32, u32),
    thumbnail: RgbaImage,
}

impl Signature {
    pub(crate) fn from_image(image: &RgbaImage) -> Self {
        Self {
            dimensions: image.dimensions(),
            thumbnail: imageops::thumbnail(image, 80, 45),
        }
    }

    pub(crate) fn similar(&self, other: &Self) -> bool {
        self.dimensions == other.dimensions
            && self
                .thumbnail
                .pixels()
                .zip(other.thumbnail.pixels())
                .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 7))
                .take(4)
                .count()
                < 4
    }
}
