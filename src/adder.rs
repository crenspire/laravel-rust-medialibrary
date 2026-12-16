//! Adding files to models, and finding a model's files.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use laravel::db::{Builder, Json};
use laravel::model::{Model, ModelList};
use laravel::storage::{self, Bytes};
use laravel::str::uuid7;
use laravel::stream::Stream;
use tokio::io::AsyncReadExt;

use crate::config::MediaConfig;
use crate::conversions;
use crate::delete;
use crate::error::MediaError;
use crate::media::{Media, ModelId};
use crate::paths;
use crate::source::Source;

/// The collection that files go to when [`PendingMedia::to_collection`] isn't called.
pub const DEFAULT_COLLECTION: &str = "default";

/// The files of `model`, any model of your application:
///
/// ```no_run
/// use crenspire_medialibrary::media;
/// # use laravel::model::model;
/// # #[model] pub struct Product { pub id: i64 }
/// # async fn example(product: Product, photo: laravel::http::UploadedFile) -> laravel::Result<()> {
///
/// let added = media(&product)
///     .add(&photo)
///     .to_collection("images")
///     .using_name("Front view")
///     .with_custom_property("alt", "The lamp from the front")
///     .save()
///     .await?;
///
/// let images = media(&product).get("images").await?;
/// let thumb = images[0].conversion_url("thumb").await?;
/// # Ok(()) }
/// ```
///
/// The model must have been created, so it has a key.
#[must_use]
pub fn media<M: Model>(model: &M) -> MediaOf<'_, M> {
    MediaOf { model }
}

/// The files of one model, from [`media`].
#[must_use]
pub struct MediaOf<'a, M> {
    model: &'a M,
}

impl<M> fmt::Debug for MediaOf<'_, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaOf")
            .field("model", &std::any::type_name::<M>())
            .finish_non_exhaustive()
    }
}

impl<M: Model> MediaOf<'_, M> {
    /// Starts adding the file `source` to the model. Choose a collection and other options, then
    /// [`save`](PendingMedia::save) it.
    pub fn add(&self, source: impl Into<Source>) -> PendingMedia {
        PendingMedia {
            owner: Owner::of(self.model),
            source: source.into(),
            collection: DEFAULT_COLLECTION.to_owned(),
            name: None,
            file_name: None,
            properties: BTreeMap::new(),
            disk: None,
        }
    }

    /// A query of the model's files, in every collection, for queries of your own.
    ///
    /// # Errors
    ///
    /// Fails when the model's key doesn't fit `MEDIA_KEY_TYPE`, or the model hasn't been created.
    pub fn query(&self) -> laravel::Result<Builder<Media>> {
        let config = laravel::config();
        Owner::of(self.model).query(config.section::<MediaConfig>())
    }

    /// The files in the collection named `collection`, in their order.
    ///
    /// # Errors
    ///
    /// Fails when the query fails.
    pub async fn get(&self, collection: &str) -> laravel::Result<Vec<Media>> {
        self.in_collection(collection)?.get().await
    }

    /// The first file in the collection named `collection`, or `None` when it's empty.
    ///
    /// # Errors
    ///
    /// Fails when the query fails.
    pub async fn first(&self, collection: &str) -> laravel::Result<Option<Media>> {
        self.in_collection(collection)?.first().await
    }

    /// Every file of the model, ordered by collection and then by their order in it.
    ///
    /// # Errors
    ///
    /// Fails when the query fails.
    pub async fn all(&self) -> laravel::Result<Vec<Media>> {
        self.query()?
            .order_by(Media::collection_name)
            .order_by(Media::order_column)
            .order_by(Media::id)
            .get()
            .await
    }

    /// Deletes every file in the collection named `collection`, with their conversions, and
    /// returns how many it deleted.
    ///
    /// # Errors
    ///
    /// Fails when a row or a file can't be deleted.
    pub async fn clear(&self, collection: &str) -> laravel::Result<u64> {
        let files = self.get(collection).await?;
        let config = laravel::config();
        delete::remove_all(config.section::<MediaConfig>(), files).await
    }

    /// Deletes every file of the model, in every collection, and returns how many it deleted.
    /// Call it when you delete the model, because deleting a model leaves its files behind.
    ///
    /// # Errors
    ///
    /// Fails when a row or a file can't be deleted.
    pub async fn forget(&self) -> laravel::Result<u64> {
        let files = self.all().await?;
        let config = laravel::config();
        delete::remove_all(config.section::<MediaConfig>(), files).await
    }

    fn in_collection(&self, collection: &str) -> laravel::Result<Builder<Media>> {
        Ok(self
            .query()?
            .filter(Media::collection_name.eq(collection))
            .order_by(Media::order_column)
            .order_by(Media::id))
    }
}

