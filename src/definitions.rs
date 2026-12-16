//! The collections and conversions that a model's files have.

use std::fmt;

/// The collections and conversions of one model type. Register it with
/// [`MediaConfig::define`](crate::MediaConfig::define).
///
/// ```
/// use crenspire_medialibrary::{Collection, Conversion, ModelMedia};
///
/// let media = ModelMedia::new()
///     .collection(Collection::new("images").accepts_mime_types(["image/*"]))
///     .collection(Collection::new("manual").single_file().accepts_mime_types(["application/pdf"]))
///     .conversion(Conversion::new("thumb").crop(300, 300).non_queued())
///     .conversion(Conversion::new("large").width(1600).performed_on(["images"]));
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct ModelMedia {
    pub(crate) collections: Vec<Collection>,
    pub(crate) conversions: Vec<Conversion>,
}

impl ModelMedia {
    /// No collections and no conversions. A file may still go to any collection, which then has
    /// no rules.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a collection with rules of its own.
    pub fn collection(mut self, collection: Collection) -> Self {
        self.collections.push(collection);
        self
    }

    /// Adds a conversion of the model's image files.
    pub fn conversion(mut self, conversion: Conversion) -> Self {
        self.conversions.push(conversion);
        self
    }

    /// The collections, in the order they were added.
    #[must_use]
    pub fn collections(&self) -> &[Collection] {
        &self.collections
    }

    /// The conversions, in the order they were added.
    #[must_use]
    pub fn conversions(&self) -> &[Conversion] {
        &self.conversions
    }

    /// The collection named `name`, or one without rules when the model doesn't define it.
    pub(crate) fn find_collection(&self, name: &str) -> Collection {
        self.collections
            .iter()
            .find(|collection| collection.name == name)
            .cloned()
            .unwrap_or_else(|| Collection::new(name))
    }

    /// The conversions that apply to files of the collection named `collection`.
    pub(crate) fn conversions_for<'a>(&'a self, collection: &'a str) -> impl Iterator<Item = &'a Conversion> + 'a {
        self.conversions
            .iter()
            .filter(move |conversion| conversion.applies_to(collection))
    }

    /// The problems with the definition of the model whose morph name is `model`. `disk` reports
    /// a disk that isn't configured.
    pub(crate) fn check(&self, model: &str, disk: &mut dyn FnMut(String, &str)) -> Vec<String> {
        let mut problems = Vec::new();
        let mut fail = |message: String| problems.push(format!("medialibrary: the {model} model's {message}"));

        let mut names: Vec<&str> = Vec::new();
        for collection in &self.collections {
            if collection.name.is_empty() {
                fail("collections need a name".to_owned());
                continue;
            }
            if names.contains(&collection.name.as_str()) {
                fail(format!("collection {} is defined twice", collection.name));
            }
            names.push(&collection.name);
            if collection.max_file_size == Some(0) {
                fail(format!("collection {} has a max_file_size of 0 bytes", collection.name));
            }
            if collection.only_keep_latest == Some(0) {
                fail(format!("collection {} keeps 0 files", collection.name));
            }
            for accepted in &collection.accepts_mime_types {
                let valid = accepted
                    .split_once('/')
                    .is_some_and(|(kind, sub)| !kind.is_empty() && !sub.is_empty() && !sub.contains('/'));
                if !valid {
                    fail(format!(
                        "collection {} accepts `{accepted}`, which isn't a MIME type such as image/png or image/*",
                        collection.name
                    ));
                }
            }
            if let Some(name) = &collection.disk {
                disk(format!("the {model} model's {} collection", collection.name), name);
            }
            if let Some(name) = &collection.conversions_disk {
                disk(
                    format!("the {model} model's {} collection's conversions_disk", collection.name),
                    name,
                );
            }
        }

        let mut conversions: Vec<&str> = Vec::new();
        for conversion in &self.conversions {
            if !valid_conversion_name(&conversion.name) {
                fail(format!(
                    "conversion `{}` needs a name of letters, digits, dashes, and underscores",
                    conversion.name
                ));
                continue;
            }
            if conversions.contains(&conversion.name.as_str()) {
                fail(format!("conversion {} is defined twice", conversion.name));
            }
            conversions.push(&conversion.name);

            if conversion.width.is_none() && conversion.height.is_none() {
                fail(format!(
                    "conversion {} needs a width, a height, or both",
                    conversion.name
                ));
            } else if conversion.width == Some(0) || conversion.height == Some(0) {
                fail(format!("conversion {} has a size of 0 pixels", conversion.name));
            } else if conversion.fit == Fit::Crop && (conversion.width.is_none() || conversion.height.is_none()) {
                fail(format!(
                    "conversion {} crops, so it needs both a width and a height",
                    conversion.name
                ));
            }
            if !(1..=100).contains(&conversion.quality) {
                fail(format!(
                    "conversion {} has the quality {}, which isn't between 1 and 100",
                    conversion.name, conversion.quality
                ));
            }
            if !self.collections.is_empty() {
                for collection in &conversion.collections {
                    if !names.contains(&collection.as_str()) {
                        fail(format!(
                            "conversion {} applies to the collection {collection}, which the model doesn't define",
                            conversion.name
                        ));
                    }
                }
            }
        }

        problems
    }
}

