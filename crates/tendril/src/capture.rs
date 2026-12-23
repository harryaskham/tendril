use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use image::codecs::jpeg::JpegEncoder;
use image::{
    DynamicImage, GenericImageView, ImageFormat as RasterImageFormat, RgbaImage,
    imageops::FilterType,
};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::config::ImageFormat;
use crate::error::TendrilError;
use crate::model::{Bounds, CaptureInput, CaptureOutput, CoordinateTransform, TargetSelector};
use crate::platform::{
    CaptureArtifact, CaptureRequest as PlatformCaptureRequest, CaptureTargetKind, PlatformAdapter,
    TargetDescriptor as PlatformTargetDescriptor, TargetDiscoveryRequest,
};

pub(crate) fn execute_capture(
    input: &CaptureInput,
    adapter: &dyn PlatformAdapter,
) -> Result<CaptureOutput, TendrilError> {
    let target = resolve_target(input, adapter)?;
    ensure_capture_supported(&target)?;
    adapter.capture_support(target.kind)?;

    let artifact = adapter.capture(&PlatformCaptureRequest {
        target: target.kind,
        target_id: target.id.clone(),
        timeout_ms: input.timeout_ms,
    })?;

    build_capture_output(input, &target, artifact, &adapter.info())
}

fn resolve_target(
    input: &CaptureInput,
    adapter: &dyn PlatformAdapter,
) -> Result<PlatformTargetDescriptor, TendrilError> {
    let inventory = adapter.discover_targets(&TargetDiscoveryRequest)?;
    inventory
        .targets
        .into_iter()
        .find(|target| {
            target.id == input.target.id() && matches_target_kind(&input.target, target.kind)
        })
        .ok_or_else(|| {
            TendrilError::target_not_found(
                match input.target.kind() {
                    crate::model::TargetKind::Window => "window",
                    crate::model::TargetKind::Display => "display",
                },
                input.target.id(),
            )
        })
}

fn matches_target_kind(target: &TargetSelector, platform_kind: CaptureTargetKind) -> bool {
    matches!(
        (target, platform_kind),
        (TargetSelector::Window { .. }, CaptureTargetKind::Window)
            | (TargetSelector::Display { .. }, CaptureTargetKind::Display)
    )
}

fn ensure_capture_supported(target: &PlatformTargetDescriptor) -> Result<(), TendrilError> {
    if target.capture_supported {
        Ok(())
    } else {
        Err(TendrilError::unsupported_capability(
            "capture_not_supported_for_target",
            format!("target `{}` does not support capture", target.id),
            Some(serde_json::json!({
                "target_id": target.id,
                "target_kind": target.kind,
                "diagnostics": target.diagnostics,
            })),
        ))
    }
}

fn build_capture_output(
    input: &CaptureInput,
    target: &PlatformTargetDescriptor,
    artifact: CaptureArtifact,
    adapter: &crate::platform::AdapterInfo,
) -> Result<CaptureOutput, TendrilError> {
    let decoded = image::load_from_memory(&artifact.image_bytes).map_err(|error| {
        TendrilError::execution_failure(
            "capture_decode_failed",
            format!("captured image could not be decoded: {error}"),
            None,
        )
    })?;

    let (original_width, original_height) = decoded.dimensions();
    let space = InputSpace::new(
        (original_width, original_height),
        Some((target.bounds.width, target.bounds.height)),
    );
    let (output_width, output_height) = resized_dimensions(
        original_width,
        original_height,
        input.max_width,
        input.max_height,
    );

    let rendered = if output_width == original_width && output_height == original_height {
        decoded
    } else {
        decoded.resize_exact(output_width, output_height, FilterType::Lanczos3)
    };

    let image_bytes = encode_image(&rendered, input.format, input.compression)?;

    Ok(CaptureOutput {
        adapter: adapter.clone(),
        target: input.target.clone(),
        original_bounds: Bounds {
            x: target.bounds.x,
            y: target.bounds.y,
            width: space.size.0,
            height: space.size.1,
        },
        output_bounds: Bounds {
            x: target.bounds.x,
            y: target.bounds.y,
            width: output_width,
            height: output_height,
        },
        source_to_output: space.source_to_output((output_width, output_height)),
        output_to_source: space.output_to_source((output_width, output_height)),
        resized: output_width != original_width || output_height != original_height,
        format: input.format,
        compression: input.compression,
        media_type: media_type_for_format(input.format).to_owned(),
        image_base64: BASE64.encode(image_bytes),
        captured_at: artifact.captured_at,
    })
}

