use laravel::db::AnyTransaction;

/// Creates one durable character row per authenticated user.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("realm_characters", |table| {
            table.big_integer("user_id").primary();
            table.double("x");
            table.double("y");
            table.json("skills");
            table.json("inventory");
            table.timestamp("updated_at");
        })
        .await
}