fn valid_conversion_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_')
}

/// A named group of a model's files, such as `images` or `avatar`.
///
/// A file may be added to a collection that the model doesn't define, which then has no rules.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Collection {
    pub(crate) name: String,
    pub(crate) only_keep_latest: Option<usize>,
    pub(crate) accepts_mime_types: Vec<String>,
    pub(crate) max_file_size: Option<u64>,
    pub(crate) disk: Option<String>,
    pub(crate) conversions_disk: Option<String>,
}

impl Collection {
    /// A collection named `name` that accepts any file.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            only_keep_latest: None,
            accepts_mime_types: Vec::new(),
            max_file_size: None,
            disk: None,
            conversions_disk: None,
        }
    }

    /// Keeps only the newest file: adding a file deletes the collection's other files, as for a
    /// user's avatar.
    pub fn single_file(self) -> Self {
        self.only_keep_latest(1)
    }

    /// Keeps only the newest `count` files: adding a file deletes the oldest beyond `count`.
    pub fn only_keep_latest(mut self, count: usize) -> Self {
        self.only_keep_latest = Some(count);
        self
    }

    /// Accepts only these MIME types, such as `image/png`, or `image/*` for every image type. The
    /// type is detected from the file's bytes, not from its name.
    pub fn accepts_mime_types<S: Into<String>>(mut self, types: impl IntoIterator<Item = S>) -> Self {
        self.accepts_mime_types
            .extend(types.into_iter().map(|accepted| accepted.into().to_ascii_lowercase()));
        self
    }

    /// Accepts files of at most `bytes`, overriding `MEDIA_MAX_FILE_SIZE`.
    pub fn max_file_size(mut self, bytes: u64) -> Self {
        self.max_file_size = Some(bytes);
        self
    }

    /// Stores the collection's files on the disk named `disk`, overriding `MEDIA_DISK`.
    pub fn disk(mut self, disk: impl Into<String>) -> Self {
        self.disk = Some(disk.into());
        self
    }

    /// Stores the conversions of the collection's files on the disk named `disk`, overriding
    /// `MEDIA_CONVERSIONS_DISK`.
    pub fn conversions_disk(mut self, disk: impl Into<String>) -> Self {
        self.conversions_disk = Some(disk.into());
        self
    }

    /// The collection's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the collection accepts files of `mime_type`.
    #[must_use]
    pub fn accepts(&self, mime_type: &str) -> bool {
        self.accepts_mime_types.is_empty()
            || self.accepts_mime_types.iter().any(|accepted| {
                accepted == mime_type
                    || accepted
                        .strip_suffix("/*")
                        .is_some_and(|kind| mime_type.strip_prefix(kind).is_some_and(|rest| rest.starts_with('/')))
            })
    }

    /// How many files the collection keeps, or `None` for all of them.
    #[must_use]
    pub fn limit(&self) -> Option<usize> {
        self.only_keep_latest
    }
}