/// The space that `run` coordinates use, beside the picture taken of it.
///
/// They differ on a scaled display: a window 800 points wide is 1600 pixels wide in its picture.
pub(crate) struct InputSpace {
    size: (u32, u32),
    picture: (u32, u32),
}

impl InputSpace {
    /// `target` is the target's size as the platform reports it. A picture of another shape shows
    /// something else, such as a window with its frame, so its own pixels are used then.
    pub(crate) fn new(picture: (u32, u32), target: Option<(u32, u32)>) -> Self {
        let size = target
            .filter(|&(width, height)| {
                let across = u64::from(width) * u64::from(picture.1);
                let down = u64::from(height) * u64::from(picture.0);
                width > 0 && height > 0 && across.abs_diff(down) * 50 <= across.max(down)
            })
            .unwrap_or(picture);
        Self { size, picture }
    }

    pub(crate) fn output_to_source(&self, output: (u32, u32)) -> CoordinateTransform {
        CoordinateTransform {
            x_numerator: self.size.0,
            x_denominator: output.0,
            y_numerator: self.size.1,
            y_denominator: output.1,
        }
    }

    fn source_to_output(&self, output: (u32, u32)) -> CoordinateTransform {
        CoordinateTransform {
            x_numerator: output.0,
            x_denominator: self.size.0,
            y_numerator: output.1,
            y_denominator: self.size.1,
        }
    }

    /// An area of the picture, in `run` coordinates.
    pub(crate) fn run_area(&self, area: &Bounds) -> Bounds {
        let scale = |value: i64, to: u32, from: u32, up: bool| {
            let from = i64::from(from.max(1));
            let scaled = value * i64::from(to);
            if up {
                (scaled + from - 1).div_euclid(from)
            } else {
                scaled.div_euclid(from)
            }
        };
        let left = scale(i64::from(area.x), self.size.0, self.picture.0, false);
        let top = scale(i64::from(area.y), self.size.1, self.picture.1, false);
        let right = i64::from(area.x) + i64::from(area.width);
        let bottom = i64::from(area.y) + i64::from(area.height);
        let right = scale(right, self.size.0, self.picture.0, true);
        let bottom = scale(bottom, self.size.1, self.picture.1, true);
        Bounds {
            x: i32::try_from(left).unwrap_or(0),
            y: i32::try_from(top).unwrap_or(0),
            width: u32::try_from(right - left).unwrap_or(0),
            height: u32::try_from(bottom - top).unwrap_or(0),
        }
    }
}

/// How large a picture may be, and how it is encoded.
#[derive(Debug, Clone, Default)]
pub(crate) struct PictureLimits {
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    pub format: ImageFormat,
    pub compression: u8,
}

impl PictureLimits {
    pub(crate) fn fit(&self, picture: &RgbaImage) -> RgbaImage {
        let (width, height) = picture.dimensions();
        let (fit_width, fit_height) =
            resized_dimensions(width, height, self.max_width, self.max_height);
        if (fit_width, fit_height) == (width, height) {
            picture.clone()
        } else {
            image::imageops::resize(picture, fit_width, fit_height, FilterType::Lanczos3)
        }
    }
}

/// The media type and base64 of a picture.
pub(crate) fn encode_picture(
    picture: RgbaImage,
    limits: &PictureLimits,
) -> Result<(String, String), TendrilError> {
    let picture = match limits.format {
        ImageFormat::Png => DynamicImage::ImageRgba8(picture),
        // JPEG has no transparency.
        ImageFormat::Jpeg => DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(picture).to_rgb8()),
    };
    let bytes = encode_image(&picture, limits.format, limits.compression)?;
    Ok((
        media_type_for_format(limits.format).to_owned(),
        BASE64.encode(bytes),
    ))
}

