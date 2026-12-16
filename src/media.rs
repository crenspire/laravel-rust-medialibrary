//! The `media` table's rows.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use laravel::db::{Decode, Json, Row, Value};
use laravel::model::model;
use laravel::storage::{self, Bytes, Disk, ReadFile};
use laravel::str::Uuid;
use laravel::time::{Moment, Timestamp};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::config::{KeyType, MediaConfig};
use crate::error::MediaError;
use crate::paths;

/// A file attached to a model, stored as a row of the `media` table.
///
/// Its file lives on [`disk`](Media::disk) at `<prefix>/<id>/<file_name>`, and its conversions
/// on `conversions_disk` under `<prefix>/<id>/conversions/`. Find a model's files with
/// [`media`](crate::media()), or a file by ID with `Media::find(id)`.
#[model(table = "media", morph = "media")]
pub struct Media {
    /// The media item's ID, which names its directory.
    pub id: u64,
    /// Identifies the media item without revealing its sequential ID.
    pub uuid: Uuid,
    /// The morph name of the model the file belongs to, such as `product`.
    pub model_type: String,
    /// The key of the model the file belongs to.
    pub model_id: ModelId,
    /// The collection the file belongs to, such as `images`.
    pub collection_name: String,
    /// A human-readable name, such as the original file name without its extension.
    pub name: String,
    /// The stored file's name, with its extension.
    pub file_name: String,
    /// The type detected from the file's bytes, such as `image/png`.
    pub mime_type: String,
    /// The disk that holds the file.
    pub disk: String,
    /// The disk that holds the file's conversions.
    pub conversions_disk: String,
    /// The file's size in bytes.
    pub size: u64,
    /// Reserved for per-item conversion settings, as in spatie/laravel-medialibrary.
    pub manipulations: Json<BTreeMap<String, serde_json::Value>>,
    /// The values given to [`with_custom_property`](crate::PendingMedia::with_custom_property).
    pub custom_properties: Json<BTreeMap<String, serde_json::Value>>,
    /// The conversions that have been generated, by name.
    pub generated_conversions: Json<BTreeMap<String, bool>>,
    /// Orders the files of a model's collection.
    pub order_column: Option<i64>,
    /// When the file was added.
    pub created_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
}

impl Media {
    /// The file's extension in lower case, without the dot, such as `png`.
    #[must_use]
    pub fn extension(&self) -> String {
        match self.file_name.rfind('.') {
            Some(dot) if dot > 0 => self.file_name[dot + 1..].to_ascii_lowercase(),
            _ => String::new(),
        }
    }

    /// Whether the conversion named `conversion` has been generated.
    #[must_use]
    pub fn has_conversion(&self, conversion: &str) -> bool {
        self.generated_conversions.get(conversion).copied().unwrap_or(false)
    }

    /// The custom property named `property`, if it is set.
    #[must_use]
    pub fn custom_property(&self, property: &str) -> Option<&serde_json::Value> {
        self.custom_properties.get(property)
    }

    /// Whether the file is an image that conversions can be generated from: a JPEG, PNG, or
    /// GIF.
    #[must_use]
    pub fn is_image(&self) -> bool {
        crate::conversions::convertible(&self.mime_type)
    }

    /// Where the file is stored on its disk, such as `12/photo.jpg`, for use with
    /// [`laravel::storage`].
    ///
    /// # Panics
    ///
    /// Panics outside an application context.
    #[must_use]
    pub fn path(&self) -> String {
        let config = laravel::config();
        paths::file(config.section::<MediaConfig>(), self)
    }

    /// Where the conversion named `conversion` is stored on the conversions disk, such as
    /// `12/conversions/photo-thumb.jpg`.
    ///
    /// # Errors
    ///
    /// Returns [`MediaError::ConversionMissing`] when the conversion hasn't been generated.
    ///
    /// # Panics
    ///
    /// Panics outside an application context.
    pub fn conversion_path(&self, conversion: &str) -> laravel::Result<String> {
        self.ensure_conversion(conversion)?;
        let config = laravel::config();

        Ok(paths::conversion(config.section::<MediaConfig>(), self, conversion))
    }

    /// The disk that holds the file.
    ///
    /// # Errors
    ///
    /// Fails when the disk isn't configured.
    pub fn file_disk(&self) -> laravel::Result<Disk> {
        storage::disk(&self.disk)
    }

