//! Files and the terminal of a volume against a stand-in for `podman`: a volume is a folder, and
//! a helper container runs the hub's own script on it with this machine's tools. What only a real
//! engine can show is in `crates/hub-ops/tests/volume_files_podman.rs`.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{Backup, Deployment, Project, Service, User};
use laravel::http::client::Attachment;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PODMAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
{ printf '%s ' "$@" | tr '\n' ' '; echo; } >>"$here/calls"
case "$1 $2" in
    "volume inspect")
        # Podman answers to the start of a name too.
        for found in "$here/volumes/$3"*; do
            [ -d "$found" ] || break
            labels=$(cat "$here/labels/${found##*/}" 2>/dev/null)
            echo "[{\"Name\":\"${found##*/}\",\"Driver\":\"local\",\"Labels\":${labels:-null}}]"
            exit
        done
        echo "Error: no such volume $3" >&2
        exit 125 ;;
    "ps "*)
        case "$*" in
            *label=rizzy.helper=*) echo '[]' ;;
            *) [ ! -e "$here/containers.json" ] || echo 1 ;;
        esac ;;
    "inspect --type")
        [ "$4" = 1 ] && cat "$here/containers.json" && exit
        echo "Error: no such container" >&2
        exit 125 ;;
    "image inspect")
        [ -e "$here/no-image" ] && { echo "Error: image not known" >&2; exit 125; }
        echo "$(printf 'a%.0s' $(seq 64)) linux/amd64" ;;
    "pull "*)
        while [ -e "$here/slow-pull" ]; do sleep 0.05; done
        [ -e "$here/no-registry" ] && { echo "Error: no route to registry" >&2; exit 125; }
        rm -f "$here/no-image" ;;
    "rm --force")
        [ -e "$here/$3" ] && kill -9 "$(cat "$here/$3")"
        rm -f "$here/$3" ;;
    "run "*)
        [ -e "$here/no-image" ] && { echo "Error: image not known" >&2; exit 125; }
        while [ "$1" != -c ]; do
            [ "$1" = --volume ] && volume=${2%%:*}
            [ "$1" = --name ] && name=$2
            shift
        done
        [ -d "$here/volumes/$volume" ] || mkdir "$here/volumes/$volume"
        while [ -e "$here/slow-run" ]; do sleep 0.05; done
        cd "$here/volumes/$volume" || exit 1
        script=$(printf '%s\n' "$2" | sed "s|/volume|$here/volumes/$volume|g; s|/tmp/copy|$here/copy-$name|g")
        shift 2
        echo $$ >"$here/$name"
        exec sh -c "$script" "$@" ;;
esac
"#;

struct Engine {
    dir: PathBuf,
}

impl Engine {
    fn make() -> PathBuf {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("rizzy-volume-engine-{}-{made}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("volumes")).unwrap();
        std::fs::create_dir_all(dir.join("labels")).unwrap();
        std::fs::write(dir.join("podman"), PODMAN).unwrap();
        std::fs::set_permissions(dir.join("podman"), std::fs::Permissions::from_mode(0o755)).unwrap();

        // The scripts compare with what `realpath` says.
        dir.canonicalize().unwrap()
    }

    fn of(app: &Application) -> Self {
        let podman = PathBuf::from(&app.config().section::<Hub>().podman);

        Self {
            dir: podman.parent().unwrap().to_owned(),
        }
    }

    fn volume(&self, name: &str, labels: serde_json::Value) -> PathBuf {
        let volume = self.dir.join("volumes").join(name);
        std::fs::create_dir_all(&volume).unwrap();
        std::fs::write(self.dir.join("labels").join(name), labels.to_string()).unwrap();
        volume
    }

    fn set(&self, flag: &str, on: bool) {
        let flag = self.dir.join(flag);
        let _ = if on {
            std::fs::write(flag, "")
        } else {
            std::fs::remove_file(flag)
        };
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.dir.join("calls")).unwrap_or_default()
    }

    fn helpers_started(&self) -> usize {
        self.calls().lines().filter(|line| line.starts_with("run ")).count()
    }

    fn containers(&self, containers: serde_json::Value) {
        std::fs::write(self.dir.join("containers.json"), containers.to_string()).unwrap();
    }

