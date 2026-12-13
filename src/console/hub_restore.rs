use std::path::PathBuf;

use laravel::config::Section;
use laravel::console::{Console, command};

use crate::config::hub::Hub;
use crate::support::hub_backups::{self, Source};

/// Restore the hub from its own backup, on a fresh machine, before the hub first starts.
///
/// Downloads the newest bundle (or `--object`) from the bucket, opens it with the recovery key,
/// and puts back the data directory, the database and the APP_KEY.
#[command("hub:restore")]
#[allow(clippy::too_many_arguments)]
pub async fn restore_hub(
    /// The S3 endpoint, such as `https://s3.example.com` or `http://10.213.7.2:3900`.
    #[arg(long)]
    endpoint: String,
    /// The bucket the hub backed up to.
    #[arg(long)]
    bucket: String,
    #[arg(long, default_value = "us-east-1")] region: String,
    #[arg(long)] access_key: String,
    /// The secret key; asked for when left out.
    #[arg(long)]
    secret_key: Option<String>,
    /// Use virtual-host style URLs instead of path style (AWS); Garage and MinIO want path style.
    #[arg(long)]
    virtual_host: bool,
    /// A file holding the recovery key (`AGE-SECRET-KEY-1…`); asked for when left out.
    #[arg(long)]
    recovery_key_file: Option<PathBuf>,
    /// Restore this object instead of the newest bundle.
    #[arg(long)]
    object: Option<String>,
    /// Write the restored APP_KEY into this env file instead of printing it.
    #[arg(long)]
    env_file: Option<PathBuf>,
    hub: Section<Hub>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let secret_key = match secret_key {
        Some(key) => key,
        None => console.password("S3 secret key").required(true).await?,
    };
    let recovery_key = match recovery_key_file {
        Some(path) => tokio::fs::read_to_string(path).await?,
        None => {
            console
                .password("Recovery key (AGE-SECRET-KEY-1…)")
                .required(true)
                .await?
        }
    };
    let source = Source {
        endpoint,
        bucket,
        region,
        access_key,
        secret_key,
        path_style: !virtual_host,
    };

    let workdir = hub.data_dir().join("restores").join("hub");
    let _ = tokio::fs::remove_dir_all(&workdir).await;
    console.step("Downloading and opening the backup…");
    let manifest = match hub_backups::download_and_open(&source, object.as_deref(), &recovery_key, &workdir).await {
        Ok(manifest) => manifest,
        Err(error) => {
            console.error(error);
            return Ok(1);
        }
    };
    let opened = workdir.join("opened");
    console.info(format!(
        "Backup from {} ({} database).",
        manifest.created_at, manifest.database
    ));

    let outcome = async {
        let files = hub_backups::restore_data_dir(&opened, &hub.data_dir())?;
        console.info(format!("Restored {files} files into {}.", hub.data_dir().display()));

        console.step("Loading the database…");
        hub_backups::restore_database(&manifest, &opened, &hub).await?;
        hub_backups::fail_interrupted(0).await.map_err(|e| e.to_string())?;

        hub_backups::app_key(&opened)
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&workdir).await;

    let app_key = match outcome {
        Ok(key) => key,
        Err(error) => {
            console.error(error);
            return Ok(1);
        }
    };
    if laravel::config().app.key.as_deref() == Some(app_key.as_str()) {
        console.success("Restored. APP_KEY already matches; start the hub.");
    } else if let Some(env_file) = env_file {
        hub_backups::write_app_key(&env_file, &app_key).map_err(laravel::Error::msg)?;
        console.success(format!(
            "Restored. APP_KEY written to {}; start the hub.",
            env_file.display()
        ));
    } else {
        console.warn("Restored, but this machine's APP_KEY differs. Set this line in the hub's env file before starting it, or stored secrets can't be decrypted:");
        console.line(format!("APP_KEY={app_key}"));
    }

    Ok(0)
}
