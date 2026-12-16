#![allow(dead_code)]

use std::io::Cursor;

use crenspire_medialibrary::{
    Collection, Conversion, Media, MediaConfig, MediaLibraryServiceProvider, ModelMedia, media,
};
use image::{ImageFormat, Rgba, RgbaImage};
use laravel::foundation::ApplicationBuilder;
use laravel::http::UploadedFile;
use laravel::model::{create, model};
use laravel::prelude::*;
use laravel::time::Timestamp;

laravel::db::migrations!(pub fn test_migrations = "tests/database/migrations");

/// The model that the tests attach files to.
#[model]
pub struct Product {
    pub id: u64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", "sqlite::memory:"),
            ("QUEUE_CONNECTION", "sync"),
            ("CACHE_STORE", "memory"),
            ("SESSION_DRIVER", "memory"),
            ("MEDIA_DISK", "public"),
        ])
        .with_migrations(test_migrations())
        .with_providers(|providers| {
            providers.add(MediaLibraryServiceProvider);
        })
        .with_config(|config, _| {
            config.section_mut::<MediaConfig>().define::<Product>(
                ModelMedia::new()
                    .collection(Collection::new("images").accepts_mime_types(["image/*"]))
                    .collection(Collection::new("avatar").single_file())
                    .collection(
                        Collection::new("documents")
                            .accepts_mime_types(["text/plain", "application/pdf"])
                            .max_file_size(10),
                    )
                    .conversion(
                        Conversion::new("thumb")
                            .crop(40, 40)
                            .performed_on(["images", "avatar"])
                            .non_queued(),
                    )
                    .conversion(Conversion::new("preview").width(100).performed_on(["images"])),
            );
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.post("/products/{product}/photos", store_photo);
            });
        })
        .refresh_database()
}

pub fn create() -> Application {
    configure().create()
}

#[laravel::input]
#[validate(anyone)]
pub struct PhotoForm {
    #[validate(required)]
    pub photo: UploadedFile,
}

/// `POST /api/products/{product}/photos`: adds the uploaded photo to the product's images.
pub async fn store_photo(Params(id): Params<u64>, Valid(form): Valid<PhotoForm>) -> laravel::Result<Json<Media>> {
    let product = Product::find_or_fail(id).await?;
    let added = media(&product).add(&form.photo).to_collection("images").save().await?;

    Ok(Json(added))
}

pub async fn product() -> laravel::Result<Product> {
    create!(Product { name: "Lamp" }).await
}

/// A PNG of `width` by `height` pixels.
pub fn photo(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    RgbaImage::from_pixel(width, height, Rgba([180, 40, 40, 255]))
        .write_to(&mut bytes, ImageFormat::Png)
        .expect("a PNG encodes");

    bytes.into_inner()
}

/// The width and height of the image `bytes`.
pub fn dimensions(bytes: &[u8]) -> (u32, u32) {
    let image = image::load_from_memory(bytes).expect("the conversion is an image");

    (image.width(), image.height())
}