    /// The process of the shell that is open, once it runs.
    async fn shell(&self) -> String {
        let started = async {
            loop {
                let shell = std::fs::read_dir(&self.dir)
                    .unwrap()
                    .filter_map(Result::ok)
                    .find(|entry| entry.file_name().to_string_lossy().starts_with("rizzy-hub-volume-"));
                let pid = shell.and_then(|shell| std::fs::read_to_string(shell.path()).ok());
                if let Some(pid) = pid.filter(|pid| pid.ends_with('\n')) {
                    return pid.trim().to_owned();
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), started)
            .await
            .expect("a shell starts")
    }

    /// Waits until the newest shell's container was removed by its name.
    async fn shell_removed(&self) {
        let removed = async {
            loop {
                let calls = self.calls();
                let name = calls
                    .lines()
                    .rfind(|line| line.starts_with("run ") && line.contains("--tty"))
                    .and_then(|line| line.split(' ').find(|word| word.starts_with("rizzy-hub-volume-")));
                if name.is_some_and(|name| calls.contains(&format!("rm --force {name} "))) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), removed)
            .await
            .expect("the helper is removed");
    }
}

/// An application whose hub has an engine of its own.
fn app() -> Application {
    app::testing::configure()
        .with_env("HUB_PODMAN", Engine::make().join("podman").to_string_lossy())
        .create()
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn unlocked(app: &Application) -> laravel::Result<TestResponse> {
    create!(User {
        name: "Egor",
        email: "egor@example.test",
        password: "correct-horse"
    })
    .await?;
    let login = app
        .post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await;

    Ok(app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await)
}

async fn wiki() -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        name: "Wiki",
        app_name: "wiki-ab12",
        compose: "services:\n  web:\n    image: alpine\n",
        status: "running",
    })
    .await
}

async fn deploying(service: &Service) -> laravel::Result<Deployment> {
    create!(Deployment {
        service: service,
        action: "deploy",
        status: "running",
        runner: app::support::operations::runner(),
        heartbeat_at: laravel::now().timestamp(),
    })
    .await
}

async fn backing_up(service: &Service) -> laravel::Result<Backup> {
    create!(Backup {
        service: service,
        trigger: "manual",
        status: "running",
        prefix: "wiki",
        runner: app::support::operations::runner(),
        heartbeat_at: laravel::now().timestamp(),
    })
    .await
}

const FILES: &str = "/volumes/local/wiki-data/files";

fn of_wiki() -> serde_json::Value {
    json!({ "rizzy.stack": "wiki-ab12" })
}

fn container(id: &str, name: &str, image: &str, labels: serde_json::Value, volume: &str) -> serde_json::Value {
    json!({
        "Id": id, "Name": name, "Image": id, "State": { "Status": "running" },
        "Config": { "Image": image, "Labels": labels },
        "Mounts": [{ "Type": "volume", "Name": volume, "Destination": "/data", "RW": true }],
    })
}

#[laravel::test(app = app)]
async fn a_folder_lists_what_is_in_it(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let service = wiki().await?;
    let data = engine.volume("wiki-data", of_wiki());
    std::fs::create_dir(data.join("conf"))?;
    std::fs::write(data.join("conf/app.ini"), "port = 1\n")?;
    std::os::unix::fs::symlink("conf", data.join("link"))?;
    let container = |id: &str, name: &str, image: &str, labels| container(id, name, image, labels, "wiki-data");
    engine.containers(json!([
        container("1", "wiki-ab12-web", "docker.io/library/alpine:3", json!({})),
        container("2", "wiki-ab12-db", "docker.io/library/postgres:18", json!({})),
        container(
            "3",
            "rizzy-hub-volume-0123456789abcdef",
            "debian",
            json!({ "rizzy.helper": "wiki-data" })
        ),
    ]));

    let page = app.get(FILES).with_cookies_from(&session).await.assert_inertia();
    page.component("Containers/VolumeFiles")
        .equals("volume", "wiki-data")
        .equals("path", "")
        .missing("listing");
    page.load_deferred_props()
        .await
        .has_count("listing.rows", 2)
        .equals("listing.error", Option::<String>::None)
        .equals("listing.busy", Option::<String>::None)
        .equals("listing.owner.href", format!("/services/{}", service.uuid))
        .has_count("listing.used_by", 2)
        .equals(
            "listing.warnings",
            json!([
                "PostgreSQL runs on this volume. Changing its files now breaks it. Stop it first.",
                "wiki-ab12-web runs on this volume: it may not expect its files to change.",
            ]),
        );

    app.get(format!("{FILES}?path=link"))
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .has_count("listing.rows", 1)
        .equals("listing.rows.0.name", "app.ini")
        .equals("listing.rows.0.kind", "file")
        .equals("listing.rows.0.size", 9);
    app.get("/volumes/local/wiki-data/terminal")
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .component("Containers/VolumeTerminal")
        .load_deferred_props()
        .await
        .has_count("warnings", 2);

    Ok(())
}

