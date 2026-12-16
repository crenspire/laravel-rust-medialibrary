mod common;

use common::Product;
use crenspire_medialibrary::{Collection, Conversion, KeyType, MediaConfig, ModelMedia};
use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn settings_come_from_the_environment(app: Application) {
    let config = app.config();
    let media = config.section::<MediaConfig>();

    assert_eq!(media.disk.as_deref(), Some("public"));
    assert_eq!(media.max_file_size, 10 * 1024 * 1024);
    assert!(media.queue_conversions);
    assert_eq!(media.key_type, KeyType::Int);
    assert!(media.definition("product").is_some());
}

#[laravel::test]
async fn an_unknown_disk_stops_the_application_from_booting() {
    let error = common::configure()
        .with_env("MEDIA_DISK", "missing")
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();

    assert!(error.contains("MEDIA_DISK names the disk `missing`"), "{error}");
}

#[laravel::test]
async fn an_invalid_definition_stops_the_application_from_booting() {
    let error = common::configure()
        .with_config(|config, _| {
            config.section_mut::<MediaConfig>().define::<Product>(
                ModelMedia::new()
                    .collection(Collection::new("images").disk("nowhere"))
                    .conversion(
                        Conversion::new("thumb")
                            .width(40)
                            .fit(crenspire_medialibrary::Fit::Crop),
                    ),
            );
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();

    assert!(error.contains("the disk `nowhere`"), "{error}");
    assert!(error.contains("conversion thumb crops"), "{error}");
}

#[test]
fn an_unknown_key_type_stops_the_application_from_booting() {
    let error = common::configure()
        .with_env("MEDIA_KEY_TYPE", "bigint")
        .try_create()
        .err()
        .expect("an unknown key type should stop the application");

    assert!(error.to_string().contains("MEDIA_KEY_TYPE"), "got {error}");
}
