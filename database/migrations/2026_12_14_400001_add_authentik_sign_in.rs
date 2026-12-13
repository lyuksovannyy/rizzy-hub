use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // The Authentik service an app signs in through (Grafana, Forgejo), or that guards a
    // domain through its outpost. Both point at an Authentik install, itself a service.
    tx.schema()
        .alter("services", |table| {
            table.foreign_id("authentik_id").nullable().references("services").null_on_delete();
        })
        .await?;

    tx.schema()
        .alter("service_domains", |table| {
            table.foreign_id("authentik_id").nullable().references("services").null_on_delete();
        })
        .await
}
