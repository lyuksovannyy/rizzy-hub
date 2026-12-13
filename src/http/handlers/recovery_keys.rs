use hub_ops::bundle::generate_recovery_key;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;

use crate::models::RecoveryKey;

/// Makes a new recovery key and shows its secret half once. Only the public half is stored;
/// backups sealed with an earlier key still need that earlier key.
pub async fn store() -> laravel::Result<Redirect> {
    let key = generate_recovery_key();
    create!(RecoveryKey {
        recipient: &key.recipient
    })
    .await?;
    inertia::flash("recoveryKey", key.secret)?;

    Ok(Redirect::back())
}
