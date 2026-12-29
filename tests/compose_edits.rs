//! Changing one thing in a Compose file for the editor: the hub writes the text, and stores nothing.

use app::models::{GitProvider, Project, Proxy, Server, Service};
use app::support::catalog;
use hub_ops::compose_edit;
use hub_ops::compose_ports::fill_ports;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

mod wiki;

use wiki::{Wiki, unlocked};

const COMPOSE: &str = "# mine\nservices:\n  web:\n    image: docker.io/library/nginx:1.27 # stable\n    ports: ['8080:80']\n    volumes:\n      - site:/srv\n  worker:\n    image: x:${TAG}\nvolumes:\n  site:\n";

async fn service(compose: &str) -> laravel::Result<Service> {
    let project = create!(Project { name: "Lab" }).await?;

    create!(Service {
        project: &project,
        name: "Blog",
        app_name: "blog-abc123",
        compose,
        env: Some("TAG=3\n"),
    })
    .await
}

async fn edit(app: &Application, session: &TestResponse, service: &Service, body: Value) -> Value {
    app.post(format!("/services/{}/compose-edits", service.uuid))
        .with_cookies_from(session)
        .json(body)
        .await
        .assert_ok()
        .json()
}

/// The error of an answer that must have left the texts alone.
fn refusal(answer: &Value) -> &str {
    assert_eq!(answer["compose"], COMPOSE);
    assert_eq!(answer["note"], Value::Null);
    answer["error"].as_str().expect("a refusal")
}

#[laravel::test]
async fn details_change_labels_and_version_and_store_nothing(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service(COMPOSE).await?;

    let answer = edit(
        &app,
        &session,
        &service,
        json!({
            "change": "details", "service": "web", "compose": COMPOSE, "env": "TAG=3\n",
            "display_name": " Front page ", "icon": "brand:nginx", "version": "1.28.1", "update": "patch",
        }),
    )
    .await;

    assert_eq!(answer["error"], Value::Null);
    assert_eq!(
        answer["compose"],
        COMPOSE.replace("1.27 #", "1.28.1 #").replace(
            "      - site:/srv\n",
            "      - site:/srv\n    labels:\n      rizzy.name: \"Front page\"\n      rizzy.icon: \"brand:nginx\"\n      rizzy.update: \"patch\"\n"
        )
    );
    let web = &answer["blocks"][0];
    assert_eq!(web["display"], json!({ "name": "Front page", "icon": "brand:nginx" }));
    assert_eq!((&web["version"], &web["update"]), (&json!("1.28.1"), &json!("patch")));
    assert_eq!(web["check"], "missing");
    let example = web["check_example"].as_str().expect("an example");
    assert!(
        example.starts_with("  healthcheck:\n") && example.contains("http://127.0.0.1:80/"),
        "{example}"
    );
    assert_eq!(answer["blocks"][1]["version"], "3");
    assert_eq!(
        answer["blocks"][1]["version_reason"],
        "The version comes from the variable TAG."
    );
    assert_eq!(Service::find_or_fail(service.id).await?.compose, COMPOSE);

    // Sent empty they go, left out they stay.
    let edited = answer["compose"].as_str().unwrap();
    let cleared = edit(
        &app,
        &session,
        &service,
        json!({ "change": "details", "service": "web", "compose": edited, "display_name": "", "icon": null }),
    )
    .await;
    let compose = cleared["compose"].as_str().unwrap();
    assert!(!compose.contains("rizzy.name") && !compose.contains("rizzy.icon"));
    assert!(compose.contains("rizzy.update: \"patch\"") && compose.contains("nginx:1.28.1 # stable"));

    for (field, value, reason) in [
        ("icon", "container:../x", "Write repo:path in the repository"),
        ("version", "1 2", "`1 2` is not a version."),
        ("service", "nope", "The file has no service `nope`."),
    ] {
        let mut body = json!({ "change": "details", "service": "web", "compose": COMPOSE });
        body[field] = value.into();
        let answer = edit(&app, &session, &service, body).await;
        assert!(refusal(&answer).starts_with(reason), "{answer}");
    }

    let longest = "1".repeat(128);
    let body = json!({ "change": "details", "service": "web", "compose": COMPOSE, "version": longest });
    let answer = edit(&app, &session, &service, body).await;
    assert_eq!(answer["blocks"][0]["version"], longest);

    let homepage = "services:\n  web:\n    image: x\n    labels:\n      homepage.name: Old\n";
    let answer = edit(
        &app,
        &session,
        &service,
        json!({ "change": "details", "service": "web", "compose": homepage, "display_name": "" }),
    )
    .await;
    assert_eq!(answer["compose"], homepage);
    assert!(answer["error"].as_str().unwrap().contains("homepage.name"));

    Ok(())
}

