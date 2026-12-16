use laravel::db::Transaction;

use crate::{KeyType, MediaConfig};

/// Creates the `media` table, with a `model_id` column of the type `MEDIA_KEY_TYPE` names.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    let key_type = laravel::config().section::<MediaConfig>().key_type;

    tx.schema()
        .create("media", |table| {
            table.id();
            table.uuid("uuid").unique();
            table.string("model_type");
            match key_type {
                KeyType::Int => {
                    table.big_integer("model_id").unsigned();
                }
                KeyType::Uuid => {
                    table.uuid("model_id");
                }
                KeyType::String => {
                    table.string("model_id");
                }
            }
            table.string("collection_name");
            table.string("name");
            table.string("file_name");
            table.string("mime_type");
            table.string("disk");
            table.string("conversions_disk");
            table.big_integer("size").unsigned();
            table.json("manipulations");
            table.json("custom_properties");
            table.json("generated_conversions");
            table.integer("order_column").unsigned().nullable().index();
            table.timestamps();

            table.index(["model_type", "model_id"]);
        })
        .await
}