/// The model a file belongs to: its morph name, its name for errors, and its key.
#[derive(Debug, Clone)]
struct Owner {
    morph: &'static str,
    name: &'static str,
    key: Result<(serde_json::Value, String), String>,
}

impl Owner {
    fn of<M: Model>(model: &M) -> Self {
        let key = std::slice::from_ref(model)
            .keys()
            .into_iter()
            .next()
            .ok_or_else(String::new)
            .and_then(|key| match serde_json::to_value(&key) {
                Ok(value) => Ok((value, key.to_string())),
                Err(_) => Err(key.to_string()),
            });

        Self {
            morph: M::META.morph,
            name: M::META.name,
            key,
        }
    }

    fn id(&self, config: &MediaConfig) -> Result<ModelId, MediaError> {
        match &self.key {
            Ok((value, _)) => ModelId::from_key(&JsonKey(value), config.key_type, self.name),
            Err(text) => Err(MediaError::KeyTypeMismatch {
                model: self.name,
                key: text.clone(),
                key_type: config.key_type,
            }),
        }
    }

    fn query(&self, config: &MediaConfig) -> laravel::Result<Builder<Media>> {
        let id = self.id(config)?;

        Ok(Media::query().filter(Media::model_type.eq(self.morph) & Media::model_id.eq(id)))
    }
}

/// A key already turned into JSON, which displays as the key does.
struct JsonKey<'a>(&'a serde_json::Value);

impl serde::Serialize for JsonKey<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl fmt::Display for JsonKey<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            serde_json::Value::String(text) => f.write_str(text),
            other => fmt::Display::fmt(other, f),
        }
    }
}

/// A file on its way to a model's collection, from [`MediaOf::add`]. Choose its options, then
/// store it with [`save`](Self::save).
#[must_use = "a file isn't added until `save` is awaited"]
pub struct PendingMedia {
    owner: Owner,
    source: Source,
    collection: String,
    name: Option<String>,
    file_name: Option<String>,
    properties: BTreeMap<String, serde_json::Value>,
    disk: Option<String>,
}

impl fmt::Debug for PendingMedia {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingMedia")
            .field("model", &self.owner.morph)
            .field("source", &self.source)
            .field("collection", &self.collection)
            .field("name", &self.name)
            .field("file_name", &self.file_name)
            .field("disk", &self.disk)
            .finish_non_exhaustive()
    }
}

impl PendingMedia {
    /// Adds the file to the collection named `collection` rather than `default`.
    pub fn to_collection(mut self, collection: impl Into<String>) -> Self {
        self.collection = collection.into();
        self
    }

    /// Sets the file's human-readable name, which is otherwise its file name without the
    /// extension.
    pub fn using_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the name the file is stored under, which is otherwise the source's name. Either is
    /// made safe for storage: spaces and characters such as `#` become dashes.
    pub fn using_file_name(mut self, file_name: impl Into<String>) -> Self {
        self.file_name = Some(file_name.into());
        self
    }

    /// Stores a custom property with the file, such as alt text.
    pub fn with_custom_property(mut self, property: impl Into<String>, value: impl Into<serde_json::Value>) -> Self {
        self.properties.insert(property.into(), value.into());
        self
    }

