use laravel::db::{self, Transaction, col, values};
use laravel::str;

/// Whether the hub's own setup made and proved an Authentik's admin. Installs from before this
/// table hold no such proof, so they start as incomplete. Every step can run twice: MariaDB
/// commits each DDL statement on its own.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("authentik_setups").await? {
        tx.schema()
            .create("authentik_setups", |table| {
                table.id();
                table.uuid("uuid").unique();
                table.foreign_id("service_id").unique().constrained().cascade_on_delete();
                // One run of the setup; a run that was given up can't write over a later one.
                table.uuid("attempt");
                table.string("state");
                // Marks the admin the hub made inside Authentik; kept when a setup is finished later.
                table.string("nonce");
                // Encrypted, and only there until the admin is proven or the attempt fails.
                table.text("pending_admin").nullable();
                table.string("admin_uuid").nullable();
                table.string("admin_username").nullable();
                table.timestamp("verified_at").nullable();
                table.text("failure").nullable();
                table.string("runner").nullable();
                table.timestamp("heartbeat_at").nullable();
                table.timestamps();
            })
            .await?;
    }

    let known: Vec<u64> = db::table("authentik_setups").pluck("service_id").await?;
    let installs: Vec<u64> = db::table("services")
        .filter(col("compose").contains("goauthentik/server"))
        .pluck("id")
        .await?;
    let now = laravel::time::Timestamp::now();
    for service_id in installs.into_iter().filter(|id| !known.contains(id)) {
        db::table("authentik_setups")
            .insert(values! {
                uuid: str::uuid7(),
                service_id: service_id,
                attempt: str::uuid7(),
                state: "incomplete",
                nonce: str::random(40),
                failure: "It was installed before the hub made and checked the admin account during setup.",
                created_at: now,
                updated_at: now,
            })
            .await?;
    }

    Ok(())
}