#[laravel::test(app = app)]
async fn a_text_is_saved_unless_the_file_changed_meanwhile(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let data = engine.volume("wiki-data", json!(null));
    let file = data.join("app.ini");
    std::fs::write(&file, "port = 1\n")?;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640))?;
    let open = async |path: &str| {
        let answer = app
            .get(format!("{FILES}/content?path={path}"))
            .with_cookies_from(&session)
            .await;
        serde_json::from_str::<serde_json::Value>(&answer.text()).unwrap()
    };
    let save = async |content: &str, checksum: &serde_json::Value| {
        app.put(format!("{FILES}/content"))
            .with_cookies_from(&session)
            .from(FILES)
            .json(json!({ "path": "app.ini", "content": content, "checksum": checksum }))
            .await
    };

    let opened = open("app.ini").await;
    assert_eq!(opened["content"], "port = 1\n");
    // To the byte: white space at both ends and foreign line breaks stay.
    let text = "\n  порт = 2\r\n\n ";
    save(text, &opened["checksum"]).await;
    assert_eq!(std::fs::read_to_string(&file)?, text);
    assert_eq!(std::fs::metadata(&file)?.permissions().mode() & 0o777, 0o640);

    let refused = save("mine", &opened["checksum"]).await;
    refused.assert_unprocessable();
    assert!(
        refused.text().contains("changed since you opened it"),
        "{}",
        refused.text()
    );
    assert_eq!(std::fs::read_to_string(&file)?, text);
    assert_eq!(std::fs::read_dir(&data)?.count(), 1, "nothing stays beside it");

    save("", &open("app.ini").await["checksum"]).await;
    assert_eq!(std::fs::read_to_string(&file)?, "");

    std::fs::write(data.join("photo"), [0x89, b'P', 0, 1])?;
    std::fs::write(data.join("log"), vec![b'x'; 1024 * 1024 + 1])?;
    for (path, reason) in [
        ("photo", "not a text file"),
        ("log", "larger than 1 MB"),
        ("gone", "not there"),
    ] {
        let answer = open(path).await;
        assert!(answer["error"].as_str().unwrap().contains(reason), "{answer}");
        assert_eq!(answer["content"], json!(null));
    }

    Ok(())
}

