//! Where files and conversions live on their disks.

use crate::config::MediaConfig;
use crate::definitions::Format;
use crate::media::Media;

/// The directory that holds a media item's file and conversions: `<prefix>/<id>`.
pub(crate) fn directory(config: &MediaConfig, id: u64) -> String {
    join(config.trimmed_prefix(), &id.to_string())
}

/// The directory that holds a media item's conversions: `<prefix>/<id>/conversions`.
pub(crate) fn conversions_directory(config: &MediaConfig, id: u64) -> String {
    join(&directory(config, id), "conversions")
}

/// Where a media item's file is stored: `<prefix>/<id>/<file name>`.
pub(crate) fn file(config: &MediaConfig, media: &Media) -> String {
    join(&directory(config, media.id), &media.file_name)
}

/// Where a media item's conversion named `conversion` is stored:
/// `<prefix>/<id>/conversions/<name>-<conversion>.<extension>`.
pub(crate) fn conversion(config: &MediaConfig, media: &Media, conversion: &str) -> String {
    let format = config.conversion(&media.model_type, conversion).map_or_else(
        || Format::for_mime_type(&media.mime_type),
        |c| c.format_for(&media.mime_type),
    );

    join(
        &conversions_directory(config, media.id),
        &conversion_file_name(&media.file_name, conversion, format),
    )
}

/// The name of a conversion of the file `file_name`, such as `photo-thumb.jpg`.
pub(crate) fn conversion_file_name(file_name: &str, conversion: &str, format: Format) -> String {
    let base = match file_name.rfind('.') {
        Some(dot) if dot > 0 => &file_name[..dot],
        _ => file_name,
    };

    format!("{base}-{conversion}.{}", format.extension())
}

fn join(directory: &str, name: &str) -> String {
    if directory.is_empty() {
        name.to_owned()
    } else {
        format!("{directory}/{name}")
    }
}

/// Whether `path` is a relative storage path without empty, `.`, or `..` segments.
pub(crate) fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// Makes a file name safe to store: drops any directory, replaces characters that aren't safe in
/// paths and URLs with dashes, and removes leading dots so the file isn't hidden.
pub(crate) fn sanitize_file_name(name: &str) -> String {
    let name = name.replace('\\', "/");
    let name = name.rsplit('/').next().unwrap_or_default();
    let name: String = name
        .chars()
        .map(|character| {
            if character.is_control() || character.is_whitespace() || "#/:*?\"<>|%".contains(character) {
                '-'
            } else {
                character
            }
        })
        .collect();
    let name = name.trim_start_matches('.');

    if name.is_empty() {
        "file".to_owned()
    } else {
        name.to_owned()
    }
}

/// Whether `name` has an extension, such as `.pdf`.
pub(crate) fn has_extension(name: &str) -> bool {
    name.rfind('.').is_some_and(|dot| dot > 0 && dot + 1 < name.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_made_safe() {
        assert_eq!(sanitize_file_name("My photo.png"), "My-photo.png");
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name(r"C:\Users\taylor\a#b.txt"), "a-b.txt");
        assert_eq!(sanitize_file_name(".env"), "env");
        assert_eq!(sanitize_file_name(".."), "file");
    }

    #[test]
    fn conversions_are_named_after_the_file() {
        assert_eq!(
            conversion_file_name("photo.jpeg", "thumb", Format::Jpg),
            "photo-thumb.jpg"
        );
        assert_eq!(conversion_file_name("logo", "thumb", Format::Png), "logo-thumb.png");
    }

    #[test]
    fn storage_paths_are_relative() {
        assert!(valid_path("media/2026"));
        assert!(!valid_path("/media"));
        assert!(!valid_path("media/../secrets"));
        assert!(!valid_path("media//x"));
    }
}
