mod common;

use common::{Product, dimensions, photo, product};
use crenspire_medialibrary::{Media, MediaError, PerformConversions, Source, media};
use laravel::http::client::{self, Attachment};
use laravel::queue;
use laravel::storage;
use laravel::testing::prelude::*;

fn media_error(error: &laravel::Error) -> &MediaError {
    error
        .downcast_ref::<MediaError>()
        .unwrap_or_else(|| panic!("expected a MediaError, got {error}"))
}

#[laravel::test(app = common::create)]
async fn uploading_a_photo_stores_it_and_its_conversions(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let product = product().await?;

    app.post(&format!("/api/products/{}/photos", product.id))
        .attach("photo", Attachment::fake_image("My photo.png", 640, 480))
        .await
        .assert_ok()
        .assert_json_path("file_name", "My-photo.png");

    app.assert_database_has(
        "media",
        json!({
            "model_type": "product",
            "model_id": product.id,
            "collection_name": "images",
            "name": "My-photo",
            "file_name": "My-photo.png",
            "mime_type": "image/png",
            "disk": "public",
        }),
    )
    .await;

    let images = media(&product).get("images").await?;
    assert_eq!(images.len(), 1);
    let image = &images[0];
    assert!(
        image.has_conversion("thumb"),
        "the non-queued thumb is generated while saving"
    );
    assert!(image.has_conversion("preview"), "the sync queue generates the preview");

    let id = image.id;
    disk.assert_exists(&format!("{id}/My-photo.png")).await;
    let thumb = disk.get(&format!("{id}/conversions/My-photo-thumb.png")).await?;
    let preview = disk.get(&format!("{id}/conversions/My-photo-preview.png")).await?;
    assert_eq!(dimensions(&thumb), (40, 40));
    assert_eq!(dimensions(&preview), (100, 75));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_collection_refuses_types_it_does_not_accept(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("public")?;
    let product = product().await?;

    app.post(&format!("/api/products/{}/photos", product.id))
        .attach("photo", Attachment::fake("photo.png", 1))
        .await
        .assert_unprocessable();

    app.assert_database_empty("media").await;

    Ok(())
}

#[laravel::test(app = common::create)]
async fn bytes_are_added_with_their_options(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let product = product().await?;

    let added = media(&product)
        .add(Source::bytes("hello", "notes.txt"))
        .to_collection("documents")
        .using_name("Notes")
        .using_file_name("my notes.txt")
        .with_custom_property("author", "Taylor")
        .save()
        .await?;

    assert_eq!(added.name, "Notes");
    assert_eq!(added.file_name, "my-notes.txt");
    assert_eq!(added.mime_type, "text/plain");
    assert_eq!(added.size, 5);
    assert_eq!(added.custom_property("author"), Some(&json!("Taylor")));
    assert!(!added.has_conversion("thumb"), "a text file has no conversions");

    disk.assert_contents(&added.path(), "hello").await;
    assert_eq!(added.contents().await?, "hello");

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_file_larger_than_its_collection_allows_is_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("public")?;
    let product = product().await?;

    let error = media(&product)
        .add(Source::bytes("hello world", "notes.txt"))
        .to_collection("documents")
        .save()
        .await
        .expect_err("the documents collection takes at most 10 bytes");

    assert!(matches!(
        media_error(&error),
        MediaError::FileTooLarge { max_file_size: 10, .. }
    ));
    assert_eq!(error.status(), 422);
    app.assert_database_empty("media").await;

    Ok(())
}

fn tiny_files() -> Application {
    common::configure().with_env("MEDIA_MAX_FILE_SIZE", "4").create()
}

#[laravel::test(app = tiny_files)]
async fn the_default_max_file_size_comes_from_the_environment() -> laravel::Result<()> {
    let _disk = storage::fake("public")?;
    let product = product().await?;

    let error = media(&product)
        .add(Source::bytes("hello", "notes.txt"))
        .save()
        .await
        .expect_err("MEDIA_MAX_FILE_SIZE is 4 bytes");

    assert!(matches!(media_error(&error), MediaError::FileTooLarge { .. }));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_single_file_collection_keeps_only_the_newest_file() -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let product = product().await?;

    let first = media(&product)
        .add(Source::bytes(photo(10, 10), "first.png"))
        .to_collection("avatar")
        .save()
        .await?;
    let second = media(&product)
        .add(Source::bytes(photo(10, 10), "second.png"))
        .to_collection("avatar")
        .save()
        .await?;

    let avatars = media(&product).get("avatar").await?;
    assert_eq!(avatars.len(), 1);
    assert_eq!(avatars[0].id, second.id);
    assert!(Media::find(first.id).await?.is_none());
    disk.assert_missing(&format!("{}/first.png", first.id)).await;
    disk.assert_missing(&format!("{}/conversions/first-thumb.png", first.id))
        .await;
    disk.assert_exists(&format!("{}/conversions/second-thumb.png", second.id))
        .await;

    Ok(())
}

#[laravel::test(app = common::create)]
async fn queued_conversions_are_generated_by_their_job(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("public")?;
    let queue = queue::fake();
    let product = product().await?;

    let added = media(&product)
        .add(Source::bytes(photo(640, 480), "lamp.png"))
        .to_collection("images")
        .save()
        .await?;

    assert!(added.has_conversion("thumb"));
    assert!(!added.has_conversion("preview"));
    let media_id = added.id;
    queue.assert_pushed_where::<PerformConversions>(|job| job.media_id == media_id && job.conversions == ["preview"]);

    app.job(PerformConversions {
        media_id,
        conversions: vec!["preview".to_owned()],
    })
    .await
    .assert_succeeded();

    let reloaded = Media::find_or_fail(media_id).await?;
    assert!(reloaded.has_conversion("preview"));
    assert!(reloaded.has_conversion("thumb"));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn files_have_urls_and_paths() -> laravel::Result<()> {
    let _disk = storage::fake("public")?;
    let _queue = queue::fake();
    let product = product().await?;

    let added = media(&product)
        .add(Source::bytes(photo(64, 48), "lamp.png"))
        .to_collection("images")
        .save()
        .await?;

    assert_eq!(added.path(), format!("{}/lamp.png", added.id));
    assert_eq!(
        added.conversion_path("thumb")?,
        format!("{}/conversions/lamp-thumb.png", added.id)
    );
    assert!(added.url().await?.ends_with(&format!("/{}/lamp.png", added.id)));
    assert!(
        added
            .conversion_url("thumb")
            .await?
            .ends_with(&format!("/{}/conversions/lamp-thumb.png", added.id))
    );

    let error = added
        .conversion_url("preview")
        .await
        .expect_err("the preview is still queued");
    assert!(matches!(media_error(&error), MediaError::ConversionMissing { .. }));
    assert_eq!(error.status(), 404);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn files_are_downloaded_from_urls() -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let _queue = queue::fake();
    let http = client::fake().with("example.com/images/logo.png", client::response().body(photo(20, 20)));
    let product = product().await?;

    let added = media(&product)
        .add(Source::url("https://example.com/images/logo.png"))
        .to_collection("images")
        .save()
        .await?;

    http.assert_sent_count(1);
    assert_eq!(added.file_name, "logo.png");
    assert_eq!(added.mime_type, "image/png");
    disk.assert_contents(&added.path(), photo(20, 20)).await;

    let error = media(&product)
        .add(Source::url("ftp://example.com/logo.png"))
        .save()
        .await
        .expect_err("only http and https URLs download");
    assert!(matches!(media_error(&error), MediaError::UnreachableUrl { .. }));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn clearing_and_forgetting_delete_rows_and_files(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let product = product().await?;

    let image = media(&product)
        .add(Source::bytes(photo(10, 10), "a.png"))
        .to_collection("images")
        .save()
        .await?;
    let document = media(&product)
        .add(Source::bytes("notes", "b.txt"))
        .to_collection("documents")
        .save()
        .await?;

    assert_eq!(media(&product).clear("images").await?, 1);
    disk.assert_missing(&image.path()).await;
    disk.assert_missing(&format!("{}/conversions/a-thumb.png", image.id))
        .await;
    assert_eq!(media(&product).all().await?.len(), 1);

    assert_eq!(media(&product).forget().await?, 1);
    disk.assert_missing(&document.path()).await;
    app.assert_database_empty("media").await;

    Ok(())
}

#[laravel::test(app = common::create)]
async fn removing_one_file_deletes_its_row_and_directory() -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let product: Product = product().await?;

    let added = media(&product).add(Source::bytes("notes", "notes.txt")).save().await?;
    let path = added.path();
    let id = added.id;

    added.clone().remove().await?;
    added.remove().await?;

    assert!(Media::find(id).await?.is_none());
    disk.assert_missing(&path).await;

    Ok(())
}
