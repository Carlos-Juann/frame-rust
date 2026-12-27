//! Index of the picture files in the library: what was once read from each, so that it is not
//! read again. It is one compact binary file, loaded whole into a hash map.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Cursor};
use std::path::Path;

use image::codecs::png::{CompressionType, FilterType as PngFilter, PngDecoder, PngEncoder};
use image::codecs::webp::WebPDecoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader};

/// File name of the index inside its folder.
pub const INDEX_FILE_NAME: &str = "index.bin";

const MAGIC: &[u8; 4] = b"FRIX";
const VERSION: u32 = 1;

/// What the index keeps about one picture. Size and time tell whether the file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageRecord {
    pub size: u64,
    /// Seconds since 1970.
    pub mtime: u64,
    /// As shown, with the camera orientation applied. Zero when the file cannot be read.
    pub width: u32,
    pub height: u32,
}

/// Records by normalized path.
#[derive(Debug, Default)]
pub struct MediaIndex {
    records: HashMap<String, ImageRecord>,
}

impl MediaIndex {
    /// Loads `file`. A missing, damaged or newer file gives an empty index, which is rebuilt.
    #[must_use]
    pub fn load(file: &Path) -> Self {
        fs::read(file)
            .ok()
            .and_then(|bytes| Self::parse(&bytes))
            .unwrap_or_default()
    }

    fn parse(mut bytes: &[u8]) -> Option<Self> {
        fn take<'a>(bytes: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
            let (head, rest) = bytes.split_at_checked(len)?;
            *bytes = rest;
            Some(head)
        }
        fn u32_of(bytes: &mut &[u8]) -> Option<u32> {
            take(bytes, 4)?.try_into().ok().map(u32::from_le_bytes)
        }
        fn u64_of(bytes: &mut &[u8]) -> Option<u64> {
            take(bytes, 8)?.try_into().ok().map(u64::from_le_bytes)
        }

        if take(&mut bytes, 4)? != MAGIC || u32_of(&mut bytes)? != VERSION {
            return None;
        }
        let count = u32_of(&mut bytes)?;
        let mut records = HashMap::new();
        for _ in 0..count {
            let len = u32_of(&mut bytes)? as usize;
            let key = std::str::from_utf8(take(&mut bytes, len)?)
                .ok()?
                .to_string();
            let record = ImageRecord {
                size: u64_of(&mut bytes)?,
                mtime: u64_of(&mut bytes)?,
                width: u32_of(&mut bytes)?,
                height: u32_of(&mut bytes)?,
            };
            records.insert(key, record);
        }
        Some(Self { records })
    }

    /// Writes the index, replacing `file` in one step.
    pub fn save(&self, file: &Path) -> io::Result<()> {
        let mut out = Vec::with_capacity(12 + self.records.len() * 128);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(self.records.len() as u32).to_le_bytes());
        for (key, record) in &self.records {
            out.extend_from_slice(&(key.len() as u32).to_le_bytes());
            out.extend_from_slice(key.as_bytes());
            out.extend_from_slice(&record.size.to_le_bytes());
            out.extend_from_slice(&record.mtime.to_le_bytes());
            out.extend_from_slice(&record.width.to_le_bytes());
            out.extend_from_slice(&record.height.to_le_bytes());
        }
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = file.with_extension("tmp");
        fs::write(&tmp, out)?;
        fs::rename(&tmp, file)
    }

    /// The record of `key`, unless the file changed since it was made.
    #[must_use]
    pub fn get(&self, key: &str, size: u64, mtime: u64) -> Option<ImageRecord> {
        self.records
            .get(key)
            .copied()
            .filter(|r| r.size == size && r.mtime == mtime)
    }

    pub fn insert(&mut self, key: String, record: ImageRecord) {
        self.records.insert(key, record);
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// Whether an animation would be lost by re-encoding one picture of it.
fn is_animated(path: &Path) -> bool {
    let Ok(Ok(reader)) = ImageReader::open(path).map(ImageReader::with_guessed_format) else {
        return false;
    };
    let format = reader.format();
    let file = reader.into_inner();
    match format {
        Some(ImageFormat::Gif) => true,
        Some(ImageFormat::Png) => PngDecoder::new(file).is_ok_and(|d| d.is_apng().unwrap_or(false)),
        Some(ImageFormat::WebP) => WebPDecoder::new(file).is_ok_and(|d| d.has_animation()),
        _ => false,
    }
}

/// Width and height of a picture as it is shown, read from its header without decoding it.
#[must_use]
pub fn image_dimensions(path: &Path) -> Option<(u32, u32)> {
    let mut decoder = ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let (width, height) = decoder.dimensions();
    let turned = matches!(
        decoder.orientation().ok()?.to_exif(),
        5..=8 // the four that swap the sides
    );
    Some(if turned {
        (height, width)
    } else {
        (width, height)
    })
}

/// Decodes a picture the way it is meant to be seen, and its color profile.
#[must_use]
pub fn decode_upright(path: &Path) -> Option<(DynamicImage, Option<Vec<u8>>)> {
    let mut decoder = ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let orientation = decoder.orientation().ok()?;
    let profile = decoder.icc_profile().ok().flatten();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    Some((picture, profile))
}

/// A PNG of `path` reduced with a Lanczos filter to fit `max_width` x `max_height`, keeping its
/// proportions. `None` when it already fits or cannot be read: show the file itself then.
#[must_use]
pub fn downscaled_to_fit(path: &Path, max_width: u32, max_height: u32) -> Option<Vec<u8>> {
    let (width, height) = image_dimensions(path)?;
    if (width <= max_width && height <= max_height)
        || max_width == 0
        || max_height == 0
        || is_animated(path)
    {
        return None;
    }
    let (picture, profile) = decode_upright(path)?;
    let small = picture.resize(max_width, max_height, FilterType::Lanczos3);
    let mut out = Cursor::new(Vec::new());
    let mut encoder =
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, PngFilter::Adaptive);
    if let Some(profile) = profile {
        // Without it, wide gamut photos would lose their colors.
        encoder.set_icc_profile(profile).ok()?;
    }
    let small = if small.color().has_alpha() {
        DynamicImage::ImageRgba8(small.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(small.to_rgb8())
    };
    small.write_with_encoder(encoder).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("frix-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn index_round_trips_and_forgets_changed_files() {
        let file = folder("index").join(INDEX_FILE_NAME);
        let mut index = MediaIndex::default();
        let record = ImageRecord {
            size: 10,
            mtime: 20,
            width: 30,
            height: 40,
        };
        index.insert("c:/fotos/año.jpg".to_string(), record);
        index.save(&file).unwrap();
        let loaded = MediaIndex::load(&file);
        assert_eq!(loaded.get("c:/fotos/año.jpg", 10, 20), Some(record));
        assert_eq!(loaded.get("c:/fotos/año.jpg", 11, 20), None);
        fs::write(&file, b"FRIX\x01\0\0\0\xff\xff\xff\xff").unwrap();
        assert!(MediaIndex::load(&file).is_empty());
    }

    #[test]
    fn pictures_are_measured_and_only_the_large_ones_reduced() {
        let path = folder("size").join("a.png");
        DynamicImage::new_rgb8(400, 100).save(&path).unwrap();
        assert_eq!(image_dimensions(&path), Some((400, 100)));
        assert_eq!(downscaled_to_fit(&path, 400, 100), None);
        let small = downscaled_to_fit(&path, 200, 200).unwrap();
        let small = image::load_from_memory(&small).unwrap();
        assert_eq!((small.width(), small.height()), (200, 50));
    }
}
