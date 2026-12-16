//! Where an added file comes from.

use std::fmt;
use std::path::{Path, PathBuf};

use laravel::http::UploadedFile;
use laravel::http::client;
use laravel::stream::TryStreamExt;
use tempfile::TempPath;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use crate::error::MediaError;
use crate::paths;

/// How many bytes of a file are read to detect its type.
const SNIFF_BYTES: usize = 8 * 1024;

/// A file to add to a model with [`MediaOf::add`](crate::MediaOf::add).
///
/// An [`UploadedFile`] converts into a source, so a form's upload may be passed straight to
/// `add`. The file's type is always detected from its bytes, never from its name.
///
/// ```no_run
/// use crenspire_medialibrary::Source;
///
/// let report = Source::path("/tmp/export.csv");
/// let logo = Source::url("https://example.com/logo.png");
/// let notes = Source::bytes("Remember the milk", "notes.txt");
/// ```
pub struct Source(Kind);

enum Kind {
    Upload(UploadedFile),
    Path(PathBuf),
    Url(String),
    Reader {
        reader: Box<dyn AsyncRead + Send + Unpin>,
        name: String,
    },
    Bytes {
        data: Vec<u8>,
        name: String,
    },
}

impl Source {
    /// A file uploaded in the current request. Add it before the handler returns, because
    /// Laravel deletes the upload's temporary file once the request is done. Its name defaults
    /// to the name the browser sent, made safe for storage.
    #[must_use]
    pub fn upload(file: &UploadedFile) -> Self {
        Self(Kind::Upload(file.clone()))
    }

    /// The file at `path` on the local filesystem, such as one a command generated. The file is
    /// copied to storage and left in place.
    #[must_use]
    pub fn path(path: impl Into<PathBuf>) -> Self {
        Self(Kind::Path(path.into()))
    }

    /// The file downloaded from `url` with Laravel's HTTP client, so `client::fake()` answers it
    /// in tests. Only `http` and `https` URLs are accepted, and the file is named after the last
    /// segment of the URL's path.
    ///
    /// Downloading an address that a user typed lets them make your server request anything it
    /// can reach, so check such addresses first.
    #[must_use]
    pub fn url(url: impl Into<String>) -> Self {
        Self(Kind::Url(url.into()))
    }

    /// What `reader` reads, under `name`, such as `report.pdf`. The bytes are copied to a
    /// temporary file first, so the reader may be a stream of unknown length. A name without an
    /// extension gets one that matches the bytes.
    #[must_use]
    pub fn reader(reader: impl AsyncRead + Send + Unpin + 'static, name: impl Into<String>) -> Self {
        Self(Kind::Reader {
            reader: Box::new(reader),
            name: name.into(),
        })
    }

    /// The bytes `data`, under `name`. A name without an extension gets one that matches the
    /// bytes.
    #[must_use]
    pub fn bytes(data: impl Into<Vec<u8>>, name: impl Into<String>) -> Self {
        Self(Kind::Bytes {
            data: data.into(),
            name: name.into(),
        })
    }

    /// Copies the source to the local filesystem if it isn't there already, refusing more than
    /// `limit` bytes, and detects its type.
    pub(crate) async fn open(self, limit: u64) -> laravel::Result<LocalFile> {
        match self.0 {
            Kind::Upload(upload) => {
                if upload.size() > limit {
                    return Err(too_large(upload.size(), limit));
                }
                let path = upload.path().to_path_buf();
                let name = upload.client_name().to_owned();
                LocalFile::detect(path, name, upload.size(), Guard::Upload(upload)).await
            }
            Kind::Path(path) => {
                let metadata = tokio::fs::metadata(&path).await?;
                if !metadata.is_file() {
                    return Err(MediaError::invalid_source(format!("{} isn't a regular file", path.display())).into());
                }
                if metadata.len() > limit {
                    return Err(too_large(metadata.len(), limit));
                }
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                LocalFile::detect(path, name, metadata.len(), Guard::None).await
            }
            Kind::Reader { mut reader, name } => {
                let (path, size) = spool_reader(&mut reader, limit).await?;
                LocalFile::detect(path.to_path_buf(), name, size, Guard::Temporary(path)).await
            }
            Kind::Bytes { data, name } => {
                let size = data.len() as u64;
                if size > limit {
                    return Err(too_large(size, limit));
                }
                let (path, _) = spool_reader(&mut data.as_slice(), limit).await?;
                LocalFile::detect(path.to_path_buf(), name, size, Guard::Temporary(path)).await
            }
            Kind::Url(url) => download(url, limit).await,
        }
    }
}

impl From<UploadedFile> for Source {
    fn from(file: UploadedFile) -> Self {
        Self(Kind::Upload(file))
    }
}

impl From<&UploadedFile> for Source {
    fn from(file: &UploadedFile) -> Self {
        Self::upload(file)
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Kind::Upload(upload) => f.debug_tuple("Upload").field(&upload.client_name()).finish(),
            Kind::Path(path) => f.debug_tuple("Path").field(path).finish(),
            Kind::Url(url) => f.debug_tuple("Url").field(url).finish(),
            Kind::Reader { name, .. } => f.debug_struct("Reader").field("name", name).finish_non_exhaustive(),
            Kind::Bytes { data, name } => f
                .debug_struct("Bytes")
                .field("name", name)
                .field("len", &data.len())
                .finish(),
        }
    }
}

