//! Attach files to any model of a [Laravel Rust](https://laravel.com/rust) application, in the
//! manner of [spatie/laravel-medialibrary](https://github.com/spatie/laravel-medialibrary).
//!
//! Files live on the application's storage disks, and a `media` table records which model, and
//! which collection of that model, each file belongs to. Image files may have conversions, such
//! as thumbnails, generated on the queue.
//!
//! ```no_run
//! use crenspire_medialibrary::media;
//! use laravel::http::UploadedFile;
//! use laravel::prelude::*;
//! # use laravel::model::model;
//! # #[model] pub struct Product { pub id: i64 }
//!
//! #[laravel::input]
//! #[validate(anyone)]
//! pub struct StorePhoto {
//!     #[validate(required, image, max_kilobytes(10240))]
//!     photo: UploadedFile,
//! }
//!
//! pub async fn store(Params(id): Params<i64>, Valid(form): Valid<StorePhoto>) -> laravel::Result<Redirect> {
//!     let product = Product::find_or_fail(id).await?;
//!
//!     media(&product).add(form.photo).to_collection("images").save().await?;
//!
//!     Ok(Redirect::back())
//! }
//! ```
//!
//! Install it by registering [`MediaLibraryServiceProvider`] in `src/app.rs`, which also adds the
//! migration that creates the `media` table. The `README` lists the environment variables, which
//! [`MediaConfig`] reads.
//!
//! This crate targets Laravel Rust 0.4, which is in beta, and may break with a framework release.

mod adder;
mod commands;
mod config;
mod conversions;
mod definitions;
mod delete;
mod error;
mod media;
mod paths;
mod source;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

pub use crate::adder::{DEFAULT_COLLECTION, MediaOf, PendingMedia, media};
pub use crate::config::{KeyType, MediaConfig, UnknownKeyType};
pub use crate::conversions::PerformConversions;
pub use crate::definitions::{Collection, Conversion, Fit, Format, ModelMedia};
pub use crate::delete::delete;
pub use crate::error::MediaError;
pub use crate::media::{Media, ModelId};
pub use crate::source::Source;

laravel::db::migrations!(fn migrations = "database/migrations");

/// Installs the media library: its [`MediaConfig`], the `media` table's migration, the
/// [`PerformConversions`] job, and the `medialibrary:regenerate` and `medialibrary:clean`
/// commands.
///
/// ```no_run
/// use crenspire_medialibrary::MediaLibraryServiceProvider;
///
/// laravel::Application::configure().with_providers(|providers| {
///     providers.add(MediaLibraryServiceProvider);
/// });
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct MediaLibraryServiceProvider;

impl ServiceProvider for MediaLibraryServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        app.discover(env!("CARGO_CRATE_NAME"));
    }

    /// Refuses to start when a setting is invalid, such as a disk that isn't configured.
    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config();
        config
            .section::<MediaConfig>()
            .check(&config.filesystems)
            .map_err(|problems| laravel::abort_with(500, problems.join("\n")))
    }
}