#[laravel::test]
async fn a_block_and_volumes_are_changed_with_a_word_about_the_data(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service(COMPOSE).await?;
    let change = async |compose: &str, body: Value| {
        let mut whole = json!({ "service": "web", "compose": compose });
        whole.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
        edit(&app, &session, &service, whole).await
    };

    let answer = change(
        COMPOSE,
        json!({ "change": "block", "block": "web:\n  image: docker.io/library/nginx:1.27\n  ports: [3000]\n" }),
    )
    .await;
    assert_eq!(
        answer["compose"],
        "# mine\nservices:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: [\"3000:3000\"]\n  worker:\n    image: x:${TAG}\nvolumes:\n  site:\n"
    );
    let answer = change(
        COMPOSE,
        json!({ "change": "block", "block": "web:\n  ports: [3000]\n" }),
    )
    .await;
    assert!(refusal(&answer).contains("web has no image"));
    let answer = change(COMPOSE, json!({ "change": "block", "block": "web:\n  build: .\n" })).await;
    assert!(refusal(&answer).contains("needs a repository to build from"));

    let shared = change(
        COMPOSE,
        json!({ "change": "attach_volume", "service": "worker", "volume": "site", "target": "/in" }),
    )
    .await;
    assert_eq!(shared["note"], "web and worker both write to `site` now.");
    let reading = change(
        COMPOSE,
        json!({ "change": "attach_volume", "service": "worker", "volume": "site", "target": "/in", "read_only": true }),
    )
    .await;
    assert_eq!(reading["note"], Value::Null);
    assert!(reading["compose"].as_str().unwrap().contains("      - site:/in:ro\n"));

    let shared = shared["compose"].as_str().unwrap();
    let one_left = change(shared, json!({ "change": "detach_volume", "target": "/srv" })).await;
    assert_eq!(one_left["note"], Value::Null);
    let gone = change(COMPOSE, json!({ "change": "detach_volume", "target": "/srv" })).await;
    assert_eq!(gone["note"], "The volume `site` stays on the machine with its data.");
    assert!(!gone["compose"].as_str().unwrap().contains("site"));
    let answer = change(COMPOSE, json!({ "change": "detach_volume", "target": "/data" })).await;
    assert!(refusal(&answer).contains("no volume of web"));

    Ok(())
}