#[laravel::test(app = app)]
async fn files_are_made_uploaded_renamed_downloaded_and_deleted(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let data = engine.volume("wiki-data", json!(null));
    let make = async |kind: &str, path: &str, name: &str| {
        app.post(FILES)
            .with_cookies_from(&session)
            .from(FILES)
            .form([("kind", kind), ("path", path), ("file_name", name)])
            .await
    };

    make("folder", "", "conf").await.assert_redirect_to(FILES);
    make("file", "conf", "empty").await.assert_redirect_to(FILES);
    make("folder", "", "conf").await.assert_invalid(&["file_name"]);
    make("folder", "", "a/b").await.assert_invalid(&["file_name"]);
    make("folder", "", "").await.assert_invalid(&["file_name"]);
    assert_eq!(std::fs::metadata(data.join("conf/empty"))?.len(), 0);

    let upload = async |replace: &str, bytes: &[u8]| {
        app.post(FILES)
            .with_cookies_from(&session)
            .from(FILES)
            .form([("kind", "upload"), ("path", "conf"), ("replace", replace)])
            .attach("files[]", Attachment::from_data(bytes.to_vec(), "photo.bin"))
            .attach("files[]", Attachment::from_data(b"two".to_vec(), "Second file"))
            .await
    };
    upload("0", &[0, 255, 10, 13]).await.assert_redirect_to(FILES);
    assert_eq!(std::fs::read(data.join("conf/photo.bin"))?, [0, 255, 10, 13]);
    assert_eq!(std::fs::read(data.join("conf/Second file"))?, b"two");
    upload("0", b"new").await.assert_invalid(&["files"]);
    assert_eq!(std::fs::read(data.join("conf/photo.bin"))?, [0, 255, 10, 13]);
    upload("1", b"new").await.assert_redirect_to(FILES);
    assert_eq!(std::fs::read(data.join("conf/photo.bin"))?, b"new");

    let download = app
        .get(format!("{FILES}/download?path=conf/photo.bin"))
        .with_cookies_from(&session)
        .await;
    download.assert_ok();
    download.assert_download("photo.bin");
    assert_eq!(download.headers()["content-length"], "3");
    assert_eq!(download.text(), "new");
    let folder = app
        .get(format!("{FILES}/download?path=conf"))
        .with_cookies_from(&session)
        .await;
    folder.assert_ok();
    folder.assert_download("conf.tar");
    assert!(folder.text().contains("conf/Second file"));

    let rename = async |path: &str, name: &str| {
        app.put(FILES)
            .with_cookies_from(&session)
            .from(FILES)
            .form([("path", path), ("file_name", name)])
            .await
    };
    rename("conf/photo.bin", "empty").await.assert_invalid(&["file_name"]);
    rename("conf/photo.bin", "../photo")
        .await
        .assert_invalid(&["file_name"]);
    // Nobody sees the space, so it is said instead of dropped.
    rename("conf/photo.bin", "photo ").await.assert_invalid(&["file_name"]);
    make("file", "", " x").await.assert_invalid(&["file_name"]);
    rename("conf/photo.bin", "-rf").await.assert_redirect_to(FILES);
    assert!(data.join("conf/-rf").exists());

    // A space at the end of a name is part of it.
    std::fs::write(data.join("a"), "")?;
    std::fs::write(data.join("a "), "")?;
    let delete = async |path: &str, everything: &str| {
        app.delete(FILES)
            .with_cookies_from(&session)
            .from(FILES)
            .form([("path", path), ("everything", everything)])
            .await
            .assert_redirect_to(FILES);
    };
    delete("a ", "0").await;
    assert!(data.join("a").exists() && !data.join("a ").exists());
    delete("conf", "0").await;
    assert!(data.join("conf").exists(), "it isn't empty");
    delete("conf", "1").await;
    assert!(!data.join("conf").exists());

    Ok(())
}

#[laravel::test(app = app)]
async fn no_path_leads_out_and_no_volume_is_made(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let data = engine.volume("wiki-data", json!(null));
    engine.volume("rizzy-hub-storage", json!(null));
    engine.volume("moved", json!({ "PODMAN_SYSTEMD_UNIT": "rizzy-mariadb.service" }));
    let outside = engine.dir.join("secret");
    std::fs::write(&outside, "s3cret")?;
    std::os::unix::fs::symlink(&outside, data.join("way-out"))?;
    std::os::unix::fs::symlink(&engine.dir, data.join("folder-out"))?;

    for path in [
        "way-out",
        "../../secret",
        "folder-out/secret",
        "%2Fetc%2Fpasswd",
        "a%00b",
        "x/../../../secret",
    ] {
        let answer = app
            .get(format!("{FILES}/content?path={path}"))
            .with_cookies_from(&session)
            .await
            .text();
        assert!(!answer.contains("s3cret"), "{path}: {answer}");
        let download = app
            .get(format!("{FILES}/download?path={path}"))
            .with_cookies_from(&session)
            .from(FILES)
            .await;
        assert!(!download.text().contains("s3cret"), "{path}");
        app.delete(FILES)
            .with_cookies_from(&session)
            .from(FILES)
            .form([("path", path.replace("%2F", "/").as_str()), ("everything", "1")])
            .await;
        assert!(outside.exists(), "{path}");
    }
    assert!(
        !data.join("way-out").is_symlink(),
        "a link is deleted, not what it leads to"
    );

    // Mistyped, or only the start of a name.
    for name in ["wiki-dat", "nothing"] {
        let path = format!("/volumes/local/{name}/files");
        app.get(&path)
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .load_deferred_props()
            .await
            .equals("listing.closed", format!("There is no volume {name} on This machine."));
        app.get(format!("{path}/download"))
            .with_cookies_from(&session)
            .await
            .assert_not_found();
        app.post(&path)
            .with_cookies_from(&session)
            .form([("kind", "folder"), ("file_name", "x")])
            .await
            .assert_not_found();
        assert!(!engine.dir.join("volumes").join(name).exists());
    }

    // The hub's own: not even to be read, by whatever name.
    let before = engine.helpers_started();
    for name in ["rizzy-hub-storage", "moved"] {
        let path = format!("/volumes/local/{name}/files");
        app.get(&path)
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .load_deferred_props()
            .await
            .has("listing.closed")
            .has_count("listing.rows", 0);
        for asked in [format!("{path}/content?path=x"), format!("{path}/download?path=x")] {
            app.get(asked).with_cookies_from(&session).await.assert_forbidden();
        }
        app.post(&path)
            .with_cookies_from(&session)
            .form([("kind", "folder"), ("file_name", "x")])
            .await
            .assert_forbidden();
    }
    assert_eq!(engine.helpers_started(), before);

    Ok(())
}