fn encode_image(
    image: &DynamicImage,
    format: ImageFormat,
    compression: u8,
) -> Result<Vec<u8>, TendrilError> {
    match format {
        ImageFormat::Png => {
            let mut buffer = Vec::new();
            image
                .write_to(&mut Cursor::new(&mut buffer), RasterImageFormat::Png)
                .map_err(|error| {
                    TendrilError::execution_failure(
                        "capture_encode_failed",
                        format!("failed to encode png capture: {error}"),
                        None,
                    )
                })?;
            Ok(buffer)
        }
        ImageFormat::Jpeg => {
            let mut buffer = Vec::new();
            let mut encoder = JpegEncoder::new_with_quality(&mut buffer, compression.max(1));
            encoder.encode_image(image).map_err(|error| {
                TendrilError::execution_failure(
                    "capture_encode_failed",
                    format!("failed to encode jpeg capture: {error}"),
                    None,
                )
            })?;
            Ok(buffer)
        }
    }
}

pub(crate) struct ProcessedFrame {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub media_type: String,
}

/// Decode raw image bytes (e.g. an ffmpeg camera PNG), optionally downscale to
/// fit `max_width`/`max_height`, and re-encode in `format`. Shared by the camera
/// capture path so `--max-width`/`--max-height`/`--format`/`--compression`
/// behave identically to window/display capture, reusing the same resize and
/// encode helpers.
pub(crate) fn process_raw_image(
    raw_bytes: &[u8],
    max_width: Option<u32>,
    max_height: Option<u32>,
    format: ImageFormat,
    compression: u8,
) -> Result<ProcessedFrame, TendrilError> {
    let decoded = image::load_from_memory(raw_bytes).map_err(|error| {
        TendrilError::execution_failure(
            "camera_decode_failed",
            format!("camera frame could not be decoded: {error}"),
            None,
        )
    })?;
    let (original_width, original_height) = decoded.dimensions();
    let (output_width, output_height) =
        resized_dimensions(original_width, original_height, max_width, max_height);
    let rendered = if output_width == original_width && output_height == original_height {
        decoded
    } else {
        decoded.resize_exact(output_width, output_height, FilterType::Lanczos3)
    };
    let bytes = encode_image(&rendered, format, compression)?;
    Ok(ProcessedFrame {
        bytes,
        width: output_width,
        height: output_height,
        media_type: media_type_for_format(format).to_owned(),
    })
}

pub(crate) fn resized_dimensions(
    original_width: u32,
    original_height: u32,
    max_width: Option<u32>,
    max_height: Option<u32>,
) -> (u32, u32) {
    let mut scale_numerator = 1_u64;
    let mut scale_denominator = 1_u64;

    if let Some(width) = max_width {
        let candidate_numerator = u64::from(width);
        let candidate_denominator = u64::from(original_width);
        if candidate_numerator < candidate_denominator
            && candidate_numerator.saturating_mul(scale_denominator)
                < scale_numerator.saturating_mul(candidate_denominator)
        {
            scale_numerator = candidate_numerator;
            scale_denominator = candidate_denominator;
        }
    }

    if let Some(height) = max_height {
        let candidate_numerator = u64::from(height);
        let candidate_denominator = u64::from(original_height);
        if candidate_numerator < candidate_denominator
            && candidate_numerator.saturating_mul(scale_denominator)
                < scale_numerator.saturating_mul(candidate_denominator)
        {
            scale_numerator = candidate_numerator;
            scale_denominator = candidate_denominator;
        }
    }

    if scale_numerator >= scale_denominator {
        return (original_width, original_height);
    }

    let width = rounded_ratio(
        u64::from(original_width),
        scale_numerator,
        scale_denominator,
    );
    let height = rounded_ratio(
        u64::from(original_height),
        scale_numerator,
        scale_denominator,
    );

    (
        u32::try_from(width.max(1)).expect("resized width should fit in u32"),
        u32::try_from(height.max(1)).expect("resized height should fit in u32"),
    )
}

fn rounded_ratio(value: u64, numerator: u64, denominator: u64) -> u64 {
    value
        .saturating_mul(numerator)
        .saturating_add(denominator / 2)
        / denominator
}

fn media_type_for_format(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
    }
}