#[laravel::test]
async fn a_volume_goes_by_the_name_the_file_gives_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service(COMPOSE).await?;
    let compose = "services:\n  web:\n    image: x\n    volumes:\n      - data:/data\n      - cache:${DIR}\n      - ${V}:/v\n      - /srv:/srv\n  w:\n    image: y\nvolumes:\n  data:\n    external: true\n    name: shop_data\n  cache:\n";
    let change = async |body: Value| {
        let mut whole = json!({ "compose": compose, "env": "DIR=/d\nV=cache\n" });
        whole.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
        edit(&app, &session, &service, whole).await
    };

    let answer = change(json!({ "change": "none" })).await;
    let outside = "`data` belongs to something outside this file. Change it in the full text.";
    let path = "The path of this volume comes from the variable DIR. Change it in the full text.";
    let name = "The source of this volume comes from the variable V. Change it in the full text.";
    let bind = "What web has at /srv is not a named volume. Change it in the full text.";
    assert_eq!(
        answer["blocks"][0]["volumes"],
        json!([
            { "kind": "external", "name": "data", "external": "shop_data", "target": "/data", "read_only": false, "reason": outside },
            { "kind": "named", "name": "cache", "external": null, "target": "/d", "read_only": false, "reason": path },
            { "kind": "named", "name": "cache", "external": null, "target": "/v", "read_only": false, "reason": name },
            { "kind": "bind", "name": "/srv", "external": null, "target": "/srv", "read_only": false, "reason": bind },
        ])
    );
    for (target, reason) in [("/data", outside), ("/d/", path), ("/v", name), ("/srv", bind)] {
        let answer = change(json!({ "change": "detach_volume", "service": "web", "target": target })).await;
        assert_eq!(
            (&answer["error"], &answer["compose"]),
            (&json!(reason), &json!(compose))
        );
    }

    let answer = change(json!({ "change": "attach_volume", "service": "w", "volume": "data", "target": "/in" })).await;
    assert_eq!(answer["note"], "web and w both write to `data` now.");
    assert_eq!(
        answer["compose"],
        compose.replace("image: y\n", "image: y\n    volumes:\n      - data:/in\n")
    );

    Ok(())
}

#[laravel::test]
async fn a_database_that_changes_its_data_is_told_of(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service(COMPOSE).await?;
    let note = async |image: &str, version: &str, mount: &str| {
        let compose = format!("services:\n  db:\n    image: {image}\n{mount}");
        let body = json!({ "change": "details", "service": "db", "compose": compose, "version": version });
        let answer = edit(&app, &session, &service, body).await;
        assert_eq!(answer["error"], Value::Null);
        answer["note"].clone()
    };
    let mount = "    volumes:\n      - db:/data\nvolumes:\n  db:\n";

    for (image, version, said) in [
        (
            "postgres:17.2",
            "18.1",
            "PostgreSQL 18 can't read the data of 17. Make a dump first and load it into a new database.",
        ),
        (
            "postgres:18-alpine",
            "17.2-alpine",
            "PostgreSQL 17 can't read the data of 18. Make a dump first and load it into a new database.",
        ),
        (
            "pgvector/pgvector:0.8.0-pg17",
            "0.8.1-pg18",
            "PostgreSQL 18 can't read the data of 17. Make a dump first and load it into a new database.",
        ),
        (
            "mariadb:11.4.2",
            "11.8.1",
            "MariaDB 11.8 changes the data of 11.4, and 11.4 can't read it afterwards. Make a backup first.",
        ),
        (
            "mariadb:11.8.1",
            "11.4.2",
            "MariaDB 11.4 can't read the data of 11.8. Make a dump first and load it into a new database.",
        ),
        (
            "redis:8.2",
            "7.4",
            "Redis 7 can't read the data of 8. Give it a new volume, or keep 8.",
        ),
    ] {
        assert_eq!(note(image, version, mount).await, said, "{image} to {version}");
    }
    for (image, version, mount) in [
        ("postgres:17.2", "17.5", mount),
        ("mariadb:11.4.2", "11.4.9", mount),
        ("postgres:latest", "18.1", mount),
        ("postgres:17.2", "18.1", ""),
        ("nginx:1.27", "2.0", mount),
    ] {
        assert_eq!(note(image, version, mount).await, Value::Null, "{image} to {version}");
    }

    Ok(())
}

