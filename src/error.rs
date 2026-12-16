//! The errors the media library returns.

use laravel::errors::Status;

use crate::config::KeyType;

/// Why the media library refused or failed to do something.
///
/// The library's functions return [`laravel::Result`], like the framework's, and wrap these
/// errors in it. A handler that returns one with `?` answers with the variant's status, such as
/// `422` for a file that a collection refuses. To inspect one, downcast the framework's error:
///
/// ```
/// use crenspire_medialibrary::MediaError;
///
/// fn describe(error: &laravel::Error) -> Option<String> {
///     match error.downcast_ref::<MediaError>()? {
///         MediaError::FileTooLarge { max_file_size, .. } => {
///             Some(format!("Files may be at most {max_file_size} bytes."))
///         }
///         _ => None,
///     }
/// }
/// ```
#[derive(Debug, thiserror::Error, Status)]
#[non_exhaustive]
pub enum MediaError {
    /// The file is larger than its collection accepts. Answers with `422`.
    #[error("The file is larger than the {max_file_size} bytes that may be uploaded.")]
    #[status(422)]
    FileTooLarge {
        /// The file's size in bytes, or `max_file_size + 1` when it was cut off while being read.
        size: u64,
        /// The largest size the collection accepts.
        max_file_size: u64,
    },

    /// The collection doesn't accept the file's type. Answers with `422`.
    #[error("The {collection} collection doesn't accept {mime_type} files, only {}.", .accepts.join(", "))]
    #[status(422)]
    FileUnacceptable {
        /// The type detected from the file's bytes, such as `image/png`.
        mime_type: String,
        /// The collection that refused the file.
        collection: String,
        /// The types the collection accepts.
        accepts: Vec<String>,
    },

    /// The file couldn't be downloaded from the URL given to [`Source::url`](crate::Source::url).
    /// Answers with `422`.
    #[error("The file at {url} can't be downloaded: {reason}")]
    #[status(422)]
    UnreachableUrl {
        /// The address that was given.
        url: String,
        /// Why the download failed.
        reason: String,
    },

    /// A conversion was asked for before it was generated, or for a conversion the file doesn't
    /// have. Answers with `404`.
    #[error("{file_name} has no generated {conversion} conversion.")]
    #[status(404)]
    ConversionMissing {
        /// The file's name.
        file_name: String,
        /// The conversion that was asked for.
        conversion: String,
    },

    /// Files were added to a model that hasn't been created yet.
    #[error("The {model} has no key yet: create it before adding files to it.")]
    UnsavedModel {
        /// The model's name, such as `Product`.
        model: &'static str,
    },

    /// The model's key doesn't fit the `model_id` column that `MEDIA_KEY_TYPE` chose.
    #[error(
        "The {model} key `{key}` can't be stored in a `{key_type}` model_id column: set MEDIA_KEY_TYPE to the type of your models' keys."
    )]
    KeyTypeMismatch {
        /// The model's name, such as `Product`.
        model: &'static str,
        /// The model's key.
        key: String,
        /// The configured key type.
        key_type: KeyType,
    },

    /// A disk named in code, such as with [`PendingMedia::on_disk`](crate::PendingMedia::on_disk),
    /// isn't configured.
    #[error("{setting} names the disk `{disk}`, which isn't in config.filesystems.")]
    UnknownDisk {
        /// Where the disk was named.
        setting: String,
        /// The disk's name.
        disk: String,
    },

    /// A source isn't a file the library can add, such as a path to a directory.
    #[error("{0}")]
    InvalidSource(String),

    /// A stored file isn't an image that conversions can be generated from.
    #[error("Media {media_id} isn't a readable image: {reason}")]
    UnreadableImage {
        /// The media item's ID.
        media_id: u64,
        /// Why it couldn't be read.
        reason: String,
    },
}

impl MediaError {
    pub(crate) fn invalid_source(message: impl Into<String>) -> Self {
        Self::InvalidSource(message.into())
    }
}
