//! The `medialibrary:regenerate` and `medialibrary:clean` commands.

use std::collections::{BTreeSet, HashSet};

use laravel::console::{Console, command};
use laravel::storage::{self, Disk};
use laravel::stream::TryStreamExt;

use crate::config::MediaConfig;
use crate::conversions;
use crate::media::Media;
use crate::paths;

/// Generate the conversions of stored media again.
///
/// The conversions run in the command rather than on the queue, such as after a conversion's
/// size changed.
#[command("medialibrary:regenerate")]
pub async fn regenerate(
    /// Only regenerate the media of this model type, such as `product`.
    model: Option<String>,
    /// Only generate these conversions, separated by commas.
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Only regenerate the media with these IDs, separated by commas.
    #[arg(long, value_delimiter = ',')]
    ids: Vec<u64>,
    /// Only generate conversions that haven't been generated.
    #[arg(long)]
    only_missing: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let app_config = laravel::config();
    let config = app_config.section::<MediaConfig>();

    let mut query = Media::query();
    if let Some(model) = &model {
        query = query.filter(Media::model_type.eq(model.as_str()));
    }
    if !ids.is_empty() {
        query = query.filter(Media::id.is_in(ids));
    }

    let mut regenerated = 0_u64;
    let mut files = query.lazy_by_id(100);
    while let Some(mut media) = files.try_next().await? {
        if !media.is_image() {
            continue;
        }
        let names: Vec<String> = config
            .conversions(&media.model_type, &media.collection_name)
            .into_iter()
            .filter(|conversion| only.is_empty() || only.contains(&conversion.name))
            .filter(|conversion| !only_missing || !media.has_conversion(&conversion.name))
            .map(|conversion| conversion.name)
            .collect();
        if names.is_empty() {
            continue;
        }
        if let Err(error) = conversions::perform(config, &mut media, Some(names.as_slice())).await {
            console.error(format!("Media {}: {error}", media.id));
            continue;
        }
        regenerated += 1;
    }
    console.success(format!("Regenerated the conversions of {regenerated} media items."));

    Ok(())
}

/// Delete stored files that no media item owns.
///
/// It deletes the directories of deleted media, and conversions that are no longer defined or
/// generated. It looks only at directories named with a number inside `MEDIA_PREFIX`, on the
/// disks that media rows use and on `MEDIA_DISK`.
#[command("medialibrary:clean")]
pub async fn clean(
    /// List the files without deleting them.
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let app_config = laravel::config();
    let config = app_config.section::<MediaConfig>();

    let mut disks: BTreeSet<String> = Media::query().pluck(Media::disk).await?.into_iter().collect();
    disks.extend(Media::query().pluck(Media::conversions_disk).await?);
    disks.insert(config.default_disk(&app_config.filesystems).to_owned());

    let mut cleaner = Cleaner {
        config,
        console: &mut *console,
        dry_run,
        found: 0,
    };
    for name in disks {
        if !app_config.filesystems.disks.contains_key(&name) {
            cleaner
                .console
                .warn(format!("Skipping the {name} disk, which isn't configured."));
            continue;
        }
        cleaner.clean_disk(&name, &storage::disk(&name)?).await?;
    }

    let found = cleaner.found;
    if dry_run {
        console.info(format!("Found {found} orphaned files and directories."));
    } else {
        console.success(format!("Deleted {found} orphaned files and directories."));
    }

    Ok(())
}

struct Cleaner<'a> {
    config: &'a MediaConfig,
    console: &'a mut Console,
    dry_run: bool,
    found: u64,
}

impl Cleaner<'_> {
    /// Deletes the media directories on `disk` whose row is gone or uses other disks, and the
    /// stray conversions of the rest.
    async fn clean_disk(&mut self, name: &str, disk: &Disk) -> laravel::Result<()> {
        let directories: Vec<String> = disk.directories(self.config.trimmed_prefix()).try_collect().await?;
        for directory in directories {
            let Ok(id) = directory.rsplit('/').next().unwrap_or_default().parse::<u64>() else {
                continue;
            };
            match Media::find(id).await? {
                Some(media) if name == media.disk || name == media.conversions_disk => {
                    self.clean_conversions(name, disk, &media).await?;
                }
                _ => {
                    self.report(name, &directory);
                    if !self.dry_run {
                        disk.delete_directory(&directory).await?;
                    }
                    self.found += 1;
                }
            }
        }

        Ok(())
    }

    /// Deletes the files in `media`'s conversions directory on `disk` that aren't conversions it
    /// has.
    async fn clean_conversions(&mut self, name: &str, disk: &Disk, media: &Media) -> laravel::Result<()> {
        let mut keep = HashSet::new();
        if name == media.conversions_disk {
            for conversion in self.config.conversions(&media.model_type, &media.collection_name) {
                if media.has_conversion(&conversion.name) {
                    keep.insert(paths::conversion(self.config, media, &conversion.name));
                }
            }
        }

        let files: Vec<String> = disk
            .files(&paths::conversions_directory(self.config, media.id))
            .try_collect()
            .await?;
        for file in files.into_iter().filter(|file| !keep.contains(file)) {
            self.report(name, &file);
            if !self.dry_run {
                disk.delete(&file).await?;
            }
            self.found += 1;
        }

        Ok(())
    }

    fn report(&mut self, disk: &str, path: &str) {
        let verb = if self.dry_run { "Would delete" } else { "Deleting" };
        self.console.line(format!("{verb} {disk}:{path}"));
    }
}