#[laravel::test(app = app)]
async fn files_are_only_read_while_the_hub_works_on_them(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let service = wiki().await?;
    let data = engine.volume("wiki-data", of_wiki());
    std::fs::write(data.join("app.ini"), "port = 1\n")?;
    let backup = backing_up(&service).await?;

    app.get(FILES)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .has_count("listing.rows", 1)
        .equals("listing.busy", "The hub is backing up Wiki. Try again when it is done.");
    let refused = app
        .put(format!("{FILES}/content"))
        .with_cookies_from(&session)
        .json(json!({ "path": "app.ini", "content": "x", "checksum": "0".repeat(64) }))
        .await;
    assert!(
        refused.text().contains("Not saved. The hub is backing up Wiki."),
        "{}",
        refused.text()
    );
    app.post(FILES)
        .with_cookies_from(&session)
        .form([("kind", "folder"), ("file_name", "x")])
        .await
        .assert_invalid(&["file_name"]);
    app.delete(FILES)
        .with_cookies_from(&session)
        .form([("path", "app.ini")])
        .await;
    assert_eq!(std::fs::read_to_string(data.join("app.ini"))?, "port = 1\n");
    assert_eq!(std::fs::read_dir(&data)?.count(), 1);
    backup.delete().await?;

    // One that begins while an upload is on its way ends the upload.
    engine.set("slow-run", true);
    let before = engine.helpers_started();
    let upload = async {
        app.post(FILES)
            .with_cookies_from(&session)
            .form([("kind", "upload")])
            .attach("files[]", Attachment::from_data(b"late".to_vec(), "late"))
            .await
    };
    let deploy = async {
        while engine.helpers_started() == before {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        deploying(&service).await
    };
    let (upload, deployment) = tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(upload, deploy) })
        .await
        .expect("the upload ends");
    deployment?;
    upload.assert_invalid(&["files"]);
    engine.set("slow-run", false);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!data.join("late").exists());

    Ok(())
}

/// An external or unnamed volume carries no label of the service.
#[laravel::test(app = app)]
async fn a_volume_without_labels_waits_for_the_services_that_use_it(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let service = wiki().await?;
    let shared = engine.volume("shared", json!(null));
    engine.containers(json!([
        container("1", "other", "docker.io/library/alpine:3", json!({}), "shared"),
        container("2", "wiki-ab12-web", "docker.io/library/alpine:3", of_wiki(), "shared"),
    ]));
    let files = "/volumes/local/shared/files";
    let make = async |name: &str| {
        app.post(files)
            .with_cookies_from(&session)
            .from(files)
            .form([("kind", "folder"), ("file_name", name)])
            .await
    };

    make("before").await.assert_redirect_to(files);
    let mut socket = open_terminal(&app, &session, "shared").await?;
    let shell = engine.shell().await;
    let deployment = deploying(&service).await?;
    std::process::Command::new("kill").args(["-9", &shell]).status()?;
    read_until(&mut socket, "The hub is deploying Wiki, so this terminal was closed.").await;
    engine.shell_removed().await;

    make("during").await.assert_invalid(&["file_name"]);
    assert!(!shared.join("during").exists());
    app.get(files)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .has_count("listing.rows", 1)
        .equals("listing.busy", "The hub is deploying Wiki. Try again when it is done.");
    let mut socket = open_terminal(&app, &session, "shared").await?;
    read_until(
        &mut socket,
        "The hub is deploying Wiki. Open the terminal when it is done.",
    )
    .await;
    deployment.delete().await?;

    // One that begins while an upload is on its way ends the upload here too.
    engine.set("slow-run", true);
    let before = engine.helpers_started();
    let upload = async {
        app.post(files)
            .with_cookies_from(&session)
            .form([("kind", "upload")])
            .attach("files[]", Attachment::from_data(b"late".to_vec(), "late"))
            .await
    };
    let deploy = async {
        while engine.helpers_started() == before {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        deploying(&service).await
    };
    let (upload, deployment) = tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(upload, deploy) })
        .await
        .expect("the upload ends");
    deployment?;
    upload.assert_invalid(&["files"]);

    Ok(())
}

