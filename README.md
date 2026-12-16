# Media Library for Laravel Rust

<!-- crenspire:header -->
![Laravel Rust 0.3](https://img.shields.io/badge/Laravel%20Rust-0.3-ff2d20) ![Rust 1.99+](https://img.shields.io/badge/rust-1.99%2B-dea584) [![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Also available for Laravel Go: [crenspire/laravel-go-medialibrary](https://github.com/crenspire/laravel-go-medialibrary).

<!-- crenspire:docs -->
**Documentation:** [crenspire.github.io/laravel-rust-medialibrary](https://crenspire.github.io/laravel-rust-medialibrary/)

- [Introduction](#introduction)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Collections](#collections)
    - [Conversions](#conversions)
- [Adding files](#adding-files)
- [Retrieving files](#retrieving-files)
- [Deleting files](#deleting-files)
- [Commands](#commands)
- [Testing](#testing)
- [Roadmap](#roadmap)

<a name="introduction"></a>
## Introduction

`crenspire-medialibrary` attaches files to any model of a [Laravel Rust](https://laravel.com/rust) application, in the manner of [spatie/laravel-medialibrary](https://github.com/spatie/laravel-medialibrary). Files live on your application's storage disks, and a `media` table records which model, and which collection of that model, each file belongs to. Image files may have conversions, such as thumbnails, generated on your queue.

It is the Rust counterpart of the Laravel Go package [`github.com/crenspire/laravel-go-medialibrary`](https://github.com/crenspire/laravel-go-medialibrary): both use the same `media` table and the same environment variables, so applications on both stacks can share a database.

> [!WARNING]
> This package targets Laravel Rust 0.3, which is in beta. A framework release may break it until both reach 1.0.

<a name="installation"></a>
## Installation

Add the crate to your application:

```shell
cargo add crenspire-medialibrary
```

Until the crate is published on crates.io, add it from GitHub instead:

```shell
cargo add crenspire-medialibrary --git https://github.com/crenspire/laravel-rust-medialibrary
```

Then register its service provider in `src/app.rs`:

```rust
use crenspire_medialibrary::MediaLibraryServiceProvider;

Application::configure()
    .with_providers(|providers| {
        providers.add(MediaLibraryServiceProvider);
    })
```

The provider adds a migration that creates the `media` table, so run your migrations:

```shell
laravel migrate
```

Conversions use the [`image`](https://crates.io/crates/image) crate with its JPEG, PNG, and GIF codecs; Cargo resolves it along with the package.

<a name="configuration"></a>
## Configuration

The package reads these environment variables:

| Variable | Sets | Default |
| --- | --- | --- |
| `MEDIA_DISK` | The disk that holds files | Your default disk (`FILESYSTEM_DISK`) |
| `MEDIA_CONVERSIONS_DISK` | The disk that holds conversions | The disk of each file |
| `MEDIA_PREFIX` | A directory on the disks that holds every media directory, such as `media` | The disk's root |
| `MEDIA_MAX_FILE_SIZE` | The largest file that may be added, in bytes | `10485760` (10 MiB) |
| `MEDIA_QUEUE_CONVERSIONS` | Whether conversions are generated on the queue | `true` |
| `MEDIA_QUEUE` | The queue that conversion jobs are pushed to | The connection's default queue |
| `MEDIA_KEY_TYPE` | The type of the `model_id` column: `int`, `uuid`, or `string` | `int` |

Files that visitors should see, such as product photos, belong on the `public` disk, so set `MEDIA_DISK=public`. Files on the default `local` disk are private and download only through [temporary URLs](#retrieving-files) or your own handlers.

`MEDIA_KEY_TYPE` must match the keys of the models you attach files to, because PostgreSQL won't compare a big integer column with text. Set it before you first run the migrations.

Every setting is a field of the `MediaConfig` section, which you may change in `src/app.rs` with `section_mut`. The application refuses to start when a setting is invalid, such as a disk that isn't configured.

<a name="collections"></a>
### Collections

A model's files are grouped into named collections, such as `images` or `avatar`. Files go to the `default` collection unless you name another, and a collection needs no definition before you use it. To give a collection rules, define the model's collections with `MediaConfig::define`:

```rust
use crenspire_medialibrary::{Collection, MediaConfig, ModelMedia};

use crate::models::Product;

Application::configure()
    .with_config(|config, _| {
        config.section_mut::<MediaConfig>().define::<Product>(
            ModelMedia::new()
                .collection(Collection::new("images").accepts_mime_types(["image/jpeg", "image/png"]))
                .collection(
                    Collection::new("manual")
                        .single_file()
                        .accepts_mime_types(["application/pdf"])
                        .max_file_size(20 * 1024 * 1024),
                )
                .collection(Collection::new("gallery").only_keep_latest(10).disk("s3")),
        );
    })
```

| Method | Meaning |
| --- | --- |
| `single_file()` | Adding a file deletes the collection's other files |
| `only_keep_latest(n)` | Adding a file deletes the oldest files beyond `n` |
| `accepts_mime_types([..])` | The types the collection accepts, such as `image/png` or `image/*`, detected from the file's bytes |
| `max_file_size(bytes)` | The largest file in bytes, overriding `MEDIA_MAX_FILE_SIZE` |
| `disk(name)`, `conversions_disk(name)` | Disks for the collection, overriding the package's |

Models are told apart by their morph name, which is the struct's name in snake case (`product`) unless `#[model(morph = "..")]` sets another.

<a name="conversions"></a>
### Conversions

Conversions are resized copies of a model's JPEG, PNG, and GIF files, such as thumbnails. Define them beside the collections:

```rust
use crenspire_medialibrary::{Collection, Conversion, Format, ModelMedia};

ModelMedia::new()
    .collection(Collection::new("images").accepts_mime_types(["image/*"]))
    .conversion(Conversion::new("thumb").crop(300, 300).non_queued())
    .conversion(
        Conversion::new("large")
            .width(1600)
            .format(Format::Jpg)
            .quality(80)
            .performed_on(["images"]),
    )
```

`contain(width, height)`, the default fit, shrinks the image to fit inside the width and height (set only `width` or `height` to scale by one side) and never enlarges it. `crop(width, height)` covers the size and crops around the center. A conversion is a `png` for PNG and GIF files and a `jpg` for JPEGs unless you set `format`; a JPEG's transparent pixels become white.

By default, the package queues a `PerformConversions` job for each new image, so run a [queue worker](https://github.com/laravel/rust-framework/blob/0.x/docs/queues.md). Conversions marked `non_queued()`, or every conversion when `MEDIA_QUEUE_CONVERSIONS=false`, are generated while the file is added. Each generated conversion is recorded in the file's `generated_conversions` column.

<a name="adding-files"></a>
## Adding files

Pass a model to `media`, then `add` a source, choose options, and `save`. The model must have been created first:

```rust
use crenspire_medialibrary::media;
use laravel::http::UploadedFile;
use laravel::prelude::*;

use crate::models::Product;

#[laravel::input]
#[validate(authenticated)]
pub struct StorePhoto {
    #[validate(required, image, max_kilobytes(10240))]
    photo: UploadedFile,
}

pub async fn store(product: Product, Valid(form): Valid<StorePhoto>) -> laravel::Result<Redirect> {
    media(&product)
        .add(form.photo)
        .to_collection("images")
        .using_name("Front view")
        .with_custom_property("alt", "The lamp from the front")
        .save()
        .await?;

    Ok(Redirect::back())
}
```

A file a collection refuses returns a `MediaError::FileTooLarge` or `MediaError::FileUnacceptable`, which answer with `422`. To inspect one, use `error.downcast_ref::<MediaError>()`.

Files come from one of five sources:

| Source | Adds |
| --- | --- |
| An `UploadedFile`, or `Source::upload(&file)` | A file uploaded in the current request |
| `Source::reader(reader, "report.pdf")` | What an `AsyncRead` reads, under a name |
| `Source::bytes(data, "notes.txt")` | Bytes in memory, under a name |
| `Source::path("/tmp/export.csv")` | A file on the local filesystem, which stays in place |
| `Source::url("https://example.com/logo.png")` | A download through Laravel's HTTP client |

`Source::url` downloads whatever address it's given, so check addresses that users type before you pass them.

Besides `to_collection`, `using_name`, and `with_custom_property` (or `with_custom_properties`), you may call `using_file_name` to choose the stored file's name and `on_disk` to choose its disk. Each file is stored at `<media id>/<file name>`, and its conversions at `<media id>/conversions/<name>-<conversion>.<extension>`. File names are made safe for storage: spaces and characters such as `#` become dashes. A type is always detected from the file's bytes; a name without an extension gets one that matches them.

<a name="retrieving-files"></a>
## Retrieving files

```rust
let images = media(&product).get("images").await?;       // In their order
let all = media(&product).all().await?;                  // Every collection
let avatar = media(&user).first("avatar").await?;        // An Option<Media>
let file = Media::find(id).await?;                       // By ID, like any model
let query = media(&product).query()?;                    // A query of your own
```

Each `Media` is a model with `name`, `file_name`, `mime_type`, `size`, `collection_name`, and `disk` fields, along with `custom_property(name)`, `has_conversion(name)`, `extension()`, and `is_image()`. To link to a file or one of its conversions:

```rust
let link = media.url().await?;
let thumb = media.conversion_url("thumb").await?;
let private = media.temporary_url(5.minutes()).await?;
let private_thumb = media.conversion_temporary_url("thumb", 5.minutes()).await?;
```

`url` needs a disk with public URLs, such as `public` or S3. `temporary_url` works on S3, Laravel Cloud, and local disks with a mount (such as `local`). A conversion that hasn't been generated yet returns `MediaError::ConversionMissing`, which answers with `404`.

To serve a file through a handler of your own, which can authorize the request first, use `path` (or `conversion_path`) with the disk's download responses, or read the file with `open` or `contents`:

```rust
pub async fn download(media: Media) -> laravel::Result<FileResponse> {
    // Authorize the request...

    media.file_disk()?.download(&media.path())
}
```

<a name="deleting-files"></a>
## Deleting files

```rust
media.remove().await?;                                    // One file
let count = media(&product).clear("images").await?;       // A collection
let count = media(&product).forget().await?;              // Every file of the model
```

Each removes the rows and the files with their conversions. The model's own `delete` removes only the row, so prefer `remove`. The package doesn't delete files when you delete a model, so call `forget` when you do, for example in a listener of `Deleted<Product>`.

<a name="commands"></a>
## Commands

```shell
laravel medialibrary:regenerate                       # Every conversion of every file
laravel medialibrary:regenerate product               # Only products' files
laravel medialibrary:regenerate --only=thumb --ids=4,5
laravel medialibrary:regenerate --only-missing

laravel medialibrary:clean --dry-run                  # List orphaned files
laravel medialibrary:clean                            # Delete them
```

`medialibrary:regenerate` generates conversions in the command rather than on the queue. `medialibrary:clean` deletes media directories whose row is gone, and conversion files that are no longer defined or recorded. It only looks at directories named with a number inside `MEDIA_PREFIX`, so set a prefix if your disk holds other numbered directories.

<a name="testing"></a>
## Testing

Fake the disks your files go to with `storage::fake`, then assert on them:

```rust
use crenspire_medialibrary::media;
use laravel::http::client::Attachment;
use laravel::storage;
use laravel::testing::prelude::*;

#[laravel::test]
async fn products_have_photos(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let product = Product::factory().create().await?;

    app.post(&format!("/products/{}/photos", product.id))
        .attach("photo", Attachment::fake_image("lamp.png", 640, 480))
        .await
        .assert_redirect();

    let images = media(&product).get("images").await?;
    assert_eq!(images.len(), 1);
    disk.assert_exists(&images[0].path()).await;

    Ok(())
}
```

Tests run jobs on the `sync` connection, so queued conversions are generated before `save` returns. To check that they were queued instead, call `queue::fake()` and `assert_pushed::<PerformConversions>()`, and run the job with `app.job(..)`. `Source::url` downloads through Laravel's HTTP client, so `client::fake()` answers it.

Run the package's own tests with `cargo test`. They use an in-memory SQLite database.

<a name="roadmap"></a>
## Roadmap

- Responsive image sets (`srcset`) and WebP conversions.
- EXIF orientation for JPEGs from cameras.
- Reordering files (`setNewOrder`) and moving or copying files between models.
- Deleting files only after the surrounding database transaction commits.
- A `#[morph_many]`-style relationship for eager loading.

## More packages

This package is one of crenspire's community packages for Laravel Rust. See them all at [github.com/crenspire](https://github.com/crenspire).

## License

MIT. See [LICENSE](LICENSE).
