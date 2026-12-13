use laravel::prelude::*;

use crate::models::S3Destination;

/// A text file with everything besides the recovery key that restoring the hub takes: each
/// destination's bucket and keys, and the command to run.
pub async fn show() -> laravel::Result<Response> {
    let mut sheet = format!(
        "Rizzy Hub restore sheet, made {}\n\
         Keep it with the recovery key, somewhere other than this machine. It holds S3 secret keys.\n\
         Download it again whenever you change S3 destinations.\n",
        laravel::now().format("%Y-%m-%d %H:%M UTC")
    );

    for destination in S3Destination::by_priority().await? {
        let style = if destination.path_style { "" } else { " --virtual-host" };
        sheet.push_str(&format!(
            "\n{name}\n  endpoint:   {endpoint}\n  bucket:     {bucket}\n  region:     {region}\n  access key: {access}\n  secret key: {secret}\n\n  \
             rizzy-hub hub:restore --endpoint {endpoint} --bucket {bucket} --region {region} --access-key {access}{style} \
             --recovery-key-file recovery-key.txt --env-file hub.env\n",
            name = destination.name,
            endpoint = destination.endpoint,
            bucket = destination.bucket,
            region = destination.region,
            access = destination.access_key,
            secret = destination.secret_key.as_str(),
        ));
    }

    Ok(sheet
        .with_header("content-type", "text/plain; charset=utf-8")
        .with_header(
            "content-disposition",
            "attachment; filename=\"rizzy-hub-restore-sheet.txt\"",
        )
        .with_header("cache-control", "no-store")
        .into_response())
}