#[laravel::test(app = app)]
async fn a_link_out_of_the_volume_is_not_taken_for_a_file(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let data = engine.volume("wiki-data", json!(null));
    std::fs::write(data.join("app.ini"), "")?;
    for (link, target) in [
        ("a\nway out", "/etc/passwd"),
        ("etc", "/etc"),
        ("here", "app.ini"),
        ("gone", "nothing"),
    ] {
        std::os::unix::fs::symlink(target, data.join(link))?;
    }

    let page = app
        .get(FILES)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await;
    let mut links: Vec<(String, bool, serde_json::Value)> = page.page().props["listing"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "link")
        .map(|row| {
            (
                row["name"].as_str().unwrap().to_owned(),
                row["outside"] == json!(true),
                row["leads_to"].clone(),
            )
        })
        .collect();
    links.sort_by(|one, other| one.0.cmp(&other.0));
    assert_eq!(
        links,
        [
            ("a\nway out".to_owned(), true, json!(null)),
            ("etc".to_owned(), true, json!(null)),
            ("gone".to_owned(), false, json!(null)),
            ("here".to_owned(), false, json!("file")),
        ]
    );

    Ok(())
}

#[laravel::test(app = app)]
async fn a_machine_without_the_helper_image_fetches_it(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    engine.volume("wiki-data", json!(null));
    engine.set("no-image", true);
    engine.set("slow-pull", true);
    let look = async || {
        let page = app
            .get(FILES)
            .with_cookies_from(&session)
            .await
            .assert_inertia()
            .load_deferred_props()
            .await;
        page.page().props["listing"].clone()
    };
    let settled = async || loop {
        let listing = look().await;
        if listing["fetching"] == json!(false) {
            return listing;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };

    assert_eq!(look().await["fetching"], json!(true));
    assert_eq!(look().await["fetching"], json!(true));
    engine.set("no-registry", true);
    engine.set("slow-pull", false);
    let error = settled().await["error"].as_str().unwrap_or_default().to_owned();
    assert!(error.contains("could not be put on This machine"), "{error}");
    assert!(error.contains("no route to registry"), "{error}");
    assert_eq!(engine.calls().matches("pull --quiet").count(), 1);

    // Asked again, it tries again.
    engine.set("no-registry", false);
    assert_eq!(settled().await["error"], json!(null));

    Ok(())
}

/// Opens the volume's terminal over a real connection.
async fn open_terminal(app: &Application, session: &TestResponse, volume: &str) -> laravel::Result<TcpStream> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let host = listener.local_addr()?.to_string();
    let router = app.clone().into_router();
    tokio::spawn(async move { axum::serve(listener, router).await });
    let cookies: Vec<&str> = session
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|cookie| cookie.to_str().ok()?.split(';').next())
        .collect();

    let mut socket = TcpStream::connect(&host).await?;
    socket
        .write_all(
            format!(
                "GET /volumes/local/{volume}/terminal/socket HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
                 Cookie: {}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
                 Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
                cookies.join("; ")
            )
            .as_bytes(),
        )
        .await?;

    Ok(socket)
}

async fn read_until(socket: &mut TcpStream, words: &str) {
    let mut said = Vec::new();
    let mut chunk = [0; 4096];
    let read = async {
        while !String::from_utf8_lossy(&said).contains(words) {
            let read = socket.read(&mut chunk).await.unwrap();
            assert!(read > 0, "closed after: {}", String::from_utf8_lossy(&said));
            said.extend_from_slice(&chunk[..read]);
        }
    };
    tokio::time::timeout(Duration::from_secs(20), read)
        .await
        .unwrap_or_else(|_| panic!("never said {words}"));
}

