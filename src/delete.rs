//! Deleting files with their rows.

use laravel::storage;

use crate::config::MediaConfig;
use crate::media::Media;
use crate::paths;

/// Deletes `media`'s row, then the directory that holds its file and conversions on each of its
/// disks. A row that's already gone isn't an error.
pub(crate) async fn remove(config: &MediaConfig, media: Media) -> laravel::Result<()> {
    let directory = paths::directory(config, media.id);
    let disk = media.disk.clone();
    let conversions_disk = media.conversions_disk.clone();

    media.delete().await?;

    storage::disk(&disk)?.delete_directory(&directory).await?;
    if conversions_disk != disk {
        storage::disk(&conversions_disk)?.delete_directory(&directory).await?;
    }

    Ok(())
}

/// Deletes each of `files` as [`remove`] does, and returns how many it deleted.
pub(crate) async fn remove_all(config: &MediaConfig, files: Vec<Media>) -> laravel::Result<u64> {
    let mut removed = 0;
    for media in files {
        remove(config, media).await?;
        removed += 1;
    }

    Ok(removed)
}

/// Deletes `media`'s row and its files: one file of a model, with its conversions.
///
/// It's the same as [`Media::remove`].
///
/// # Errors
///
/// Fails when the row or the files can't be deleted.
///
/// # Panics
///
/// Panics outside an application context.
pub async fn delete(media: Media) -> laravel::Result<()> {
    media.remove().await
}