    /// Stores custom properties with the file, adding to any that earlier calls gave.
    pub fn with_custom_properties<K, V>(mut self, properties: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<serde_json::Value>,
    {
        self.properties
            .extend(properties.into_iter().map(|(key, value)| (key.into(), value.into())));
        self
    }

    /// Stores the file on the disk named `disk` rather than the collection's or `MEDIA_DISK`.
    /// Its conversions go there too, unless a conversions disk is configured.
    pub fn on_disk(mut self, disk: impl Into<String>) -> Self {
        self.disk = Some(disk.into());
        self
    }

    /// Checks the file against its collection's rules, stores it, records it in the `media`
    /// table, and generates or queues its conversions. In a single-file collection, or one that
    /// keeps only its latest files, it then deletes the files that no longer fit.
    ///
    /// # Errors
    ///
    /// Returns [`MediaError::FileTooLarge`] or [`MediaError::FileUnacceptable`] for a file the
    /// collection refuses, which answer with `422`. Also fails when the model has no key, the
    /// source can't be read, or the file can't be stored.
    pub async fn save(self) -> laravel::Result<Media> {
        let app_config = laravel::config();
        let config = app_config.section::<MediaConfig>();
        let filesystems = &app_config.filesystems;

        let model_id = self.owner.id(config)?;
        if self.collection.is_empty() {
            return Err(MediaError::invalid_source("to_collection was given an empty name").into());
        }
        let collection = config.collection(self.owner.morph, &self.collection);
        let (mut disk, mut conversions_disk) = config.disks_for(&collection, filesystems);
        if let Some(name) = self.disk {
            if !filesystems.disks.contains_key(&name) {
                return Err(MediaError::UnknownDisk {
                    setting: "on_disk".to_owned(),
                    disk: name,
                }
                .into());
            }
            if collection.conversions_disk.is_none() && config.conversions_disk.is_none() {
                conversions_disk.clone_from(&name);
            }
            disk = name;
        }

        let limit = config.max_file_size_for(&collection);
        let file = self.source.open(limit).await?;
        if file.size > limit {
            return Err(MediaError::FileTooLarge {
                size: file.size,
                max_file_size: limit,
            }
            .into());
        }
        if !collection.accepts(&file.mime_type) {
            return Err(MediaError::FileUnacceptable {
                mime_type: file.mime_type,
                collection: collection.name().to_owned(),
                accepts: collection.accepts_mime_types.clone(),
            }
            .into());
        }

        let file_name = paths::sanitize_file_name(self.file_name.as_deref().unwrap_or(&file.name));
        let name = self.name.unwrap_or_else(|| match file_name.rfind('.') {
            Some(dot) if dot > 0 => file_name[..dot].to_owned(),
            _ => file_name.clone(),
        });
        let order = next_order(self.owner.morph, &model_id, &self.collection).await?;

        let mut media = Media::create()
            .uuid(uuid7())
            .model_type(self.owner.morph)
            .model_id(model_id.clone())
            .collection_name(self.collection.as_str())
            .name(name)
            .file_name(file_name)
            .mime_type(file.mime_type.as_str())
            .disk(disk)
            .conversions_disk(conversions_disk)
            .size(file.size)
            .manipulations(Json(BTreeMap::<String, serde_json::Value>::new()))
            .custom_properties(Json(self.properties))
            .generated_conversions(Json(BTreeMap::<String, bool>::new()))
            .order_column(order)
            .await?;

        if let Err(error) = store(config, &media, &file.path).await {
            media.delete().await?;
            return Err(error);
        }
        drop(file);

        if let Some(limit) = collection.limit() {
            keep_latest(config, self.owner.morph, &model_id, &self.collection, limit).await?;
        }
        conversions::convert(config, &mut media).await?;

        Ok(media)
    }
}

/// Writes the local file at `local` to `media`'s path on its disk.
async fn store(config: &MediaConfig, media: &Media, local: &Path) -> laravel::Result<()> {
    storage::disk(&media.disk)?
        .write_stream(&paths::file(config, media), file_stream(local.to_path_buf()))
        .await
}

/// The bytes of the local file at `path`, in chunks.
fn file_stream(path: std::path::PathBuf) -> impl Stream<Item = std::io::Result<Bytes>> + Send + 'static {
    laravel::stream::try_stream! {
        let mut file = tokio::fs::File::open(&path).await?;
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer).await?;
            if read == 0 {
                break;
            }
            yield Bytes::copy_from_slice(&buffer[..read]);
        }
    }
}

/// The `order_column` of a new file in a model's collection: one more than the highest the
/// collection holds.
async fn next_order(morph: &str, model_id: &ModelId, collection: &str) -> laravel::Result<i64> {
    let highest = Media::query()
        .filter(
            Media::model_type.eq(morph) & Media::model_id.eq(model_id.clone()) & Media::collection_name.eq(collection),
        )
        .max::<i64>(Media::order_column)
        .await?;

    Ok(highest.map_or(1, |highest| highest + 1))
}

/// Deletes the oldest files of a model's collection beyond `limit`.
async fn keep_latest(
    config: &MediaConfig,
    morph: &str,
    model_id: &ModelId,
    collection: &str,
    limit: usize,
) -> laravel::Result<()> {
    let files = Media::query()
        .filter(
            Media::model_type.eq(morph) & Media::model_id.eq(model_id.clone()) & Media::collection_name.eq(collection),
        )
        .order_by(Media::order_column.desc())
        .order_by(Media::id.desc())
        .get()
        .await?;

    delete::remove_all(config, files.into_iter().skip(limit).collect()).await?;

    Ok(())
}