pub(crate) fn render_capture_human(output: &CaptureOutput) -> String {
    format!(
        "capture target: {:?} {}\nplatform: {:?} / {:?}\noriginal: {}x{}\noutput: {}x{}\nresized: {}\nsource_to_output: {}/{} x {}/{}\noutput_to_source: {}/{} x {}/{}\nformat: {:?}\ncompression: {}\nmedia_type: {}\nimage_base64_bytes: {}\ncaptured_at: {}\n",
        output.target.kind(),
        output.target.id(),
        output.adapter.platform,
        output.adapter.session,
        output.original_bounds.width,
        output.original_bounds.height,
        output.output_bounds.width,
        output.output_bounds.height,
        output.resized,
        output.source_to_output.x_numerator,
        output.source_to_output.x_denominator,
        output.source_to_output.y_numerator,
        output.source_to_output.y_denominator,
        output.output_to_source.x_numerator,
        output.output_to_source.x_denominator,
        output.output_to_source.y_numerator,
        output.output_to_source.y_denominator,
        output.format,
        output.compression,
        output.media_type,
        output.image_base64.len(),
        output.captured_at,
    )
}

pub(crate) fn current_timestamp() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

pub(crate) fn unique_temp_path(extension: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be after unix epoch")
        .as_nanos();
    let extension = extension.trim_start_matches('.');
    std::env::temp_dir().join(format!("tendril-capture-{nanos}.{extension}"))
}

