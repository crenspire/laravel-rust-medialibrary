mod common;

use common::{photo, product};
use crenspire_medialibrary::{Media, Source, media};
use laravel::queue;
use laravel::storage;
use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn regenerate_generates_missing_conversions(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let product = product().await?;
    let added = {
        let _queue = queue::fake();
        media(&product)
            .add(Source::bytes(photo(640, 480), "lamp.png"))
            .to_collection("images")
            .save()
            .await?
    };
    assert!(!added.has_conversion("preview"));

    app.command(&format!(
        "medialibrary:regenerate product --ids={} --only-missing",
        added.id
    ))
    .await
    .assert_successful()
    .assert_error_output_contains("Regenerated the conversions of 1 media items.");

    let reloaded = Media::find_or_fail(added.id).await?;
    assert!(reloaded.has_conversion("preview"));
    disk.assert_exists(&format!("{}/conversions/lamp-preview.png", added.id))
        .await;

    Ok(())
}

#[laravel::test(app = common::create)]
async fn regenerate_can_be_limited_to_some_conversions(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let product = product().await?;
    let added = media(&product)
        .add(Source::bytes(photo(64, 64), "lamp.png"))
        .to_collection("images")
        .save()
        .await?;
    let thumb = format!("{}/conversions/lamp-thumb.png", added.id);
    disk.delete(&thumb).await?;

    app.command("medialibrary:regenerate --only=thumb")
        .await
        .assert_successful();

    disk.assert_exists(&thumb).await;

    Ok(())
}

#[laravel::test(app = common::create)]
async fn clean_deletes_files_that_no_media_owns(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let product = product().await?;
    let added = media(&product)
        .add(Source::bytes(photo(10, 10), "lamp.png"))
        .to_collection("images")
        .save()
        .await?;

    let orphan = "987654/old.png".to_owned();
    let stray = format!("{}/conversions/lamp-gone.png", added.id);
    disk.put(&orphan, "old").await?;
    disk.put(&stray, "gone").await?;

    app.command("medialibrary:clean --dry-run")
        .await
        .assert_successful()
        .assert_output_contains("Would delete public:987654")
        .assert_output_contains(&format!("Would delete public:{stray}"));
    disk.assert_exists(&orphan).await;
    disk.assert_exists(&stray).await;

    app.command("medialibrary:clean").await.assert_successful();

    disk.assert_missing(&orphan).await;
    disk.assert_missing(&stray).await;
    disk.assert_exists(&added.path()).await;
    disk.assert_exists(&format!("{}/conversions/lamp-thumb.png", added.id))
        .await;

    Ok(())
}