/// Keeps a source's local file alive until it has been stored.
#[derive(Debug)]
enum Guard {
    None,
    Upload(#[allow(dead_code)] UploadedFile),
    Temporary(#[allow(dead_code)] TempPath),
}

/// A source's file on the local filesystem, ready to store.
#[derive(Debug)]
pub(crate) struct LocalFile {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) mime_type: String,
    _guard: Guard,
}

impl LocalFile {
    async fn detect(path: PathBuf, name: String, size: u64, guard: Guard) -> laravel::Result<Self> {
        let head = read_head(&path).await?;
        let (mime_type, extension) = sniff(&head);
        let name = if paths::has_extension(&name) {
            name
        } else {
            let base = name.trim_end_matches('.');
            let base = if base.is_empty() { "file" } else { base };
            format!("{base}.{extension}")
        };

        Ok(Self {
            path,
            name,
            size,
            mime_type,
            _guard: guard,
        })
    }
}

fn too_large(size: u64, max_file_size: u64) -> laravel::Error {
    MediaError::FileTooLarge { size, max_file_size }.into()
}

/// Reads the first bytes of the file at `path`.
async fn read_head(path: &Path) -> laravel::Result<Vec<u8>> {
    let file = tokio::fs::File::open(path).await?;
    let mut head = Vec::with_capacity(SNIFF_BYTES);
    file.take(SNIFF_BYTES as u64).read_to_end(&mut head).await?;

    Ok(head)
}

/// Detects a file's MIME type and extension from its first bytes, as the framework does for
/// uploads, and recognizes text, which has no signature.
pub(crate) fn sniff(head: &[u8]) -> (String, &'static str) {
    if let Some(detected) = infer::get(head) {
        return (detected.mime_type().to_owned(), detected.extension());
    }
    if looks_like_text(head) {
        return ("text/plain".to_owned(), "txt");
    }

    ("application/octet-stream".to_owned(), "bin")
}

/// Whether `head` is UTF-8 text without NUL bytes. A character cut off at the end of the sample
/// still counts as text.
fn looks_like_text(head: &[u8]) -> bool {
    if head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(error) => error.error_len().is_none(),
    }
}

/// Creates an empty temporary file.
async fn temporary_file() -> laravel::Result<(tokio::fs::File, TempPath)> {
    let file = laravel::task::spawn_blocking(tempfile::NamedTempFile::new).await??;
    let (file, path) = file.into_parts();

    Ok((tokio::fs::File::from_std(file), path))
}

/// Copies what `reader` reads to a temporary file, refusing more than `limit` bytes.
async fn spool_reader<R: AsyncRead + Unpin + ?Sized>(reader: &mut R, limit: u64) -> laravel::Result<(TempPath, u64)> {
    let (mut file, path) = temporary_file().await?;
    let size = tokio::io::copy(&mut reader.take(limit.saturating_add(1)), &mut file).await?;
    file.flush().await?;
    if size > limit {
        return Err(too_large(size, limit));
    }

    Ok((path, size))
}

/// Downloads `url` to a temporary file, refusing more than `limit` bytes.
async fn download(url: String, limit: u64) -> laravel::Result<LocalFile> {
    let unreachable = |reason: String| -> laravel::Error {
        MediaError::UnreachableUrl {
            url: url.clone(),
            reason,
        }
        .into()
    };
    let Some(name) = url_file_name(&url) else {
        return Err(unreachable("only http and https URLs can be downloaded".to_owned()));
    };

    let response = client::get(url.as_str())
        .ensure_successful()
        .stream()
        .await
        .map_err(|error| unreachable(error.to_string()))?;
    let mut chunks = response.chunks();
    let (mut file, path) = temporary_file().await?;
    let mut size: u64 = 0;
    while let Some(chunk) = chunks
        .try_next()
        .await
        .map_err(|error| unreachable(error.to_string()))?
    {
        size = size.saturating_add(chunk.len() as u64);
        if size > limit {
            return Err(too_large(limit.saturating_add(1), limit));
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;

    LocalFile::detect(path.to_path_buf(), name, size, Guard::Temporary(path)).await
}

/// The file name in an `http` or `https` URL: the last segment of its path, which may be empty.
/// Returns `None` for other URLs.
fn url_file_name(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty() {
        return None;
    }

    Some(path.rsplit('/').next().unwrap_or_default().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_are_detected_from_bytes() {
        let png = [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, b'I', b'H', b'D', b'R',
        ];
        assert_eq!(sniff(&png), ("image/png".to_owned(), "png"));
        assert_eq!(sniff(b"hello"), ("text/plain".to_owned(), "txt"));
        assert_eq!(sniff(&[0, 0, 0, 0]), ("application/octet-stream".to_owned(), "bin"));
    }

    #[test]
    fn file_names_come_from_the_url_path() {
        assert_eq!(
            url_file_name("https://example.com/a/logo.png?v=2"),
            Some("logo.png".to_owned())
        );
        assert_eq!(url_file_name("http://example.com"), Some(String::new()));
        assert_eq!(url_file_name("ftp://example.com/logo.png"), None);
        assert_eq!(url_file_name("https:///logo.png"), None);
    }
}