pub(crate) fn read_and_remove_temp_capture(path: &PathBuf) -> Result<Vec<u8>, TendrilError> {
    let bytes = fs::read(path).map_err(|error| {
        TendrilError::execution_failure(
            "capture_read_failed",
            format!(
                "failed to read capture artifact `{}`: {error}",
                path.display()
            ),
            None,
        )
    })?;
    let _ = fs::remove_file(path);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{DynamicImage, ImageBuffer, Rgba};
    use proptest::prelude::*;

    use super::{
        build_capture_output, current_timestamp, ensure_capture_supported, matches_target_kind,
        media_type_for_format, render_capture_human, resized_dimensions, rounded_ratio,
    };
    use crate::config::ImageFormat;
    use crate::model::{CaptureInput, TargetSelector};
    use crate::platform::{
        AdapterContext, AdapterInfo, CaptureArtifact, CaptureTargetKind, TargetDescriptor,
    };

    #[test]
    fn resized_dimensions_preserve_aspect_ratio() {
        assert_eq!(
            resized_dimensions(1920, 1080, Some(1000), Some(1000)),
            (1000, 563)
        );
        assert_eq!(
            resized_dimensions(1920, 1080, Some(3840), None),
            (1920, 1080)
        );
        assert_eq!(resized_dimensions(1600, 1200, None, Some(600)), (800, 600));
    }

    #[test]
    fn rounded_ratio_rounds_half_up_and_saturates() {
        // Exact division is unchanged.
        assert_eq!(rounded_ratio(10, 1, 4), 3); // 2.5 rounds up to 3
        assert_eq!(rounded_ratio(8, 1, 4), 2); // 2.0 stays 2
        // The half boundary rounds up.
        assert_eq!(rounded_ratio(3, 1, 2), 2); // 1.5 -> 2
        assert_eq!(rounded_ratio(2, 1, 2), 1); // 1.0 -> 1
        // A unit ratio (numerator == denominator) is the identity.
        assert_eq!(rounded_ratio(7, 1, 1), 7);
        // Zero scales to zero.
        assert_eq!(rounded_ratio(0, 5, 1), 0);
        // Multiplication saturates instead of overflowing.
        assert_eq!(rounded_ratio(u64::MAX, 2, 1), u64::MAX);
    }

    #[test]
    fn resized_dimensions_returns_original_without_constraints() {
        // With no max_width/max_height, the dimensions are returned unchanged.
        assert_eq!(resized_dimensions(1280, 720, None, None), (1280, 720));
        // A constraint that is not smaller than the source is also a no-op.
        assert_eq!(
            resized_dimensions(800, 600, Some(800), Some(600)),
            (800, 600)
        );
    }

    #[test]
    fn resized_dimensions_floors_collapsed_dimension_to_one() {
        // An extreme downscale rounds the tiny height to zero, but the result is
        // floored to 1 so a captured image never has a zero-sized dimension.
        assert_eq!(resized_dimensions(2000, 1, Some(2), None), (2, 1));
    }

    #[test]
    fn capture_output_contains_inverse_mapping_metadata_after_resize() {
        let artifact = CaptureArtifact {
            target_id: "window-1".to_owned(),
            media_type: "image/png".to_owned(),
            image_bytes: sample_png(400, 200),
            captured_at: current_timestamp(),
        };
        let target = TargetDescriptor {
            id: "window-1".to_owned(),
            title: Some("Example".to_owned()),
            kind: CaptureTargetKind::Window,
            name: "Example".to_owned(),
            bounds: crate::model::Bounds {
                x: 10,
                y: 20,
                width: 400,
                height: 200,
            },
            scale_factor: crate::model::ScaleFactor::identity(),
            capture_supported: true,
            input_supported: true,
            app_name: Some("app".to_owned()),
            process_id: Some(1),
            diagnostics: Vec::new(),
        };
        let input = CaptureInput {
            target: TargetSelector::Window {
                id: "window-1".to_owned(),
            },
            max_width: Some(100),
            max_height: None,
            format: ImageFormat::Png,
            compression: 85,
            timeout_ms: None,
        };

        let output = build_capture_output(
            &input,
            &target,
            artifact,
            &AdapterInfo::from_context(&AdapterContext::windows11()),
        )
        .expect("capture output should build");

        assert!(output.resized);
        assert_eq!(output.original_bounds.width, 400);
        assert_eq!(output.output_bounds.width, 100);
        assert_eq!(output.output_bounds.height, 50);
        assert_eq!(output.source_to_output.x_numerator, 100);
        assert_eq!(output.source_to_output.x_denominator, 400);
        assert_eq!(output.output_to_source.x_numerator, 400);
        assert_eq!(output.output_to_source.x_denominator, 100);
        assert_eq!(output.media_type, "image/png");
        assert!(!output.image_base64.is_empty());
        assert!(output.captured_at.contains('T'));
    }

    #[test]
    fn capture_output_keeps_identity_mapping_without_resize() {
        let artifact = CaptureArtifact {
            target_id: "1".to_owned(),
            media_type: "image/png".to_owned(),
            image_bytes: sample_png(64, 32),
            captured_at: current_timestamp(),
        };
        let target = TargetDescriptor {
            id: "1".to_owned(),
            title: None,
            kind: CaptureTargetKind::Display,
            name: "Display".to_owned(),
            bounds: crate::model::Bounds {
                x: 0,
                y: 0,
                width: 64,
                height: 32,
            },
            scale_factor: crate::model::ScaleFactor::identity(),
            capture_supported: true,
            input_supported: true,
            app_name: None,
            process_id: None,
            diagnostics: Vec::new(),
        };
        let input = CaptureInput {
            target: TargetSelector::Display { id: "1".to_owned() },
            max_width: None,
            max_height: None,
            format: ImageFormat::Jpeg,
            compression: 80,
            timeout_ms: None,
        };

        let output = build_capture_output(
            &input,
            &target,
            artifact,
            &AdapterInfo::from_context(&AdapterContext::windows11()),
        )
        .expect("capture output should build");

        assert!(!output.resized);
        assert_eq!(output.original_bounds.width, output.output_bounds.width);
        assert_eq!(output.output_to_source.x_numerator, 64);
        assert_eq!(output.output_to_source.x_denominator, 64);
        assert_eq!(output.media_type, "image/jpeg");
    }

    proptest! {
        #[test]
        fn resized_dimensions_never_exceed_requested_constraints(
            width in 1u32..5000,
            height in 1u32..5000,
            max_width in proptest::option::of(1u32..5000),
            max_height in proptest::option::of(1u32..5000),
        ) {
            let (resized_width, resized_height) = resized_dimensions(width, height, max_width, max_height);

            prop_assert!(resized_width >= 1);
            prop_assert!(resized_height >= 1);
            prop_assert!(resized_width <= width);
            prop_assert!(resized_height <= height);
            if let Some(limit) = max_width {
                prop_assert!(resized_width <= limit.max(1).min(width));
            }
            if let Some(limit) = max_height {
                prop_assert!(resized_height <= limit.max(1).min(height));
            }
        }
    }

    fn sample_png(width: u32, height: u32) -> Vec<u8> {
        let image = DynamicImage::ImageRgba8(ImageBuffer::from_pixel(
            width,
            height,
            Rgba([32, 64, 96, 255]),
        ));
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("sample png should encode");
        bytes
    }

    #[test]
    fn process_raw_image_resizes_and_converts_format() {
        let png = sample_png(800, 600);
        let processed =
            super::process_raw_image(&png, Some(400), None, crate::config::ImageFormat::Jpeg, 80)
                .expect("process_raw_image should succeed");
        assert_eq!((processed.width, processed.height), (400, 300));
        assert_eq!(processed.media_type, "image/jpeg");
        // Output must decode as a JPEG of the resized dimensions.
        let decoded = image::load_from_memory(&processed.bytes).expect("jpeg should decode");
        assert_eq!((decoded.width(), decoded.height()), (400, 300));
    }

    #[test]
    fn process_raw_image_keeps_native_size_without_constraints() {
        let png = sample_png(320, 240);
        let processed =
            super::process_raw_image(&png, None, None, crate::config::ImageFormat::Png, 0)
                .expect("process_raw_image should succeed");
        assert_eq!((processed.width, processed.height), (320, 240));
        assert_eq!(processed.media_type, "image/png");
    }

    #[test]
    fn matches_target_kind_pairs_window_and_display() {
        let window = TargetSelector::Window { id: "w".to_owned() };
        let display = TargetSelector::Display { id: "d".to_owned() };
        assert!(matches_target_kind(&window, CaptureTargetKind::Window));
        assert!(matches_target_kind(&display, CaptureTargetKind::Display));
        assert!(!matches_target_kind(&window, CaptureTargetKind::Display));
        assert!(!matches_target_kind(&display, CaptureTargetKind::Window));
    }

    #[test]
    fn ensure_capture_supported_gates_on_the_capability_flag() {
        let mut target = TargetDescriptor {
            id: "window-9".to_owned(),
            title: Some("Example".to_owned()),
            kind: CaptureTargetKind::Window,
            name: "Example".to_owned(),
            bounds: crate::model::Bounds {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            },
            scale_factor: crate::model::ScaleFactor::identity(),
            capture_supported: true,
            input_supported: true,
            app_name: Some("app".to_owned()),
            process_id: Some(1),
            diagnostics: Vec::new(),
        };

        // A capture-capable target passes the gate.
        assert!(ensure_capture_supported(&target).is_ok());

        // An incapable target is rejected with the capture-not-supported code
        // and a target_id detail identifying the offending target.
        target.capture_supported = false;
        let error = ensure_capture_supported(&target).expect_err("incapable target is rejected");
        assert_eq!(error.code(), "capture_not_supported_for_target");
        assert_eq!(
            error.details().expect("details")["target_id"],
            serde_json::json!("window-9")
        );
    }

    #[test]
    fn media_type_maps_each_image_format() {
        assert_eq!(media_type_for_format(ImageFormat::Png), "image/png");
        assert_eq!(media_type_for_format(ImageFormat::Jpeg), "image/jpeg");
    }

    #[test]
    fn render_capture_human_includes_key_fields() {
        let artifact = CaptureArtifact {
            target_id: "window-9".to_owned(),
            media_type: "image/png".to_owned(),
            image_bytes: sample_png(120, 80),
            captured_at: current_timestamp(),
        };
        let target = TargetDescriptor {
            id: "window-9".to_owned(),
            title: Some("Example".to_owned()),
            kind: CaptureTargetKind::Window,
            name: "Example".to_owned(),
            bounds: crate::model::Bounds {
                x: 0,
                y: 0,
                width: 120,
                height: 80,
            },
            scale_factor: crate::model::ScaleFactor::identity(),
            capture_supported: true,
            input_supported: true,
            app_name: Some("app".to_owned()),
            process_id: Some(1),
            diagnostics: Vec::new(),
        };
        let input = CaptureInput {
            target: TargetSelector::Window {
                id: "window-9".to_owned(),
            },
            max_width: None,
            max_height: None,
            format: ImageFormat::Png,
            compression: 85,
            timeout_ms: None,
        };
        let output = build_capture_output(
            &input,
            &target,
            artifact,
            &AdapterInfo::from_context(&AdapterContext::windows11()),
        )
        .expect("capture output should build");

        let rendered = render_capture_human(&output);
        assert!(rendered.contains("window-9"));
        assert!(rendered.contains("original: 120x80"));
        assert!(rendered.contains("output: 120x80"));
        assert!(rendered.contains("resized: false"));
        assert!(rendered.contains("format: Png"));
        assert!(rendered.contains("media_type: image/png"));
        assert!(rendered.contains("captured_at: "));
    }
}