#[laravel::test]
async fn parsing_answers_with_cards_and_leaves_what_is_typed(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service(COMPOSE).await?;
    let parse = async |compose: &str| {
        edit(
            &app,
            &session,
            &service,
            json!({ "change": "none", "compose": compose, "env": "" }),
        )
        .await
    };

    let typing = "services:\n  web:\n    image: x\n    ports: [80]\n    volumes: [/data]\n";
    let answer = parse(typing).await;
    assert_eq!((&answer["compose"], &answer["error"]), (&json!(typing), &Value::Null));
    assert_eq!(answer["blocks"][0]["ports"], json!(["80:80"]));
    assert!(
        answer["warnings"][0]
            .as_str()
            .unwrap()
            .contains("unnamed volume at /data")
    );

    let broken = parse("services: [").await;
    assert!(broken["error"].is_string() && broken["blocks"] == json!([]));
    let blank = parse("").await;
    assert_eq!(
        blank,
        json!({ "compose": "", "env": "", "blocks": [], "warnings": [], "ports": [], "error": null, "note": null })
    );

    // A file that can't be deployed as it is can still be mended.
    let wrong = "services:\n  web:\n    image: x\n    restart: sometimes\n";
    let mended = edit(
        &app,
        &session,
        &service,
        json!({ "change": "block", "service": "web", "compose": wrong, "block": "web:\n  image: x\n" }),
    )
    .await;
    assert_eq!(mended["compose"], "services:\n  web:\n    image: x\n");
    let still = edit(
        &app,
        &session,
        &service,
        json!({ "change": "details", "service": "web", "compose": wrong, "display_name": "Web" }),
    )
    .await;
    assert_eq!(still["error"], Value::Null);
    assert!(still["warnings"][0].as_str().unwrap().contains("restart policy"));

    Ok(())
}

#[laravel::test]
async fn a_database_is_added_with_a_version_or_the_newest(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("*", client::failed_connection());
    let session = unlocked(&app).await?;
    let service = service(COMPOSE).await?;

    let newest = edit(
        &app,
        &session,
        &service,
        json!({ "change": "database", "engine": "valkey", "app": "web", "compose": COMPOSE, "env": "TAG=3" }),
    )
    .await;
    assert_eq!(newest["note"], "The registry didn't answer, so 9.2.2 was used.");
    assert!(newest["env"].as_str().unwrap().starts_with("TAG=3\nVALKEY_PASSWORD="));
    assert_eq!(newest["blocks"][2]["engine"], "valkey");
    assert_eq!(newest["blocks"][2]["display"]["icon"], "brand:valkey");

    let chosen = edit(
        &app,
        &session,
        &service,
        json!({ "change": "database", "engine": "postgres", "version": "17.2", "update": "patch", "compose": "" }),
    )
    .await;
    assert_eq!(chosen["note"], Value::Null);
    assert_eq!(chosen["blocks"][0]["image"], "docker.io/library/postgres:17.2");
    assert_eq!(chosen["blocks"][0]["update"], "patch");

    for (body, reason) in [
        (json!({ "engine": "mysql" }), "The hub no longer adds MySQL."),
        (json!({ "engine": "oracle" }), "Pick one of the databases on offer."),
    ] {
        let mut body = body;
        body["change"] = "database".into();
        body["compose"] = COMPOSE.into();
        assert_eq!(refusal(&edit(&app, &session, &service, body).await), reason);
    }

    Ok(())
}

#[laravel::test]
async fn a_file_from_a_repository_is_edited_too_but_its_ports_stay(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let compose = "services:\n  web:\n    build: .\n    ports: ['3000']\n";
    let mut service = service(compose).await?;
    let provider = create!(GitProvider {
        name: "Main",
        kind: "forgejo",
        base_url: "https://git.home.test",
        account: "egor",
        token: "fj-token",
    })
    .await?;
    update!(service {
        git_provider_id: Some(provider.id),
        repository: Some("egor/blog".to_owned()),
        branch: Some("main".to_owned()),
        compose_path: Some("compose.yml".to_owned()),
    })
    .await?;

    // Without the texts, the saved ones are edited.
    let answer = edit(
        &app,
        &session,
        &service,
        json!({ "change": "details", "service": "web", "display_name": "Blog" }),
    )
    .await;

    assert_eq!(answer["error"], Value::Null);
    assert_eq!(
        answer["compose"],
        format!("{compose}    labels:\n      rizzy.name: \"Blog\"\n")
    );
    assert_eq!(answer["env"], "TAG=3\n");
    assert_eq!(answer["blocks"][0]["ports"], json!(["3000:3000"]));
    assert_eq!(answer["blocks"][0]["built"], true);

    Ok(())
}

