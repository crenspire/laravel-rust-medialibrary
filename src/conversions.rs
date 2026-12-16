//! Generating conversions, such as thumbnails, from image files.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, Rgb, RgbImage};
use laravel::db::Json;
use laravel::queue::{Queueable, job};
use laravel::storage::{self, Bytes};

use crate::config::MediaConfig;
use crate::definitions::{Conversion, Fit, Format};
use crate::error::MediaError;
use crate::media::Media;
use crate::paths;

/// The largest image, in pixels, that conversions decode, so a small file that claims enormous
/// dimensions can't exhaust memory.
const MAX_PIXELS: u64 = 50_000_000;

/// Whether conversions can be generated from files of `mime_type`.
pub(crate) fn convertible(mime_type: &str) -> bool {
    matches!(mime_type, "image/jpeg" | "image/png" | "image/gif")
}

/// The queued job that generates the conversions of a media item.
///
/// Saving a file queues it when `MEDIA_QUEUE_CONVERSIONS` is on, and `medialibrary:regenerate`
/// runs the conversions in place. A media item deleted since the job was queued is skipped.
#[derive(Debug, Queueable)]
pub struct PerformConversions {
    /// The ID of the media item.
    pub media_id: u64,
    /// The conversions to generate, or every conversion that applies to the item when empty.
    #[serde(default)]
    pub conversions: Vec<String>,
}

#[job(name = "medialibrary.perform_conversions")]
impl PerformConversions {
    async fn handle(self) -> laravel::Result<()> {
        let Some(mut media) = Media::find(self.media_id).await? else {
            return Ok(());
        };
        let config = laravel::config();
        let names = (!self.conversions.is_empty()).then_some(self.conversions.as_slice());

        perform(config.section::<MediaConfig>(), &mut media, names).await
    }
}

/// Generates the conversions of a newly added `media`: the non-queued ones now, and the rest
/// now or on the queue, as `MEDIA_QUEUE_CONVERSIONS` says.
pub(crate) async fn convert(config: &MediaConfig, media: &mut Media) -> laravel::Result<()> {
    if !media.is_image() {
        return Ok(());
    }
    let (now, later): (Vec<Conversion>, Vec<Conversion>) = config
        .conversions(&media.model_type, &media.collection_name)
        .into_iter()
        .partition(|conversion| conversion.non_queued || !config.queue_conversions);

    if !now.is_empty() {
        let names: Vec<String> = now.into_iter().map(|conversion| conversion.name).collect();
        perform(config, media, Some(names.as_slice())).await?;
    }
    if later.is_empty() {
        return Ok(());
    }

    let job = PerformConversions {
        media_id: media.id,
        conversions: later.into_iter().map(|conversion| conversion.name).collect(),
    };
    let mut dispatch = job.dispatch();
    if let Some(queue) = &config.queue {
        dispatch = dispatch.on_queue(queue.as_str());
    }
    dispatch.await?;

    Ok(())
}

/// Generates `media`'s conversions named in `names`, or every conversion that applies to it when
/// `names` is `None`, stores them on its conversions disk, and records them in
/// `generated_conversions`. Files that aren't JPEG, PNG, or GIF images have no conversions.
pub(crate) async fn perform(config: &MediaConfig, media: &mut Media, names: Option<&[String]>) -> laravel::Result<()> {
    let conversions: Vec<Conversion> = config
        .conversions(&media.model_type, &media.collection_name)
        .into_iter()
        .filter(|conversion| names.is_none_or(|names| names.contains(&conversion.name)))
        .collect();
    if conversions.is_empty() || !media.is_image() {
        return Ok(());
    }

    let original = storage::disk(&media.disk)?
        .get_with_limit(&paths::file(config, media), media.size.max(1))
        .await?;
    let media_id = media.id;
    let mime_type = media.mime_type.clone();
    let jobs = conversions.clone();
    let generated = laravel::task::spawn_blocking(move || generate(media_id, &original, &mime_type, &jobs)).await??;

    let disk = storage::disk(&media.conversions_disk)?;
    let mut recorded = media.generated_conversions.0.clone();
    for (conversion, bytes) in conversions.iter().zip(generated) {
        disk.put(&paths::conversion(config, media, &conversion.name), bytes)
            .await?;
        recorded.insert(conversion.name.clone(), true);
    }

    media.update().generated_conversions(Json(recorded)).await?;

    Ok(())
}

