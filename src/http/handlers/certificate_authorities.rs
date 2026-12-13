use laravel::prelude::*;

use crate::support::certificates;

/// The hub's authority, to install once on each device so WireGuard-only and LAN names open
/// without warnings. Its name constraints keep it from vouching for any real domain.
pub async fn show() -> laravel::Result<Response> {
    let authority = certificates::authority().await?;

    Ok(authority
        .cert_pem
        .with_header("content-type", "application/x-x509-ca-cert")
        .with_header(
            "content-disposition",
            "attachment; filename=\"rizzy-hub-authority.crt\"",
        )
        .into_response())
}