    /// The public URL of the file. The disk needs public URLs, such as the `public` disk or an
    /// S3 bucket; a private file is linked with [`temporary_url`](Self::temporary_url) or served
    /// by a handler of your own.
    ///
    /// # Errors
    ///
    /// Fails when the disk has no public URLs or isn't configured.
    pub async fn url(&self) -> laravel::Result<String> {
        storage::disk(&self.disk)?.url(&self.path()).await
    }

    /// The public URL of the conversion named `conversion`.
    ///
    /// # Errors
    ///
    /// Returns [`MediaError::ConversionMissing`] when the conversion hasn't been generated, and
    /// fails when the conversions disk has no public URLs.
    pub async fn conversion_url(&self, conversion: &str) -> laravel::Result<String> {
        let path = self.conversion_path(conversion)?;
        storage::disk(&self.conversions_disk)?.url(&path).await
    }

    /// A URL to the file that works until `expiration`, a time or a span from now such as
    /// `5.minutes()`. Local disks need a mount, as the `local` disk has; S3 and Laravel Cloud
    /// disks always have temporary URLs.
    ///
    /// # Errors
    ///
    /// Fails when the disk can't sign URLs or isn't configured.
    pub async fn temporary_url(&self, expiration: impl Into<Moment>) -> laravel::Result<String> {
        storage::disk(&self.disk)?.temporary_url(&self.path(), expiration).await
    }

    /// A URL to the conversion named `conversion` that works until `expiration`.
    ///
    /// # Errors
    ///
    /// Returns [`MediaError::ConversionMissing`] when the conversion hasn't been generated, and
    /// fails when the conversions disk can't sign URLs.
    pub async fn conversion_temporary_url(
        &self,
        conversion: &str,
        expiration: impl Into<Moment>,
    ) -> laravel::Result<String> {
        let path = self.conversion_path(conversion)?;
        storage::disk(&self.conversions_disk)?
            .temporary_url(&path, expiration)
            .await
    }

    /// Opens the file for streaming, such as to copy it elsewhere.
    ///
    /// # Errors
    ///
    /// Fails when the file is missing or the disk can't be read.
    pub async fn open(&self) -> laravel::Result<ReadFile> {
        storage::disk(&self.disk)?.read_stream(&self.path()).await
    }

    /// Reads the whole file into memory. The file is read however large it is, so prefer
    /// [`open`](Self::open) for large files.
    ///
    /// # Errors
    ///
    /// Fails when the file is missing or the disk can't be read.
    pub async fn contents(&self) -> laravel::Result<Bytes> {
        storage::disk(&self.disk)?
            .get_with_limit(&self.path(), self.size.max(1))
            .await
    }

    /// Deletes the row, then the file and its conversions from their disks. A row that's already
    /// gone isn't an error, so removing twice is safe.
    ///
    /// The model's own `delete` deletes only the row and leaves the files behind.
    ///
    /// # Errors
    ///
    /// Fails when the row or the files can't be deleted.
    pub async fn remove(self) -> laravel::Result<()> {
        let config = laravel::config();
        crate::delete::remove(config.section::<MediaConfig>(), self).await
    }

    /// Generates every conversion that applies to the file again, now rather than on the queue.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be read or decoded, or a conversion can't be stored.
    pub async fn regenerate(&mut self) -> laravel::Result<()> {
        let config = laravel::config();
        crate::conversions::perform(config.section::<MediaConfig>(), self, None).await
    }

    fn ensure_conversion(&self, conversion: &str) -> Result<(), MediaError> {
        if self.has_conversion(conversion) {
            Ok(())
        } else {
            Err(MediaError::ConversionMissing {
                file_name: self.file_name.clone(),
                conversion: conversion.to_owned(),
            })
        }
    }
}

/// The key of the model a file belongs to, as the `model_id` column stores it.
///
/// The column is a big integer, a UUID, or a string, as `MEDIA_KEY_TYPE` chose, so this type
/// holds any of them. It serializes as a JSON number or string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ModelId {
    /// An integer key.
    Int(i64),
    /// A UUID key.
    Uuid(Uuid),
    /// A string key, such as a ULID.
    Text(String),
}