/// How a [`Conversion`] fits an image into its width and height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// Scales the image down to fit inside the width and height, keeping its aspect ratio. It
    /// never enlarges the image. Either side may be left out to scale by the other alone.
    #[default]
    Contain,
    /// Scales the image to cover the width and height, then crops it around its center to
    /// exactly that size.
    Crop,
}

/// The file format of a generated conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// A JPEG, whose transparent pixels become white.
    Jpg,
    /// A PNG.
    Png,
}

impl Format {
    /// The format's file extension: `jpg` or `png`.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpg => "jpg",
            Self::Png => "png",
        }
    }

    /// The format a conversion of a file of `mime_type` gets when the conversion doesn't set one:
    /// a JPEG stays a JPEG, and PNGs and GIFs become PNGs.
    #[must_use]
    pub fn for_mime_type(mime_type: &str) -> Self {
        if mime_type == "image/jpeg" {
            Self::Jpg
        } else {
            Self::Png
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.extension())
    }
}

/// A resized copy of each image file, such as a thumbnail.
///
/// Conversions are generated for JPEG, PNG, and GIF files; other files are stored without them.
/// They run on the queue unless the conversion is [`non_queued`](Self::non_queued) or
/// `MEDIA_QUEUE_CONVERSIONS` is off.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Conversion {
    pub(crate) name: String,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) fit: Fit,
    pub(crate) format: Option<Format>,
    pub(crate) quality: u8,
    pub(crate) collections: Vec<String>,
    pub(crate) non_queued: bool,
}

impl Conversion {
    /// A conversion named `name`, such as `thumb`, which may hold letters, digits, dashes, and
    /// underscores. Give it a width, a height, or both.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            width: None,
            height: None,
            fit: Fit::Contain,
            format: None,
            quality: 85,
            collections: Vec::new(),
            non_queued: false,
        }
    }

    /// Fits the image into `width` pixels.
    pub fn width(mut self, width: u32) -> Self {
        self.width = Some(width);
        self
    }

    /// Fits the image into `height` pixels.
    pub fn height(mut self, height: u32) -> Self {
        self.height = Some(height);
        self
    }

    /// Chooses how the image fits its size: [`Fit::Contain`], the default, or [`Fit::Crop`].
    pub fn fit(mut self, fit: Fit) -> Self {
        self.fit = fit;
        self
    }

    /// Scales the image down to fit inside `width` by `height`, keeping its aspect ratio.
    pub fn contain(self, width: u32, height: u32) -> Self {
        self.width(width).height(height).fit(Fit::Contain)
    }

    /// Covers `width` by `height` and crops the image around its center to exactly that size.
    pub fn crop(self, width: u32, height: u32) -> Self {
        self.width(width).height(height).fit(Fit::Crop)
    }

    /// Generates the conversion in `format`, rather than the format that suits the original.
    pub fn format(mut self, format: Format) -> Self {
        self.format = Some(format);
        self
    }

    /// The JPEG quality, from 1 to 100. It is 85 unless set.
    pub fn quality(mut self, quality: u8) -> Self {
        self.quality = quality;
        self
    }

    /// Applies the conversion only to files of these collections, rather than every collection.
    pub fn performed_on<S: Into<String>>(mut self, collections: impl IntoIterator<Item = S>) -> Self {
        self.collections.extend(collections.into_iter().map(Into::into));
        self
    }

    /// Generates the conversion while the file is added, even when conversions are queued.
    pub fn non_queued(mut self) -> Self {
        self.non_queued = true;
        self
    }

    /// The conversion's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the conversion applies to files of the collection named `collection`.
    #[must_use]
    pub fn applies_to(&self, collection: &str) -> bool {
        self.collections.is_empty() || self.collections.iter().any(|name| name == collection)
    }

    /// The format of the conversion of a file of `mime_type`.
    #[must_use]
    pub fn format_for(&self, mime_type: &str) -> Format {
        self.format.unwrap_or_else(|| Format::for_mime_type(mime_type))
    }
}