#[laravel::test]
async fn saving_writes_single_ports_out_and_warns_about_the_proxys(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let service = service(COMPOSE).await?;
    let machine = create!(Server {
        name: "homelab",
        host: "127.0.0.1",
        username: "podman",
        public_key: "",
        local: true,
    })
    .await?;
    create!(Proxy { server: &machine }).await?;
    let path = format!("/services/{}", service.uuid);

    app.put(&path)
        .with_cookies_from(&session)
        .from(&path)
        .form([(
            "compose",
            "services:\n  web:\n    image: x\n    ports:\n      - 3000 # page\n      - '80'\n",
        )])
        .await
        .assert_redirect();
    let saved = Service::find_or_fail(service.id).await?;
    assert_eq!(
        saved.compose,
        "services:\n  web:\n    image: x\n    ports:\n      - \"3000:3000\" # page\n      - \"80:80\"\n"
    );

    let findings = json!([{
        "severity": "error",
        "service": "web",
        "other": null,
        "line": 6,
        "block_line": 5,
        "port": 80,
        "message": "Port 80 on homelab belongs to the proxy. Write 8080:80 under ports of web.",
    }]);
    let page = app
        .get(&path)
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia();
    page.equals("stack.warnings", json!([]))
        .equals("stack.ports", findings.clone())
        .equals("compose_version", saved.compose_version())
        .equals("compose_services.0.service", "web")
        .equals("compose_services.0.ports", json!(["3000:3000", "80:80"]));

    let answer = edit(&app, &session, &service, json!({ "change": "none" })).await;
    assert_eq!(answer["warnings"], json!([]));
    assert_eq!(answer["ports"], findings);

    Ok(())
}

#[laravel::test(app = wiki::hub)]
async fn a_deploy_onto_the_proxys_port_ends_before_anything_is_touched(app: Application) -> laravel::Result<()> {
    let wiki = Wiki::new(&app).await?;
    wiki.save_compose("one", "  db:\n    image: APP-db:1\n    ports: ['8080:80']\n")
        .await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    let running = wiki.about("db", "id");
    let machine = create!(Server {
        name: "homelab",
        host: "127.0.0.1",
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.2"),
        local: true,
    })
    .await?;
    create!(Proxy {
        server: &machine,
        dns: true
    })
    .await?;

    wiki.save_compose("two", "  db:\n    image: APP-db:1\n    ports: ['443:80', 53/udp]\n")
        .await?;
    let calls = wiki.calls().len();
    let refused = wiki.deploy().await?;

    assert_eq!(refused.status, "failed");
    let log = refused.log.unwrap_or_default();
    assert!(
        log.contains(
            "Port 443 on homelab belongs to the proxy. Write 8443:80 under ports of db. \
             Port 53/udp on homelab belongs to the DNS server. Write 5353:53/udp under ports of db."
        ),
        "{log}"
    );
    assert_eq!(wiki.about("db", "id"), running);
    assert_eq!(wiki.calls().len(), calls, "the engine was not asked");
    assert_eq!(wiki.service().await?.status, "running");

    Ok(())
}

/// The hub's own files have anchors, comments and scripts in them.
#[test]
fn every_catalog_file_can_be_edited_and_put_back() {
    for app in catalog::APPS {
        let text = app.compose;
        assert_eq!(fill_ports(text), text, "{}", app.key);
        for block in compose_edit::blocks(text, &Default::default()) {
            let service = &block.service;
            assert_eq!(block.reason, None, "{} {service}", app.key);
            assert_eq!(compose_edit::replace_block(text, service, &block.text).unwrap(), text);

            let attached = compose_edit::attach_volume(text, service, "rizzy-new", "/rizzy-new", false).unwrap();
            let named = compose_edit::set_label(&attached, service, "rizzy.new", Some("New")).unwrap();
            let detached = compose_edit::detach_volume(&named, service, "/rizzy-new").unwrap();
            assert_eq!(
                compose_edit::set_label(&detached, service, "rizzy.new", None).unwrap(),
                text,
                "{} {service}",
                app.key
            );
        }
    }
}