#[laravel::test(app = app)]
async fn a_terminal_makes_way_for_the_hub_and_says_why(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let service = wiki().await?;
    engine.volume("wiki-data", of_wiki());
    engine.volume("rizzy-hub-storage", json!(null));

    let mut socket = open_terminal(&app, &session, "wiki-data").await?;
    engine.shell().await;
    let backup = backing_up(&service).await?;
    read_until(&mut socket, "The hub is backing up Wiki, so this terminal was closed.").await;
    engine.shell_removed().await;

    // While that goes on none is opened.
    let before = engine.helpers_started();
    for (volume, reason) in [
        (
            "wiki-data",
            "The hub is backing up Wiki. Open the terminal when it is done.",
        ),
        ("rizzy-hub-storage", "Rizzy Hub keeps its data in this volume"),
        ("mistyped", "There is no volume mistyped on This machine."),
    ] {
        let mut socket = open_terminal(&app, &session, volume).await?;
        read_until(&mut socket, reason).await;
    }
    assert_eq!(engine.helpers_started(), before);
    assert!(!engine.dir.join("volumes/mistyped").exists());
    backup.delete().await?;

    // Its container can go before the hub's own look at what goes on.
    let mut socket = open_terminal(&app, &session, "wiki-data").await?;
    let shell = engine.shell().await;
    deploying(&service).await?;
    std::process::Command::new("kill").args(["-9", &shell]).status()?;
    read_until(&mut socket, "The hub is deploying Wiki, so this terminal was closed.").await;

    Ok(())
}

#[laravel::test(app = app)]
async fn a_terminal_ends_with_its_connection_and_with_the_unlock(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    engine.volume("wiki-data", json!(null));

    let socket = open_terminal(&app, &session, "wiki-data").await?;
    engine.shell().await;
    drop(socket);
    engine.shell_removed().await;

    let mut socket = open_terminal(&app, &session, "wiki-data").await?;
    engine.shell().await;
    app.delete("/unlock").with_cookies_from(&session).await;
    read_until(&mut socket, "Locked. Unlock again to reconnect.").await;
    engine.shell_removed().await;

    Ok(())
}

#[laravel::test(app = app)]
async fn a_text_that_was_not_sent_empties_no_file(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let file = engine.volume("wiki-data", json!(null)).join("app.ini");
    std::fs::write(&file, "port = 1\n")?;
    let content = format!("{FILES}/content");
    let shown: serde_json::Value = app
        .get(format!("{content}?path=app.ini"))
        .with_cookies_from(&session)
        .await
        .json();
    let put = async |form: serde_json::Value| app.put(&content).with_cookies_from(&session).json(form).await;

    put(json!({ "path": "app.ini", "checksum": shown["checksum"] }))
        .await
        .assert_invalid(&["content"]);
    assert_eq!(std::fs::read_to_string(&file)?, "port = 1\n");
    put(json!({ "path": "app.ini", "checksum": shown["checksum"], "content": "" }))
        .await
        .assert_redirect();
    assert_eq!(std::fs::read_to_string(&file)?, "");

    Ok(())
}

/// A helper that starts then would hold a volume the hub is replacing, or make a deleted one again.
#[laravel::test(app = app)]
async fn a_terminal_that_waited_for_its_image_looks_again(app: Application) -> laravel::Result<()> {
    let engine = Engine::of(&app);
    let session = unlocked(&app).await?;
    let service = wiki().await?;
    let volume = engine.volume("wiki-data", of_wiki());
    let open = async || {
        engine.set("no-image", true);
        engine.set("slow-pull", true);
        let mut socket = open_terminal(&app, &session, "wiki-data").await?;
        read_until(&mut socket, "Fetching the helper image").await;
        Ok::<_, laravel::Error>(socket)
    };

    // It is told at once, though the image may take minutes...
    let mut socket = open().await?;
    let backup = backing_up(&service).await?;
    read_until(&mut socket, "The hub is backing up Wiki, so this terminal was closed.").await;
    engine.set("slow-pull", false);
    backup.delete().await?;

    // ...and asked once more when the image is there before the next look.
    let mut socket = open().await?;
    let backup = backing_up(&service).await?;
    engine.set("slow-pull", false);
    read_until(&mut socket, "The hub is backing up Wiki, so this terminal was closed.").await;
    backup.delete().await?;

    let mut socket = open().await?;
    std::fs::remove_dir_all(&volume)?;
    engine.set("slow-pull", false);
    read_until(&mut socket, "There is no volume wiki-data").await;
    assert_eq!(engine.helpers_started(), 0);
    assert!(!volume.exists());

    Ok(())
}