impl ModelId {
    /// Converts a model's key into the `model_id` that a column of `key_type` holds. `model` names
    /// the model in errors.
    pub(crate) fn from_key<K: Serialize + fmt::Display>(
        key: &K,
        key_type: KeyType,
        model: &'static str,
    ) -> Result<Self, MediaError> {
        let mismatch = || MediaError::KeyTypeMismatch {
            model,
            key: key.to_string(),
            key_type,
        };
        let value = serde_json::to_value(key).map_err(|_| mismatch())?;
        let id = match (key_type, value) {
            (KeyType::Int, serde_json::Value::Number(number)) => Self::Int(number.as_i64().ok_or_else(mismatch)?),
            (KeyType::Int, serde_json::Value::String(text)) => Self::Int(text.parse().map_err(|_| mismatch())?),
            (KeyType::Uuid, serde_json::Value::String(text)) => Self::Uuid(text.parse().map_err(|_| mismatch())?),
            (KeyType::String, serde_json::Value::String(text)) => Self::Text(text),
            (KeyType::String, serde_json::Value::Number(number)) => Self::Text(number.to_string()),
            _ => return Err(mismatch()),
        };

        if id.is_empty() {
            return Err(MediaError::UnsavedModel { model });
        }

        Ok(id)
    }

    /// Whether this is the zero value of its type, as the key of a model that hasn't been saved
    /// is.
    fn is_empty(&self) -> bool {
        match self {
            Self::Int(id) => *id == 0,
            Self::Uuid(id) => id.is_nil(),
            Self::Text(id) => id.is_empty(),
        }
    }
}

impl fmt::Display for ModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(id) => write!(f, "{id}"),
            Self::Uuid(id) => write!(f, "{id}"),
            Self::Text(id) => f.write_str(id),
        }
    }
}

impl Serialize for ModelId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Int(id) => serializer.serialize_i64(*id),
            Self::Uuid(id) => id.serialize(serializer),
            Self::Text(id) => serializer.serialize_str(id),
        }
    }
}

impl<'de> Deserialize<'de> for ModelId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Int(i64),
            Text(String),
        }

        Ok(match Raw::deserialize(deserializer)? {
            Raw::Int(id) => Self::Int(id),
            Raw::Text(text) => text.parse().map_or(Self::Text(text), Self::Uuid),
        })
    }
}

/// Reads a `model_id` column of any of the three types: an integer, then a UUID, then text.
impl Decode for ModelId {
    fn decode(row: &Row, index: usize) -> laravel::Result<Self> {
        if let Ok(id) = i64::decode(row, index) {
            return Ok(Self::Int(id));
        }
        let text = String::decode(row, index)?;

        Ok(text.parse().map_or(Self::Text(text), Self::Uuid))
    }
}

impl From<ModelId> for Value<'static> {
    fn from(id: ModelId) -> Self {
        match id {
            ModelId::Int(id) => Value::BigInteger(Some(id)),
            ModelId::Uuid(id) => Value::Uuid(Some(id)),
            ModelId::Text(id) => Value::Text(Some(Cow::Owned(id))),
        }
    }
}

impl<'a> From<&'a ModelId> for Value<'a> {
    fn from(id: &'a ModelId) -> Self {
        match id {
            ModelId::Int(id) => Value::BigInteger(Some(*id)),
            ModelId::Uuid(id) => Value::Uuid(Some(*id)),
            ModelId::Text(id) => Value::Text(Some(Cow::Borrowed(id.as_str()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_become_model_ids_of_the_configured_type() {
        assert_eq!(
            ModelId::from_key(&42_u64, KeyType::Int, "Product").ok(),
            Some(ModelId::Int(42))
        );
        assert_eq!(
            ModelId::from_key(&"01J0000000000000000000000", KeyType::String, "Post").ok(),
            Some(ModelId::Text("01J0000000000000000000000".to_owned()))
        );
        assert!(matches!(
            ModelId::from_key(&"abc", KeyType::Int, "Post"),
            Err(MediaError::KeyTypeMismatch { .. })
        ));
        assert!(matches!(
            ModelId::from_key(&0_i64, KeyType::Int, "Post"),
            Err(MediaError::UnsavedModel { model: "Post" })
        ));
    }

    #[test]
    fn model_ids_serialize_as_numbers_or_strings() -> serde_json::Result<()> {
        assert_eq!(serde_json::to_string(&ModelId::Int(7))?, "7");
        assert_eq!(serde_json::from_str::<ModelId>("7")?, ModelId::Int(7));
        assert_eq!(
            serde_json::from_str::<ModelId>("\"ab\"")?,
            ModelId::Text("ab".to_owned())
        );

        Ok(())
    }
}