/// Decodes `original` once and encodes each of `conversions` from it, in order.
fn generate(
    media_id: u64,
    original: &Bytes,
    mime_type: &str,
    conversions: &[Conversion],
) -> Result<Vec<Vec<u8>>, MediaError> {
    let unreadable = |reason: String| MediaError::UnreadableImage { media_id, reason };

    let (width, height) = ImageReader::new(Cursor::new(original.as_ref()))
        .with_guessed_format()
        .map_err(|error| unreadable(error.to_string()))?
        .into_dimensions()
        .map_err(|error| unreadable(error.to_string()))?;
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(unreadable(format!(
            "it is {width}x{height} pixels, more than conversions decode"
        )));
    }

    let mut reader = ImageReader::new(Cursor::new(original.as_ref()))
        .with_guessed_format()
        .map_err(|error| unreadable(error.to_string()))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    reader.limits(limits);
    let source = reader.decode().map_err(|error| unreadable(error.to_string()))?;
    if source.width() == 0 || source.height() == 0 {
        return Err(unreadable("the image is empty".to_owned()));
    }

    conversions
        .iter()
        .map(|conversion| {
            let resized = resize(&source, conversion);
            encode(&resized, conversion.format_for(mime_type), conversion.quality)
                .map_err(|error| unreadable(format!("generating the {} conversion: {error}", conversion.name)))
        })
        .collect()
}

/// Fits `source` into the conversion's size.
pub(crate) fn resize(source: &DynamicImage, conversion: &Conversion) -> DynamicImage {
    let (source_width, source_height) = (source.width(), source.height());

    if conversion.fit == Fit::Crop {
        let width = conversion.width.unwrap_or(source_width).max(1);
        let height = conversion.height.unwrap_or(source_height).max(1);

        return source.resize_to_fill(width, height, FilterType::CatmullRom);
    }

    // The largest size within the target that keeps the aspect ratio, never larger than the
    // source...
    let mut ratio: f64 = 1.0;
    if let Some(width) = conversion.width {
        ratio = ratio.min(f64::from(width) / f64::from(source_width));
    }
    if let Some(height) = conversion.height {
        ratio = ratio.min(f64::from(height) / f64::from(source_height));
    }
    let width = scaled(source_width, ratio);
    let height = scaled(source_height, ratio);
    if (width, height) == (source_width, source_height) {
        return source.clone();
    }

    source.resize_exact(width, height, FilterType::CatmullRom)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn scaled(side: u32, ratio: f64) -> u32 {
    ((f64::from(side) * ratio).round() as u32).max(1)
}

/// Encodes `image` as `format`. A JPEG has no transparency, so transparent pixels become white.
fn encode(image: &DynamicImage, format: Format, quality: u8) -> image::ImageResult<Vec<u8>> {
    match format {
        Format::Png => {
            let mut bytes = Cursor::new(Vec::new());
            image.write_to(&mut bytes, ImageFormat::Png)?;
            Ok(bytes.into_inner())
        }
        Format::Jpg => {
            let rgba = image.to_rgba8();
            let opaque = RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
                let [red, green, blue, alpha] = rgba.get_pixel(x, y).0;
                let over_white = |channel: u8| -> u8 {
                    let alpha = u16::from(alpha);
                    let value = u16::from(channel) * alpha / 255 + (255 - alpha);
                    u8::try_from(value).unwrap_or(u8::MAX)
                };
                Rgb([over_white(red), over_white(green), over_white(blue)])
            });
            let mut bytes = Vec::new();
            JpegEncoder::new_with_quality(&mut bytes, quality.clamp(1, 100)).encode_image(&opaque)?;
            Ok(bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(width: u32, height: u32) -> DynamicImage {
        DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            width,
            height,
            image::Rgba([200, 30, 30, 255]),
        ))
    }

    #[test]
    fn contain_shrinks_inside_the_size_and_keeps_the_aspect_ratio() {
        let resized = resize(&photo(640, 480), &Conversion::new("preview").width(100));
        assert_eq!((resized.width(), resized.height()), (100, 75));

        let resized = resize(&photo(640, 480), &Conversion::new("preview").contain(100, 100));
        assert_eq!((resized.width(), resized.height()), (100, 75));
    }

    #[test]
    fn contain_never_enlarges() {
        let resized = resize(&photo(50, 40), &Conversion::new("large").width(1600));
        assert_eq!((resized.width(), resized.height()), (50, 40));
    }

    #[test]
    fn crop_covers_the_exact_size() {
        let resized = resize(&photo(640, 480), &Conversion::new("thumb").crop(40, 40));
        assert_eq!((resized.width(), resized.height()), (40, 40));
    }

    #[test]
    fn jpegs_are_flattened_onto_white() -> image::ImageResult<()> {
        let transparent = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0])));
        let bytes = encode(&transparent, Format::Jpg, 90)?;
        let decoded = image::load_from_memory(&bytes)?.to_rgb8();
        assert!(decoded.get_pixel(0, 0).0.iter().all(|channel| *channel > 240));

        Ok(())
    }
}
