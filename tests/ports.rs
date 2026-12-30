//! Who has a port of a machine, in every place where that is asked. Two stand-ins play the machines:
//! one for `podman`, where the hub's own services are really deployed, and one for `ssh`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use app::events::OperationFinished;
use app::models::{
    Database, Deployment, HeldPorts, ImageChange, Project, Proxy, S3Destination, Server, Service, ServiceDomain,
};
use app::support::deploys::{self, Action};
use app::support::proxy_ports::{self, Severity};
use app::support::{databases, proxies, rollbacks};
use hub_ops::Stack;
use hub_ops::proxy::{Protocol, Scope};
use laravel::db::{self, col};
use laravel::event;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

mod fake_ssh;
mod wiki;

use fake_ssh::FakeServer;
use wiki::{Wiki, unlocked, until};

const STOPPED: &str = "Port 8080 on home belongs to Blog. \
                       Blog is stopped and keeps the port until you change it there or delete Blog.";

fn publishing(port: &str) -> String {
    format!("services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['{port}']\n")
}

/// The hub's own machine, in the WireGuard network. `test` keeps those of different tests apart.
async fn home(test: &str) -> laravel::Result<(Server, FakeServer)> {
    let fake = FakeServer::new(&format!("home-{test}.ports.test"));
    let server = create!(Server {
        name: "home",
        host: &fake.host,
        port: 22,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.2"),
        wg_endpoint: Some("203.0.113.7"),
        local: true,
        status: "ready",
    })
    .await?;

    Ok((server, fake))
}

async fn proxy_on(server: &Server, lan_address: Option<&str>) -> laravel::Result<Proxy> {
    create!(Proxy {
        server: server,
        lan_address,
        dns: true,
        status: "running",
    })
    .await
}

/// A service of the hub's own machine that was never deployed.
async fn service(name: &str, compose: &str) -> laravel::Result<Service> {
    let project = match Project::query().first().await? {
        Some(project) => project,
        None => create!(Project { name: "Lab" }).await?,
    };

    create!(Service {
        project: &project,
        name,
        app_name: Service::app_name_for(name),
        compose,
    })
    .await
}

/// Notes on record that an operation on the service as it is saved ended like this.
async fn did(service: &Service, action: &str, status: &str) -> laravel::Result<()> {
    let is_deploy = action == "deploy";
    create!(Deployment {
        service: service,
        server_id: service.server_id,
        action,
        status,
        compose: is_deploy.then(|| service.compose.clone()),
        env: service.env.clone().filter(|_| is_deploy),
    })
    .await
    .map(drop)
}

async fn stopped(name: &str, compose: &str) -> laravel::Result<Service> {
    let service = service(name, compose).await?;
    did(&service, "deploy", "succeeded").await?;
    did(&service, "stop", "succeeded").await?;

    Ok(service)
}

async fn name(service: &Service, proxy: &Proxy, hostname: &str, port: i64) -> laravel::Result<ServiceDomain> {
    create!(ServiceDomain {
        service_id: Some(service.id),
        proxy: proxy,
        hostname,
        protocol: "http",
        scope: proxies::scope_for(hostname).slug(),
        port,
        public_port: 443,
    })
    .await
}

/// What stands against a name of `service` that leads to this port, if anything.
async fn against(service: &Service, port: u16) -> laravel::Result<Option<String>> {
    let finding = proxy_ports::finding_for_name(service, port, Protocol::Http, None).await?;

    Ok(finding.map(|finding| finding.message))
}

async fn is_free(service: &Service, port: u16) -> laravel::Result<bool> {
    Ok(against(service, port).await?.is_none())
}

async fn live(app: &Application, session: &TestResponse, service: &Service, compose: &str) -> Value {
    app.post(format!("/services/{}/compose-edits", service.uuid))
        .with_cookies_from(session)
        .header("X-Hub-Poll", "1")
        .json(json!({ "change": "none", "compose": compose }))
        .await
        .assert_ok()
        .json()
}

async fn check(app: &Application, session: &TestResponse, service: &Service, asked: &str) -> Value {
    app.get(format!("/services/{}/port-checks?{asked}", service.uuid))
        .with_cookies_from(session)
        .header("X-Hub-Poll", "1")
        .await
        .assert_ok()
        .json()
}

async fn add(app: &Application, session: &TestResponse, service: &Service, form: Value) -> TestResponse {
    let page = format!("/services/{}", service.uuid);
    app.post(format!("{page}/domains"))
        .with_cookies_from(session)
        .from(&page)
        .json(form)
        .await
}

fn log(deployment: &Deployment) -> &str {
    deployment.log.as_deref().unwrap_or_default()
}

/// A service the stand-in for `podman` really deploys, called `name`.
async fn installed(app: &Application, name: &str, port: &str) -> laravel::Result<Wiki> {
    let mut wiki = Wiki::new(app).await?;
    let service = &mut wiki.service;
    update!(service { name }).await?;
    wiki.image("web");
    publish(&wiki, port).await?;

    Ok(wiki)
}

async fn publish(wiki: &Wiki, port: &str) -> laravel::Result<()> {
    let web = format!("  web:\n    image: APP-web:latest\n    ports: ['{port}']\n");
    wiki.save_compose(port, &web).await
}

#[laravel::test(app = wiki::hub)]
async fn a_stopped_service_holds_its_port_in_every_place(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (server, machine) = home("everywhere").await?;
    let proxy = proxy_on(&server, None).await?;
    stopped("Blog", &publishing("8080:80")).await?;
    let notes = installed(&app, "Notes", "8080:3000").await?;

    let saved = notes.service().await?;
    let answer = live(&app, &session, &saved, &saved.compose).await;
    assert_eq!(
        answer["ports"],
        json!([{
            "severity": "error",
            "service": "web",
            "other": null,
            "line": 5,
            "block_line": 3,
            "port": 8080,
            "message": format!("{STOPPED} Write 8081:3000 under ports of web."),
        }])
    );
    assert_eq!(answer["warnings"], json!([]));

    let answer = check(&app, &session, &saved, "port=8080&protocol=http").await;
    assert_eq!(answer["finding"]["message"], STOPPED);
    assert_eq!(answer["finding"]["severity"], "error");
    assert_eq!(answer["finding"]["service"], Value::Null);
    let form = json!({ "hostname": "notes.lan", "protocol": "http", "port": "8080" });
    add(&app, &session, &saved, form)
        .await
        .assert_invalid_messages(&[("port", STOPPED)]);

    // The proxy has no other address for a LAN name than the one where Blog has its port.
    let asked = "port=9000&protocol=tcp&public_port=8080&hostname=play.lan";
    let answer = check(&app, &session, &saved, asked).await;
    assert_eq!(answer["finding"], Value::Null);
    assert_eq!(answer["public_finding"]["message"], STOPPED);
    let form = json!({ "hostname": "play.lan", "protocol": "tcp", "port": "9000", "public_port": 8080 });
    add(&app, &session, &saved, form)
        .await
        .assert_invalid_messages(&[("public_port", STOPPED)]);
    app.assert_database_count("service_domains", 0).await;
    assert_eq!(machine.commands(), "", "nobody asked the machine");

    let refused = notes.deploy().await?;
    assert_eq!(refused.status, "failed");
    assert!(
        log(&refused).contains(&format!("✗ {STOPPED} Write 8081:3000")),
        "{refused:?}"
    );

    proxy.delete().await?;
    app.post("/apps/garage/installs")
        .with_cookies_from(&session)
        .from("/apps/garage")
        .form([
            ("server", "local"),
            ("name", "s3"),
            ("port", "8080"),
            ("bucket", "backups"),
        ])
        .await
        .assert_invalid_messages(&[("port", STOPPED)]);
    assert_eq!(machine.commands(), "");

    Ok(())
}

#[laravel::test]
async fn a_changed_port_is_free_once_a_stopped_service_is_saved(_app: Application) -> laravel::Result<()> {
    let (server, _) = home("changed").await?;
    let proxy = proxy_on(&server, None).await?;
    let notes = service("Notes", "").await?;
    let mut blog = stopped("Blog", &publishing("8080:80")).await?;

    // Another port in the container frees nothing.
    update!(blog {
        compose: publishing("8080:3000")
    })
    .await?;
    assert_eq!(against(&notes, 8080).await?.as_deref(), Some(STOPPED));
    update!(blog {
        compose: publishing("8081:80")
    })
    .await?;
    assert!(is_free(&notes, 8080).await?);
    assert!(is_free(&notes, 8081).await?, "nobody ran it there yet");

    // A name leads to the old port still, so that is said from the start.
    let mut lan = name(&blog, &proxy, "blog.lan", 8080).await?;
    let mut managed = name(&blog, &proxy, "lab-blog-abc.internal", 8080).await?;
    update!(managed { managed: true }).await?;
    update!(blog {
        compose: publishing("8080:80")
    })
    .await?;
    assert_eq!(
        against(&notes, 8080).await?.as_deref(),
        Some(
            "Port 8080 on home belongs to Blog. Blog is stopped and keeps the port until you change it there \
             and in its name blog.lan or delete Blog."
        )
    );
    update!(blog {
        compose: publishing("8081:80")
    })
    .await?;
    assert_eq!(
        against(&notes, 8080).await?.as_deref(),
        Some("Port 8080 on home belongs to Blog: its name blog.lan leads there.")
    );
    update!(lan { port: 8081 }).await?;
    assert!(is_free(&notes, 8080).await?);

    // By a variable of its environment.
    let mut shop = service("Shop", &publishing("${PORT}:80")).await?;
    update!(shop {
        env: Some("PORT=7000\n")
    })
    .await?;
    did(&shop, "deploy", "succeeded").await?;
    did(&shop, "stop", "succeeded").await?;
    assert!(!is_free(&notes, 7000).await?);
    update!(shop {
        env: Some("PORT=7001\n")
    })
    .await?;
    assert!(is_free(&notes, 7000).await?);

    // One port out of a range.
    let mut range = stopped("Range", &publishing("9000-9002:9000-9002")).await?;
    assert!(!is_free(&notes, 9000).await?);
    update!(range {
        compose: publishing("9001-9002:9001-9002")
    })
    .await?;
    assert!(is_free(&notes, 9000).await?);
    assert!(!is_free(&notes, 9001).await? && !is_free(&notes, 9002).await?);
    // What can't be read has let go of nothing.
    update!(range { compose: "services: [" }).await?;
    assert!(!is_free(&notes, 9000).await?);

    Ok(())
}

#[laravel::test(app = wiki::hub)]
async fn a_removal_that_failed_leaves_a_stopped_service_stopped(app: Application) -> laravel::Result<()> {
    let nas = FakeServer::new("nas-gone.ports.test");
    let server = create!(Server {
        name: "nas",
        host: &nas.host,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.3"),
    })
    .await?;
    nas.goes_down();
    let hub = app.config().section::<app::config::hub::Hub>().clone();
    let there = async |name: &str, port: &str| {
        let mut service = service(name, &publishing(port)).await?;
        update!(service {
            server_id: Some(server.id)
        })
        .await?;
        did(&service, "deploy", "succeeded").await?;
        Ok::<_, laravel::Error>(service)
    };
    let (mut blog, mut shop) = (there("Blog", "8080:80").await?, there("Shop", "9000:80").await?);
    did(&blog, "stop", "succeeded").await?;
    let mut notes = service("Notes", "").await?;
    update!(notes {
        server_id: Some(server.id)
    })
    .await?;

    for (service, action) in [(&blog, Action::Remove { volumes: false }), (&shop, Action::Stop)] {
        let failed = deploys::start(service, action, hub.clone()).await?;
        until(async || Ok(!Deployment::find_or_fail(failed.id).await?.is_active())).await?;
        assert_eq!(Deployment::find_or_fail(failed.id).await?.status, "failed");
    }
    for (service, port) in [(&mut blog, "8081:80"), (&mut shop, "9001:80")] {
        service.refresh().await?;
        update!(service {
            compose: publishing(port)
        })
        .await?;
    }

    assert!(is_free(&notes, 8080).await?);
    assert_eq!(
        against(&notes, 9000).await?.as_deref(),
        Some("Port 9000 on nas belongs to Shop."),
        "it runs, for all anybody knows"
    );

    Ok(())
}

#[laravel::test]
async fn a_neighbour_that_needs_its_projects_database_holds_its_port(_app: Application) -> laravel::Result<()> {
    home("linked").await?;
    let linked = |port: &str| {
        format!(
            "{}    environment:\n      URL: '${{DB_MAIN_URL:?}}'\n",
            publishing(port)
        )
    };
    let mut blog = service("Blog", &linked("8080:80")).await?;
    let project = Project::query().first_or_fail().await?;
    let database = create!(Database {
        project: &project,
        name: "main",
        engine: "mariadb",
        container: "main-abc123",
        port: 3306,
        database_name: Some("main"),
        username: Some("main"),
        password: Some("0123456789abcdef0123"),
        root_password: Some("fedcba98765432100123"),
    })
    .await?;
    assert!(blog.stack().is_err(), "it can't be read by itself");
    assert!(databases::links(&blog).await?.stack(&blog).is_ok());
    did(&blog, "deploy", "succeeded").await?;
    let notes = service("Notes", "").await?;

    assert_eq!(
        against(&notes, 8080).await?.as_deref(),
        Some("Port 8080 on home belongs to Blog.")
    );
    did(&blog, "stop", "succeeded").await?;
    assert_eq!(against(&notes, 8080).await?.as_deref(), Some(STOPPED));
    update!(blog {
        compose: linked("8081:80")
    })
    .await?;
    assert!(is_free(&notes, 8080).await?, "the saved file is read with it too");

    // Without its database nobody can say what it published.
    update!(blog {
        compose: linked("8080:80")
    })
    .await?;
    database.delete().await?;
    assert!(is_free(&notes, 8080).await?);

    Ok(())
}

#[laravel::test]
async fn a_failed_service_gives_up_its_port_once_it_is_stopped_and_saved(_app: Application) -> laravel::Result<()> {
    let (server, _) = home("failed").await?;
    let proxy = proxy_on(&server, None).await?;
    let mut blog = service("Blog", &publishing("8080:80")).await?;
    did(&blog, "deploy", "succeeded").await?;
    did(&blog, "deploy", "failed").await?;
    let notes = service("Notes", "").await?;
    let failed = "Port 8080 on home belongs to Blog. Blog has failed: change it there and deploy, or stop Blog, \
                  then saving the change is enough.";

    assert_eq!(against(&notes, 8080).await?.as_deref(), Some(failed));
    let lan = name(&blog, &proxy, "blog.lan", 8080).await?;
    assert_eq!(
        against(&notes, 8080).await?,
        Some(failed.replace("change it there", "change it there and in its name blog.lan"))
    );
    lan.delete().await?;

    update!(blog {
        compose: publishing("8081:80")
    })
    .await?;
    assert_eq!(
        against(&notes, 8080).await?.as_deref(),
        Some(failed),
        "saved, not stopped"
    );
    did(&blog, "stop", "succeeded").await?;
    assert!(is_free(&notes, 8080).await?);

    // The other way out.
    update!(blog {
        compose: publishing("8080:80")
    })
    .await?;
    did(&blog, "deploy", "succeeded").await?;
    did(&blog, "deploy", "failed").await?;
    assert_eq!(against(&notes, 8080).await?.as_deref(), Some(failed));
    update!(blog {
        compose: publishing("8081:80")
    })
    .await?;
    did(&blog, "deploy", "succeeded").await?;
    assert!(is_free(&notes, 8080).await?);

    Ok(())
}

#[laravel::test]
async fn a_service_that_runs_holds_its_port_until_the_change_is_deployed(_app: Application) -> laravel::Result<()> {
    home("running").await?;
    let mut blog = service("Blog", &publishing("8080:80")).await?;
    did(&blog, "deploy", "succeeded").await?;
    let notes = service("Notes", "").await?;
    let holds = |port: u16| Some(format!("Port {port} on home belongs to Blog."));

    update!(blog {
        compose: publishing("8081:80")
    })
    .await?;
    assert_eq!(against(&notes, 8080).await?, holds(8080));
    assert_eq!(against(&notes, 8081).await?, None);
    did(&blog, "deploy", "succeeded").await?;
    assert_eq!(against(&notes, 8080).await?, None);
    assert_eq!(against(&notes, 8081).await?, holds(8081));

    // A restore took its containers away, and the deploy that makes them again is on its way...
    update!(blog {
        compose: publishing("8082:80")
    })
    .await?;
    did(&blog, "restore", "succeeded").await?;
    assert_eq!(against(&notes, 8081).await?, holds(8081));
    // ...until that ended before it got to them.
    create!(Deployment {
        service: &blog,
        action: "deploy",
        status: "failed",
        changed: Some(false),
    })
    .await?;
    assert_eq!(against(&notes, 8081).await?, None);

    // Two of the same name are told apart.
    let garden = create!(Project { name: "Garden" }).await?;
    let mut other = service("Blog", &publishing("7000:80")).await?;
    update!(other { project_id: garden.id }).await?;
    did(&other, "deploy", "succeeded").await?;
    assert_eq!(
        against(&notes, 7000).await?.as_deref(),
        Some("Port 7000 on home belongs to Blog in Garden.")
    );

    Ok(())
}

#[laravel::test]
async fn deleting_a_service_or_a_domain_frees_its_port(_app: Application) -> laravel::Result<()> {
    let (server, _) = home("deleted").await?;
    let proxy = proxy_on(&server, None).await?;
    let blog = stopped("Blog", &publishing("8080:80")).await?;
    let shop = service("Shop", "").await?;
    let lan = name(&shop, &proxy, "shop.lan", 8090).await?;
    let notes = service("Notes", "").await?;

    assert!(!is_free(&notes, 8080).await? && !is_free(&notes, 8090).await?);
    lan.delete().await?;
    assert!(!is_free(&notes, 8080).await? && is_free(&notes, 8090).await?);
    blog.delete().await?;
    assert!(is_free(&notes, 8080).await?);

    Ok(())
}

#[laravel::test(app = wiki::hub)]
async fn a_file_nobody_deployed_holds_nothing_until_its_deploy_succeeds(app: Application) -> laravel::Result<()> {
    home("draft").await?;
    let notes = service("Notes", "").await?;
    let drafts = installed(&app, "Drafts", "8080:80").await?;

    assert!(is_free(&notes, 8080).await?);
    drafts.put("fail", "^start");
    assert_eq!(drafts.deploy().await?.status, "failed");
    assert!(is_free(&notes, 8080).await?, "its first deploy failed");
    drafts.take("fail");
    let good = drafts.deploy().await?;
    assert_eq!(good.status, "succeeded", "{good:?}");
    assert_eq!(
        against(&notes, 8080).await?.as_deref(),
        Some("Port 8080 on home belongs to Drafts.")
    );

    Ok(())
}

#[laravel::test(app = wiki::hub)]
async fn the_older_of_two_names_has_a_port_nobody_publishes(app: Application) -> laravel::Result<()> {
    let (server, _) = home("older").await?;
    let proxy = proxy_on(&server, None).await?;
    let (blog, notes) = (
        installed(&app, "Blog", "8095:80").await?,
        installed(&app, "Notes", "8095:80").await?,
    );
    let blogs = name(&blog.service, &proxy, "blog.lan", 8095).await?;
    let mine = name(&notes.service, &proxy, "notes.lan", 8095).await?;
    let refusal = "Port 8095 on home belongs to Blog: its name blog.lan leads there. Write 8096:80 under ports of web.";

    let refused = notes.deploy().await?;
    assert_eq!(refused.status, "failed");
    assert!(log(&refused).contains(refusal), "{refused:?}");
    let good = blog.deploy().await?;
    assert_eq!(good.status, "succeeded", "{good:?}");

    // The other way round, once the older name is gone.
    for port in ["8097:80", "8095:80"] {
        let is_free = port == "8097:80";
        publish(&blog, port).await?;
        if is_free {
            blog.deploy().await?;
        }
    }
    blogs.delete().await?;
    let refused = blog.deploy().await?;
    assert_eq!(refused.status, "failed");
    assert!(
        log(&refused).contains("Port 8095 on home belongs to Notes: its name notes.lan leads there."),
        "{refused:?}"
    );
    let good = notes.deploy().await?;
    assert_eq!(good.status, "succeeded", "{good:?}");
    mine.delete().await?;

    Ok(())
}

#[laravel::test]
async fn a_domain_holds_the_port_it_leads_to(_app: Application) -> laravel::Result<()> {
    let (server, _) = home("led").await?;
    let proxy = proxy_on(&server, None).await?;
    let shop = service("Shop", "").await?;
    let notes = service("Notes", "").await?;
    let mut lan = name(&shop, &proxy, "shop.lan", 8090).await?;
    let holds = "Port 8090 on home belongs to Shop: its name shop.lan leads there.";

    assert_eq!(against(&notes, 8090).await?.as_deref(), Some(holds));
    let udp = proxy_ports::finding_for_name(&notes, 8090, Protocol::Udp, None).await?;
    assert_eq!(udp, None);
    assert!(is_free(&shop, 8090).await?, "nobody is in his own way");
    let refusals = async |port: &str| {
        let mut notes = notes.clone();
        notes.compose = publishing(port);
        proxy_ports::refusals(&notes, &notes.stack()?).await
    };
    assert_eq!(
        refusals("8090:80").await?,
        [format!("{holds} Write 8091:80 under ports of web.")]
    );
    // Names lead to the WireGuard address.
    assert!(refusals("127.0.0.1:8090:80").await?.is_empty());

    update!(lan { port: 8091 }).await?;
    assert!(is_free(&notes, 8090).await?);

    Ok(())
}

#[laravel::test]
async fn the_hubs_own_name_holds_nothing_by_itself(_app: Application) -> laravel::Result<()> {
    let (server, _) = home("managed").await?;
    let proxy = proxy_on(&server, None).await?;
    let shop = service("Shop", "").await?;
    let mut notes = service("Notes", "").await?;
    let mut managed = name(&shop, &proxy, "lab-shop-abc.internal", 8090).await?;

    assert!(!is_free(&notes, 8090).await?);
    update!(managed { managed: true }).await?;
    assert!(is_free(&notes, 8090).await?);

    // It follows its service, so nobody is told to change it.
    update!(notes {
        compose: publishing("8090:80")
    })
    .await?;
    did(&notes, "deploy", "succeeded").await?;
    let findings = proxy_ports::findings(&notes, &notes.stack()?, &notes.compose).await?;
    let messages: Vec<&str> = findings.iter().map(|finding| finding.message.as_str()).collect();
    assert_eq!(
        messages,
        [
            "lab-shop-abc.internal of Shop leads to port 8090 on home, which Notes publishes. \
          Until Shop is deployed with another port, the name opens Notes."
        ]
    );

    Ok(())
}

#[laravel::test]
async fn the_hub_names_what_it_runs_itself(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (mut server, _) = home("itself").await?;
    let proxy = proxy_on(&server, Some("192.168.1.5")).await?;
    let notes = service("Notes", "").await?;
    create!(ServiceDomain {
        proxy: &proxy,
        hostname: "db.example.com",
        protocol: "tcp",
        scope: "public",
        port: 5432,
        public_port: 5432,
        target_host: Some("127.0.0.1"),
    })
    .await?;
    create!(S3Destination {
        name: "s3 on home",
        endpoint: "http://10.213.7.2:3900",
        region: "garage",
        bucket: "backups",
        access_key: "GK1",
        secret_key: "secret",
        server_id: Some(server.id),
    })
    .await?;
    let said = async |service: &Service, port: &str| {
        let answer = live(&app, &session, service, &publishing(port)).await;
        let findings = answer["ports"].as_array().unwrap().clone();
        findings
            .iter()
            .map(|finding| {
                (
                    finding["severity"].as_str().unwrap().to_owned(),
                    finding["message"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<Vec<_>>()
    };
    let error = |message: &str| [("error".to_owned(), message.to_owned())];

    for (port, message) in [
        (
            "443:80",
            "Port 443 on home belongs to the proxy. Write 8443:80 under ports of web.",
        ),
        (
            "53:53/udp",
            "Port 53/udp on home belongs to the DNS server. Write 5353:53/udp under ports of web.",
        ),
        (
            "192.168.1.5:53:53",
            "Port 53 on home belongs to the DNS server. Write 192.168.1.5:5353:53 under ports of web.",
        ),
        (
            "5432:5432",
            "Port 5432 on home belongs to the proxy, for db.example.com. Write 5433:5432 under ports of web.",
        ),
        (
            "3900:3900",
            "Port 3900 on home belongs to Garage. Write 3901:3900 under ports of web.",
        ),
    ] {
        assert_eq!(said(&notes, port).await, error(message));
    }
    // WireGuard listens on the gateway, the others only dial.
    assert!(said(&notes, "51820:51820/udp").await.is_empty());
    update!(server { wg_gateway: true }).await?;
    assert_eq!(
        said(&notes, "51820:51820/udp").await,
        error("Port 51820/udp on home belongs to WireGuard. Write 51821:51820/udp under ports of web.")
    );

    // As it is installed, and nobody looked yet.
    assert_eq!(
        said(&notes, "127.0.0.1:8000:80").await,
        [(
            "warning".to_owned(),
            "Port 8000 on home probably belongs to Rizzy Hub.".to_owned()
        )]
    );
    assert!(said(&notes, "8000:80").await.is_empty());
    let report = json!({ "checks": [], "hub_listens": ["0.0.0.0:8000"], "port_start": 80 });
    update!(server {
        preflight: Some(report.to_string())
    })
    .await?;
    assert_eq!(
        said(&notes, "8000:80").await,
        error("Port 8000 on home belongs to Rizzy Hub. Write 8001:80 under ports of web.")
    );
    assert_eq!(
        said(&notes, "25:25").await,
        error(
            "Port 25 on home needs root: Podman there opens ports from 53 up. If you changed that limit, \
             check the server again. Write 8025:25 under ports of web."
        )
    );
    assert!(said(&notes, "500:500").await.is_empty(), "with a proxy it works");

    // A Garage he runs as a service himself.
    let mut store = service("Store", &publishing("3900:3900")).await?;
    did(&store, "deploy", "succeeded").await?;
    assert!(said(&store, "3900:3900").await.is_empty());
    assert_eq!(
        said(&notes, "3900:3900").await,
        error("Port 3900 on home belongs to Store. Write 3901:3900 under ports of web.")
    );
    store.refresh().await?;

    // On another machine none of it is there.
    let vps = create!(Server {
        name: "vps",
        host: "vps.ports.test",
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.3"),
        preflight: Some(json!({ "checks": [], "port_start": 0 }).to_string()),
    })
    .await?;
    update!(store {
        server_id: Some(vps.id)
    })
    .await?;
    for port in ["80:80", "53:53/udp", "8000:80", "3900:3900", "51820:1/udp", "5432:1"] {
        assert!(said(&store, port).await.is_empty(), "{port}");
    }

    Ok(())
}

#[laravel::test]
async fn services_of_the_hubs_machine_are_compared_before_it_is_a_server(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let blog = service("Blog", &publishing("8080:80")).await?;
    let notes = service("Notes", "").await?;
    let ports = async |port: &str| live(&app, &session, &notes, &publishing(port)).await["ports"].clone();

    assert_eq!(ports("8080:80").await, json!([]));
    did(&blog, "deploy", "succeeded").await?;
    assert_eq!(
        ports("8080:80").await[0]["message"],
        "Port 8080 on this machine belongs to Blog. Write 8081:80 under ports of web."
    );
    assert_eq!(
        ports("500:80").await[0]["message"],
        "Port 500 on this machine may need root: Podman usually opens ports from 1024 up only. \
         Add this machine under Servers, then the hub can check."
    );

    Ok(())
}

#[laravel::test(app = wiki::hub)]
async fn a_refused_deploy_touches_nothing_and_leaves_the_status(app: Application) -> laravel::Result<()> {
    home("refused").await?;
    let blog = service("Blog", &publishing("8080:80")).await?;
    did(&blog, "deploy", "succeeded").await?;
    let notes = installed(&app, "Notes", "8090:80").await?;
    assert_eq!(notes.deploy().await?.status, "succeeded");
    let running = notes.about("web", "id");
    publish(&notes, "8080:80").await?;

    for status in ["running", "stopped"] {
        if status == "stopped" {
            let stop = deploys::start(&notes.service().await?, Action::Stop, notes.hub()).await?;
            assert_eq!(notes.ended(stop.id).await?.status, "succeeded");
        }
        let calls = notes.calls().len();
        let refused = notes.deploy().await?;

        assert_eq!(refused.status, "failed", "{status}");
        assert!(log(&refused).contains("Port 8080 on home belongs to Blog. Write 8081:80 under ports of web."));
        assert_eq!(notes.calls().len(), calls, "the engine was not asked");
        assert_eq!(notes.about("web", "id"), running);
        assert_eq!(notes.service().await?.status, status);
    }

    Ok(())
}

/// The state from before the hub refused this: Notes runs, and Blog, which was deployed later with the
/// same port, is stopped.
#[laravel::test(app = wiki::hub)]
async fn a_running_service_is_redeployed_beside_a_stopped_one_with_its_port(app: Application) -> laravel::Result<()> {
    home("beside").await?;
    let notes = installed(&app, "Notes", "8080:80").await?;
    assert_eq!(notes.deploy().await?.status, "succeeded");
    let blog = installed(&app, "Blog", "8080:80").await?;
    let mut saved = blog.service().await?;
    did(&saved, "deploy", "succeeded").await?;
    did(&saved, "stop", "succeeded").await?;
    update!(saved { status: "stopped" }).await?;
    let redeployed = async |how: &str| {
        notes.image("web");
        let good = notes.deploy().await?;
        assert_eq!(good.status, "succeeded", "{how}: {good:?}");
        assert!(!log(&good).contains("belongs to"), "{how}: {good:?}");
        Ok::<_, laravel::Error>(())
    };

    redeployed("by hand").await?;
    let image = notes.image("web");
    let change = ImageChange {
        image: format!("registry.test/{}-web:latest", notes.service.app_name),
        from: None,
        to: format!("sha256:{image}"),
        version: None,
    };
    let service = notes.service().await?;
    let runs = rollbacks::current(&service).await?.expect("it was deployed").id;
    let update = deploys::claim_update(&service, runs, BTreeMap::from([("web".to_owned(), change)]))
        .await?
        .expect("nothing else is going on");
    deploys::running(update.id, Action::Deploy, notes.hub()).await?;
    let update = Deployment::find_or_fail(update.id).await?;
    assert_eq!(update.status, "succeeded", "{update:?}");

    let refused = blog.deploy().await?;
    assert_eq!(refused.status, "failed");
    assert!(
        log(&refused).contains("Port 8080 on home belongs to Notes. Write 8081:80 under ports of web."),
        "{refused:?}"
    );
    assert_eq!(blog.service().await?.status, "stopped");
    redeployed("after Blog was refused").await?;

    // While Blog moves to another port, and once that has failed halfway.
    publish(&blog, "8081:80").await?;
    blog.put("hold", "^pull");
    let moving = deploys::start(&blog.service().await?, Action::Deploy, blog.hub()).await?;
    blog.until_called("pull").await?;
    redeployed("while Blog is deployed").await?;
    blog.put("fail", "^start");
    blog.take("hold");
    assert_eq!(blog.ended(moving.id).await?.status, "failed");
    did(&blog.service().await?, "deploy", "failed").await?;
    redeployed("after Blog failed").await?;

    Ok(())
}

#[laravel::test(app = wiki::hub)]
async fn a_stopped_service_that_moves_to_another_port_has_let_go(app: Application) -> laravel::Result<()> {
    home("moves").await?;
    let blog = installed(&app, "Blog", "8080:80").await?;
    assert_eq!(blog.deploy().await?.status, "succeeded");
    let stop = deploys::start(&blog.service().await?, Action::Stop, blog.hub()).await?;
    assert_eq!(blog.ended(stop.id).await?.status, "succeeded");
    let notes = installed(&app, "Notes", "8080:80").await?;
    let refused = notes.deploy().await?;
    assert!(log(&refused).contains(STOPPED), "{refused:?}");

    publish(&blog, "8081:80").await?;
    blog.put("hold", "^pull");
    let calls = blog.calls().len();
    let moving = deploys::start(&blog.service().await?, Action::Deploy, blog.hub()).await?;
    until(async || Ok(blog.calls()[calls..].iter().any(|call| call.starts_with("pull")))).await?;
    let good = notes.deploy().await?;
    assert_eq!(good.status, "succeeded", "{good:?}");

    blog.take("hold");
    assert_eq!(blog.ended(moving.id).await?.status, "succeeded");

    Ok(())
}

#[laravel::test(app = wiki::hub)]
async fn a_service_with_the_port_of_a_database_is_still_redeployed(app: Application) -> laravel::Result<()> {
    home("database").await?;
    let notes = installed(&app, "Notes", "5432:80").await?;
    assert_eq!(notes.deploy().await?.status, "succeeded");
    let garden = create!(Project { name: "Garden" }).await?;
    create!(Database {
        project: &garden,
        name: "main",
        engine: "postgres",
        container: "main-abc123",
        port: 5432,
        status: "failed",
    })
    .await?;
    let belongs = "Port 5432 on home belongs to the database main.";

    notes.image("web");
    let good = notes.deploy().await?;
    assert_eq!(good.status, "succeeded", "{good:?}");
    assert!(log(&good).contains(&format!("! {belongs}\n")), "{good:?}");

    // Another one never proved it, and neither does this one once it is stopped.
    let other = installed(&app, "Other", "5432:80").await?;
    let refused = other.deploy().await?;
    assert_eq!(refused.status, "failed");
    assert!(
        log(&refused).contains(&format!("✗ {belongs} Write 5433:80")),
        "{refused:?}"
    );
    let stop = deploys::start(&notes.service().await?, Action::Stop, notes.hub()).await?;
    assert_eq!(notes.ended(stop.id).await?.status, "succeeded");
    assert_eq!(notes.deploy().await?.status, "failed");

    Ok(())
}

#[laravel::test]
async fn a_public_port_is_refused_where_a_service_has_it(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (server, _) = home("public").await?;
    let proxy = proxy_on(&server, Some("192.168.1.5")).await?;
    stopped("Blog", &publishing("8080:80")).await?;
    stopped("Shop", &publishing("0.0.0.0:8070:80")).await?;
    let notes = service("Notes", "").await?;
    let raw = async |hostname: &str, public_port: i64| {
        create!(ServiceDomain {
            service_id: Some(notes.id),
            proxy: &proxy,
            hostname,
            protocol: "tcp",
            scope: proxies::scope_for(hostname).slug(),
            port: 9000,
            public_port,
        })
        .await
    };
    let public = raw("play.example.com", 9100).await?;
    let asked =
        |port: i64, domain: &ServiceDomain| format!("port=9000&protocol=tcp&public_port={port}&domain={}", domain.uuid);
    let save = async |domain: &ServiceDomain, port: i64| {
        app.put(format!("/service-domains/{}", domain.uuid))
            .with_cookies_from(&session)
            .from("/hosts")
            .json(json!({ "port": "9000", "public_port": port }))
            .await
    };

    // A public name opens the port on every address.
    let answer = check(&app, &session, &notes, &asked(8080, &public)).await;
    assert_eq!(answer["public_finding"]["message"], STOPPED);
    assert_eq!(answer["public_finding"]["severity"], "error");
    save(&public, 8080)
        .await
        .assert_invalid_messages(&[("public_port", STOPPED)]);
    let answer = check(&app, &session, &notes, &asked(9100, &public)).await;
    assert_eq!(answer["public_finding"], Value::Null, "it has that one already");
    let reserved = check(&app, &session, &notes, &asked(443, &public)).await;
    assert_eq!(
        reserved["public_finding"]["message"],
        "Pick a port other than 22, 53, 80, 443 and 51820."
    );

    // So does an outside route.
    let outside_check = async |asked: &str| -> Value {
        app.get(format!("/proxies/{}/port-checks?{asked}", proxy.uuid))
            .with_cookies_from(&session)
            .header("X-Hub-Poll", "1")
            .await
            .assert_ok()
            .json()
    };
    let to_nas = "protocol=tcp&target=192.168.1.20:9000&hostname=nas.example.com";
    let answer = outside_check(&format!("{to_nas}&public_port=8080")).await;
    assert_eq!(answer["public_finding"]["message"], STOPPED);
    // A typed one is judged before there is a target, and with one that only begins.
    for begun in ["", "&target=192.168.1.20"] {
        let answer = outside_check(&format!(
            "protocol=tcp&hostname=nas.example.com&public_port=8080{begun}"
        ))
        .await;
        assert_eq!(answer["public_finding"]["message"], STOPPED, "{begun}");
    }
    // Left empty it is the target's port.
    let answer = outside_check("protocol=tcp&target=192.168.1.20:8080&hostname=nas.example.com").await;
    assert_eq!(answer["public_finding"]["message"], STOPPED);
    for silent in [
        &format!("{to_nas}&public_port=8099"),
        "protocol=http&target=192.168.1.20:8080&hostname=nas.example.com",
        "protocol=tcp&target=192.168.1.20&hostname=nas.example.com",
        "protocol=tcp&target=192.168.1.20:8080&hostname=nas",
        "protocol=tcp&target=192.168.1.20:8080",
    ] {
        assert_eq!(
            outside_check(silent).await,
            json!({ "public_finding": null }),
            "{silent}"
        );
    }
    let mut saved = raw("old.example.com", 9102).await?;
    let edits = |port: i64| {
        format!(
            "protocol=tcp&target=192.168.1.20:9000&public_port={port}&domain={}",
            saved.uuid
        )
    };
    let (kept, taken) = (edits(9102), edits(8080));
    app.get(format!("/proxies/{}/port-checks?{taken}", proxy.uuid))
        .with_cookies_from(&session)
        .await
        .assert_not_found();
    update!(saved {
        service_id: None::<u64>,
        target_host: Some("192.168.1.20"),
    })
    .await?;
    assert_eq!(outside_check(&kept).await["public_finding"], Value::Null);
    assert_eq!(outside_check(&taken).await["public_finding"]["message"], STOPPED);
    let outside = json!({
        "hostname": "nas.example.com", "target": "192.168.1.20:9000", "protocol": "tcp", "public_port": 8080
    });
    app.post(format!("/proxies/{}/routes", proxy.uuid))
        .with_cookies_from(&session)
        .from("/hosts")
        .json(outside)
        .await
        .assert_invalid_messages(&[("public_port", STOPPED)]);

    // On the home network it does without the address where Blog has its port, but not without its own.
    let lan = raw("play.lan", 9101).await?;
    let answer = check(&app, &session, &notes, &asked(8080, &lan)).await;
    assert_eq!(answer["public_finding"], Value::Null);
    save(&lan, 8080).await.assert_redirect();
    assert_eq!(ServiceDomain::find_or_fail(lan.id).await?.public_port, 8080);
    let answer = check(&app, &session, &notes, &asked(8070, &lan)).await;
    assert!(
        answer["public_finding"]["message"]
            .as_str()
            .is_some_and(|said| said.starts_with("Port 8070 on home belongs to Shop. Shop is stopped")),
        "{answer}"
    );
    save(&lan, 8070)
        .await
        .assert_invalid_messages(&[("public_port", "belongs to Shop")]);

    // Where another service's name leads is somebody's, where its own leads isn't in its way.
    name(&notes, &proxy, "notes.lan", 9200).await?;
    let garden = service("Garden", "").await?;
    name(&garden, &proxy, "garden.lan", 9300).await?;
    save(&public, 9200).await.assert_redirect();
    assert_eq!(ServiceDomain::find_or_fail(public.id).await?.public_port, 9200);
    save(&public, 9300).await.assert_invalid_messages(&[(
        "public_port",
        "Port 9300 on home belongs to Garden: its name garden.lan leads there.",
    )]);

    Ok(())
}

/// What the proxy passes on for another one gives way to a route of its own.
#[laravel::test]
async fn a_public_port_may_be_one_that_is_passed_on(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (server, _) = home("passed").await?;
    let proxy = proxy_on(&server, Some("192.168.1.5")).await?;
    let cabin = create!(Server {
        name: "cabin",
        host: "cabin.ports.test",
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.4"),
    })
    .await?;
    let mut far = proxy_on(&cabin, Some("192.168.50.5")).await?;
    update!(far {
        off_wireguard: Some(HeldPorts::default())
    })
    .await?;
    create!(ServiceDomain {
        proxy: &far,
        hostname: "far.lan",
        protocol: "tcp",
        scope: "lan",
        port: 25565,
        public_port: 25565,
        target_host: Some("127.0.0.1"),
    })
    .await?;
    let notes = service("Notes", "").await?;

    let answer = live(&app, &session, &notes, &publishing("192.168.1.5:25565:80")).await;
    assert_eq!(
        answer["ports"][0]["message"],
        "Port 25565 on home belongs to the proxy, for far.lan. Write 192.168.1.5:25566:80 under ports of web."
    );
    let asked = "port=9000&protocol=tcp&public_port=25565&hostname=play.lan";
    let answer = check(&app, &session, &notes, asked).await;
    assert_eq!(answer["public_finding"], Value::Null);
    create!(ServiceDomain {
        proxy: &proxy,
        hostname: "near.lan",
        protocol: "tcp",
        scope: "lan",
        port: 25565,
        public_port: 25565,
        target_host: Some("127.0.0.1"),
    })
    .await?;
    let answer = check(&app, &session, &notes, asked).await;
    assert_eq!(
        answer["public_finding"]["message"],
        "This proxy already uses that port."
    );

    Ok(())
}

/// The proxy opens nothing where the service itself answers on the very port of its name.
#[laravel::test]
async fn a_lan_name_whose_service_answers_itself_is_saved(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (server, machine) = home("itself-there").await?;
    proxy_on(&server, None).await?;
    let game = service("Game", &publishing("25565:25565")).await?;
    did(&game, "deploy", "succeeded").await?;
    machine.listens("tcp LISTEN 0 4096 10.213.7.2:25565 0.0.0.0:*");
    let asked = "port=25565&protocol=tcp&hostname=play.lan";
    let form = |hostname: &str, public_port: i64| json!({ "hostname": hostname, "protocol": "tcp", "port": "25565", "public_port": public_port });

    assert_eq!(check(&app, &session, &game, asked).await["public_finding"], Value::Null);
    add(&app, &session, &game, form("play.lan", 25565))
        .await
        .assert_redirect();
    let domain = ServiceDomain::query().first_or_fail().await?;
    assert_eq!((domain.port, domain.public_port), (25565, 25565));
    domain.delete().await?;

    did(&game, "stop", "succeeded").await?;
    machine.listens("");
    assert_eq!(check(&app, &session, &game, asked).await["public_finding"], Value::Null);
    add(&app, &session, &game, form("play.lan", 25565))
        .await
        .assert_redirect();
    app.assert_database_count("service_domains", 1).await;

    // On any other name's behalf the proxy would open it, where Game has it.
    let notes = service("Notes", "").await?;
    let answer = check(
        &app,
        &session,
        &notes,
        "port=9000&protocol=tcp&public_port=25565&hostname=other.lan",
    )
    .await;
    assert_eq!(answer["public_finding"]["severity"], "error", "{answer}");

    Ok(())
}

#[laravel::test]
async fn a_public_port_is_not_judged_without_a_whole_name(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (server, _) = home("begun").await?;
    proxy_on(&server, Some("192.168.1.5")).await?;
    stopped("Blog", &publishing("0.0.0.0:8080:80")).await?;
    let notes = service("Notes", "").await?;
    let public = async |asked: &str| check(&app, &session, &notes, asked).await["public_finding"].clone();

    let whole = "port=9000&protocol=tcp&public_port=8080&hostname=db.lan";
    assert_eq!(public(whole).await["message"], STOPPED);
    // Left empty it means the service port.
    let same = check(
        &app,
        &session,
        &notes,
        "port=8080&protocol=tcp&public_port=&hostname=db.lan",
    )
    .await;
    assert_eq!(same["public_finding"]["message"], STOPPED);
    for asked in [
        "port=9000&protocol=tcp&public_port=8080",
        "port=9000&protocol=tcp&public_port=8080&hostname=db",
        "port=9000&protocol=tcp&public_port=80800&hostname=db.lan",
        "port=9000&protocol=http&public_port=8080&hostname=db.lan",
    ] {
        assert_eq!(public(asked).await, Value::Null, "{asked}");
    }
    for asked in [
        "port=&protocol=http",
        "port=web&protocol=http",
        "port=8080&protocol=sctp",
    ] {
        assert_eq!(
            check(&app, &session, &notes, asked).await,
            json!({ "finding": null, "public_finding": null }),
            "{asked}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_compose_file_with_a_taken_port_is_saved(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    home("saved").await?;
    stopped("Blog", &publishing("8080:80")).await?;
    let notes = service("Notes", "").await?;
    let page = format!("/services/{}", notes.uuid);

    app.put(&page)
        .with_cookies_from(&session)
        .from(&page)
        .form([("compose", publishing("8080:80"))])
        .await
        .assert_redirect();
    assert_eq!(Service::find_or_fail(notes.id).await?.compose, publishing("8080:80"));
    app.get(&page)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("stack.warnings", json!([]))
        .equals("stack.ports.0.severity", "error")
        .equals(
            "stack.ports.0.message",
            format!("{STOPPED} Write 8081:80 under ports of web."),
        );

    Ok(())
}

/// Two services were given the same port before the hub refused that.
#[laravel::test]
async fn a_domain_that_keeps_its_port_can_still_be_edited(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (server, _) = home("kept").await?;
    let proxy = proxy_on(&server, None).await?;
    stopped("Blog", &publishing("8080:80")).await?;
    let notes = service("Notes", "").await?;
    let lan = name(&notes, &proxy, "notes.lan", 8080).await?;
    let save = async |port: &str| {
        app.put(format!("/service-domains/{}", lan.uuid))
            .with_cookies_from(&session)
            .from("/hosts")
            .json(json!({ "port": port, "middlewares": ["builtin:security-headers"] }))
            .await
    };

    let answer = check(
        &app,
        &session,
        &notes,
        &format!("port=8080&protocol=http&domain={}", lan.uuid),
    )
    .await;
    assert_eq!(answer["finding"]["severity"], "warning");
    assert_eq!(answer["finding"]["message"], STOPPED);
    save("8080").await.assert_redirect();
    let hosts = app.get("/hosts").with_cookies_from(&session).await;
    let said = json!(hosts.assert_inertia().page())["flash"]["toast"].clone();
    assert!(said.as_str().is_some_and(|said| said.contains(STOPPED)), "{said}");

    save("8090").await.assert_redirect();
    save("8080").await.assert_invalid_messages(&[("port", STOPPED)]);

    Ok(())
}

/// Everything that is logged on the test's thread while it is in place, as text.
#[derive(Clone, Default)]
struct Logged(Arc<Mutex<String>>);

impl tracing::field::Visit for Logged {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.lock().unwrap().push_str(&format!("{field}={value:?}\n"));
    }
}

impl tracing::Subscriber for Logged {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        span.record(&mut self.clone());
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        values.record(&mut self.clone());
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        event.record(&mut self.clone());
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

#[laravel::test]
async fn a_live_answer_says_nothing_of_the_environment(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    home("secret").await?;
    let mut blog = service("Blog", &publishing("${PORT}:80")).await?;
    update!(blog {
        env: Some("PORT=8080\nPASSWORD=of-the-neighbour\n")
    })
    .await?;
    did(&blog, "deploy", "succeeded").await?;
    let notes = service("Notes", "").await?;
    let project = Project::query().first_or_fail().await?;
    create!(Database {
        project: &project,
        name: "main",
        engine: "postgres",
        container: "main-abc123",
        port: 5432,
        database_name: Some("main"),
        username: Some("main"),
        password: Some("0f-the-database"),
    })
    .await?;
    let logged = Logged::default();
    let _logging = tracing::subscriber::set_default(logged.clone());
    // The two texts come back as they were sent, and nothing else quotes them.
    let asked = async |compose: &str| -> Value {
        let env = "PORT=8080\nPASSWORD=correct-horse\nPIN=0correct-horse\n";
        let mut answer: Value = app
            .post(format!("/services/{}/compose-edits", notes.uuid))
            .with_cookies_from(&session)
            .json(json!({ "change": "none", "compose": compose, "env": env }))
            .await
            .assert_ok()
            .json();
        let sent = answer.as_object_mut().unwrap();
        assert_eq!(sent.remove("compose").unwrap(), compose);
        assert_eq!(sent.remove("env").unwrap(), env.trim_end());
        for secret in ["correct-horse", "of-the-neighbour", "0f-the-database"] {
            assert!(!answer.to_string().contains(secret), "{answer}");
        }
        answer
    };

    let answer = asked(&format!(
        "{}    environment:\n      PASSWORD: '${{PASSWORD}}'\n",
        publishing("${PORT}:80")
    ))
    .await;
    assert_eq!(
        answer["ports"][0]["message"],
        "Port 8080 on home belongs to Blog. Port 8081 is free: change it in the environment."
    );
    let broken = asked(&format!("{}  [broken: ${{PASSWORD}}", publishing("${PORT}:80"))).await;
    assert_eq!(broken["ports"], json!([]));
    // One that begins with a digit is no port either.
    for variable in ["PASSWORD", "PIN", "DB_MAIN_PASSWORD"] {
        let port = format!("${{{variable}}}:80");
        let answer = asked(&publishing(&port)).await;
        assert_eq!(
            answer["error"],
            "Line 4: web: entry 1 under `ports` is not a port such as 8080:80: check it and its variables"
        );
        assert_eq!(answer["blocks"][0]["ports"], json!([port]));
        assert_eq!(answer["ports"], json!([]));
    }
    tracing::info!("the end");
    let logged = logged.0.lock().unwrap();
    assert!(logged.contains("the end"));
    for secret in ["correct-horse", "of-the-neighbour", "0f-the-database"] {
        assert!(!logged.contains(secret), "{logged}");
    }

    Ok(())
}

/// The end of a deploy is told to whatever the owner connected, so what is in its log goes there too.
#[laravel::test(app = wiki::hub)]
async fn a_deploy_keeps_a_password_that_stands_for_a_port_to_itself(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<OperationFinished>();
    home("leak").await?;
    let notes = installed(&app, "Notes", "8080:80").await?;
    let web = "  web:\n    image: APP-web:latest\n    ports: ['${PASSWORD}:80']\n";
    notes.save_compose("leak", web).await?;

    let failed = notes.deploy().await?;
    assert_eq!(failed.status, "failed");
    assert!(
        log(&failed).contains("web: entry 1 under `ports` is not a port"),
        "{failed:?}"
    );
    assert!(!log(&failed).contains("secret-of-leak"), "{failed:?}");
    until(async || Ok(!events.dispatched::<OperationFinished>().is_empty())).await?;
    let told = &events.dispatched::<OperationFinished>()[0].summary;
    assert!(
        told.contains("web: entry 1") && !told.contains("secret-of-leak"),
        "{told}"
    );

    Ok(())
}

#[laravel::test]
async fn asking_about_a_port_does_not_keep_the_hub_unlocked(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let notes = service("Notes", "").await?;
    let asked = |is_poll: bool| {
        let request = app
            .get(format!("/services/{}/port-checks?port=8080&protocol=http", notes.uuid))
            .with_cookies_from(&session);
        if is_poll {
            request.header("X-Hub-Poll", "1")
        } else {
            request
        }
    };

    app.travel(40.minutes());
    asked(false).await.assert_ok();
    app.travel(40.minutes());
    asked(true).await.assert_ok();
    app.travel(21.minutes());
    asked(true).await.assert_status(403);

    Ok(())
}

#[laravel::test]
async fn a_domain_of_another_service_is_not_found(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (server, _) = home("foreign").await?;
    let proxy = proxy_on(&server, None).await?;
    let (blog, notes) = (service("Blog", "").await?, service("Notes", "").await?);
    let lan = name(&blog, &proxy, "blog.lan", 8080).await?;
    let ask = |service: &Service, domain: &str| {
        let path = format!(
            "/services/{}/port-checks?port=8080&protocol=http&domain={domain}",
            service.uuid
        );
        app.get(path).with_cookies_from(&session)
    };

    ask(&blog, &lan.uuid.to_string()).await.assert_ok();
    ask(&notes, &lan.uuid.to_string()).await.assert_status(404);
    ask(&notes, "8d1a2f8e-0000-7000-8000-000000000000")
        .await
        .assert_status(404);

    Ok(())
}

/// The severity is not the browser's to guess.
#[laravel::test]
async fn a_deploy_is_refused_for_errors_alone(_app: Application) -> laravel::Result<()> {
    home("doubt").await?;
    let mut notes = service("Notes", "").await?;
    notes.compose = "services:\n  web:\n    image: x\n    ports: ['500:500', '8080:1', '8080:2']\n".into();
    let stack = Stack::parse("notes", &notes.compose, &BTreeMap::new())?;

    let findings = proxy_ports::findings(&notes, &stack, &notes.compose).await?;
    let severities: Vec<Severity> = findings.iter().map(|finding| finding.severity).collect();
    assert_eq!(severities, [Severity::Warning, Severity::Error]);
    assert_eq!(
        proxy_ports::refusals(&notes, &stack).await?,
        ["Port 8080 is published twice by web. Write 8081:2 under ports of web."]
    );

    Ok(())
}

/// Two machines: the hub's own and `nas`.
async fn nas(test: &str) -> laravel::Result<Server> {
    create!(Server {
        name: "nas",
        host: format!("nas-{test}.ports.test"),
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.3"),
    })
    .await
}

#[laravel::test]
async fn a_service_that_was_moved_away_and_back_has_no_claim_from_before(_app: Application) -> laravel::Result<()> {
    home("back").await?;
    let nas = nas("back").await?;
    let mut blog = service("Blog", &publishing("8080:80")).await?;
    did(&blog, "deploy", "succeeded").await?;
    update!(blog {
        server_id: Some(nas.id)
    })
    .await?;
    did(&blog, "deploy", "succeeded").await?;
    let notes = service("Notes", &publishing("8080:80")).await?;
    did(&notes, "deploy", "succeeded").await?;
    let notes_has_it = "Port 8080 on home belongs to Notes.";
    let refusals = async |blog: &Service| proxy_ports::refusals(blog, &blog.stack()?).await;

    // Before the restore moves it, as `Restoring::check_ports` asks, and afterwards, as its deploy does.
    let mut returning = blog.clone();
    returning.server_id = None;
    for action in ["deploy", "stop"] {
        did(&notes, action, "succeeded").await?;
        assert!(refusals(&returning).await?[0].starts_with(notes_has_it), "{action}");
    }
    update!(blog { server_id: None }).await?;
    did(&blog, "restore", "succeeded").await?;
    assert!(refusals(&blog).await?[0].starts_with(notes_has_it));
    did(&notes, "deploy", "failed").await?;
    assert!(refusals(&blog).await?[0].starts_with(notes_has_it));

    // Nor did it prove the port of a database that came meanwhile.
    notes.delete().await?;
    let project = Project::query().first_or_fail().await?;
    create!(Database {
        project: &project,
        name: "main",
        engine: "postgres",
        container: "main-abc123",
        port: 8080,
    })
    .await?;
    assert!(refusals(&blog).await?[0].starts_with("Port 8080 on home belongs to the database main."));

    // Once it is deployed there again it holds the port as before.
    Database::query().delete().await?;
    assert!(refusals(&blog).await?.is_empty());
    did(&blog, "deploy", "succeeded").await?;
    let garden = service("Garden", "").await?;
    assert_eq!(
        against(&garden, 8080).await?.as_deref(),
        Some("Port 8080 on home belongs to Blog.")
    );

    Ok(())
}

/// Rows from before the hub wrote down what it deployed and where.
#[laravel::test]
async fn a_remote_service_from_before_the_snapshots_holds_its_port(_app: Application) -> laravel::Result<()> {
    let nas = nas("before").await?;
    let on_nas = async |name: &str, compose: &str| {
        let mut service = service(name, compose).await?;
        update!(service {
            server_id: Some(nas.id)
        })
        .await?;
        Ok::<_, laravel::Error>(service)
    };
    let mut blog = on_nas("Blog", &publishing("8080:80")).await?;
    let notes = on_nas("Notes", &publishing("8080:80")).await?;
    for action in ["deploy", "stop"] {
        create!(Deployment {
            service: &blog,
            action,
            status: "succeeded",
        })
        .await?;
    }

    let stopped = STOPPED.replace("home", "nas");
    assert_eq!(against(&notes, 8080).await?, Some(stopped.clone()));
    assert_eq!(
        proxy_ports::refusals(&notes, &notes.stack()?).await?,
        [format!("{stopped} Write 8081:80 under ports of web.")]
    );
    update!(blog {
        compose: publishing("8081:80")
    })
    .await?;
    assert!(is_free(&notes, 8080).await?);

    Ok(())
}

/// Deployed before the hub kept what it deploys. The update writes down what the file says then, for the
/// next save changes the file and not what runs.
#[laravel::test]
async fn a_service_from_before_the_snapshots_holds_what_it_had_when_the_hub_was_updated(
    app: Application,
) -> laravel::Result<()> {
    home("presumed").await?;
    let mut notes = service("Notes", &publishing("${PORT}:80")).await?;
    update!(notes {
        env: Some("PORT=8090\n")
    })
    .await?;
    create!(Deployment {
        service: &notes,
        action: "deploy",
        status: "succeeded",
    })
    .await?;
    stopped("Blog", &publishing("8080:80")).await?;
    let update = async || {
        let forgotten = db::table("migrations")
            .filter(col("migration").like("2026_12_29_600002%"))
            .delete()
            .await?;
        assert_eq!(forgotten, 1);
        app.command("migrate --force").await.assert_successful();
        Ok::<_, laravel::Error>(())
    };
    update().await?;

    update!(notes {
        compose: publishing("8080:80")
    })
    .await?;
    // A second run must not take the new file for the old one.
    update().await?;

    let blog = Service::query()
        .filter(Service::name.eq("Blog"))
        .first_or_fail()
        .await?;
    assert_eq!(
        proxy_ports::refusals(&notes, &notes.stack()?).await?,
        [format!("{STOPPED} Write 8081:80 under ports of web.")]
    );
    assert!(proxy_ports::refusals(&blog, &blog.stack()?).await?.is_empty());
    let garden = service("Garden", "").await?;
    assert_eq!(
        against(&garden, 8090).await?.as_deref(),
        Some("Port 8090 on home belongs to Notes.")
    );
    // Nobody rolls back to a guess.
    let deployment = notes.deployments().first_or_fail().await?;
    assert_eq!(deployment.compose, None);

    Ok(())
}

/// Both engines open `[::]` for IPv6 alone, so one port may stand there and on an IPv4 address.
#[laravel::test(app = wiki::hub)]
async fn a_port_on_ipv4_and_on_ipv6_is_deployed(app: Application) -> laravel::Result<()> {
    home("families").await?;
    let wiki = installed(&app, "Notes", "8080:80").await?;
    let both = "  web:\n    image: APP-web:latest\n    ports: ['8080:80', '[::]:8080:80']\n";
    wiki.save_compose("both", both).await?;
    for _ in 0..2 {
        wiki.image("web");
        let good = wiki.deploy().await?;
        assert_eq!(good.status, "succeeded", "{good:?}");
    }

    let blog = service("Blog", &publishing("[::]:8080:80")).await?;
    let refused = proxy_ports::refusals(&blog, &blog.stack()?).await?;
    assert!(
        refused[0].starts_with("Port 8080 on home belongs to Notes."),
        "{refused:?}"
    );
    publish(&wiki, "8080:80").await?;
    assert_eq!(wiki.deploy().await?.status, "succeeded");
    assert!(proxy_ports::refusals(&blog, &blog.stack()?).await?.is_empty());

    Ok(())
}

/// The next push leaves the port to the service, so until then it isn't the proxy's either.
#[laravel::test]
async fn a_lan_name_no_push_has_opened_yet_takes_no_port_of_a_service(_app: Application) -> laravel::Result<()> {
    let (server, _) = home("unpushed").await?;
    let mut proxy = proxy_on(&server, Some("192.168.1.5")).await?;
    update!(proxy {
        off_wireguard: Some(HeldPorts {
            opened: Some(Vec::new()),
            ..HeldPorts::default()
        })
    })
    .await?;
    let blog = service("Blog", &publishing("5432:5432")).await?;
    let notes = service("Notes", &publishing("5432:5432")).await?;
    let lan = create!(ServiceDomain {
        service_id: Some(notes.id),
        proxy: &proxy,
        hostname: "db.lan",
        protocol: "tcp",
        scope: "lan",
        port: 9000,
        public_port: 5432,
    })
    .await?;
    let refusals = async |service: &Service| proxy_ports::refusals(service, &service.stack()?).await;
    let for_the_name = "Port 5432 on home belongs to the proxy, for db.lan.";

    assert!(refusals(&blog).await?[0].starts_with(for_the_name), "nobody has it yet");
    did(&blog, "deploy", "succeeded").await?;
    assert!(refusals(&blog).await?.is_empty());
    assert!(refusals(&notes).await?[0].starts_with("Port 5432 on home belongs to Blog."));

    // What the proxy has already it keeps until a push.
    update!(proxy {
        off_wireguard: Some(HeldPorts {
            opened: Some(vec![(lan.id, 5432)]),
            ..HeldPorts::default()
        })
    })
    .await?;
    assert!(refusals(&blog).await?[0].starts_with(for_the_name));

    Ok(())
}

/// With a proxy in reach the hub gives a service a name of its own, which nobody else can move.
#[laravel::test(app = wiki::hub)]
async fn the_hubs_own_name_follows_its_service_to_another_port(app: Application) -> laravel::Result<()> {
    let (server, machine) = home("follows").await?;
    proxy_on(&server, None).await?;
    let blog = installed(&app, "Blog", "8080:80").await?;
    // The name comes after the end of the deploy, which its runner leaves only then.
    let deployed = async |wiki: &Wiki| -> laravel::Result<Deployment> {
        let ended = wiki.deploy().await?;
        until(async || Ok(Deployment::find_or_fail(ended.id).await?.runner.is_none())).await?;
        let ended = Deployment::find_or_fail(ended.id).await?;
        assert_eq!(ended.status, "succeeded", "{ended:?}");
        Ok(ended)
    };
    deployed(&blog).await?;
    let own = async || {
        ServiceDomain::query()
            .filter(ServiceDomain::managed.eq(true))
            .first_or_fail()
            .await
    };
    let hostname = own().await?.hostname;
    assert_eq!(own().await?.port, 8080);

    // A port it still has is no reason to go elsewhere.
    let both = "  web:\n    image: APP-web:latest\n    ports: ['8079:81', '8080:80']\n";
    blog.save_compose("both", both).await?;
    deployed(&blog).await?;
    assert_eq!(own().await?.port, 8080);

    let stop = deploys::start(&blog.service().await?, Action::Stop, blog.hub()).await?;
    assert_eq!(blog.ended(stop.id).await?.status, "succeeded");
    publish(&blog, "8081:80").await?;
    let notes = installed(&app, "Notes", "8080:3000").await?;
    let findings = async || -> laravel::Result<Vec<String>> {
        let notes = notes.service().await?;
        let findings = proxy_ports::findings(&notes, &notes.stack()?, &notes.compose).await?;
        Ok(findings.into_iter().map(|finding| finding.message).collect())
    };
    let opens = format!(
        "{hostname} of Blog leads to port 8080 on home, which Notes publishes. \
         Until Blog is deployed with another port, the name opens Notes."
    );
    assert_eq!(
        findings().await?,
        std::slice::from_ref(&opens),
        "before the first deploy"
    );
    let good = deployed(&notes).await?;
    assert!(log(&good).contains(&format!("! {opens}\n")), "{good:?}");

    let moved = deployed(&blog).await?;
    assert!(
        log(&moved).contains(&format!("{hostname} leads to port 8081 now.")),
        "{moved:?}"
    );
    let domain = own().await?;
    assert_eq!(
        (domain.hostname, domain.port, domain.container_port),
        (hostname, 8081, Some(80))
    );
    assert!(
        machine.routes().contains("http://10.213.7.2:8081"),
        "{}",
        machine.routes()
    );
    assert!(findings().await?.is_empty());

    Ok(())
}

/// A dependency starts first, and its port comes first with it.
#[laravel::test(app = wiki::hub)]
async fn the_hubs_own_name_goes_where_its_container_port_is_published(app: Application) -> laravel::Result<()> {
    let (server, _) = home("container-port").await?;
    proxy_on(&server, None).await?;
    let blog = installed(&app, "Blog", "8080:80").await?;
    let own = async || {
        ServiceDomain::query()
            .filter(ServiceDomain::managed.eq(true))
            .first_or_fail()
            .await
    };
    let deployed = async |services: &str| -> laravel::Result<(String, i64, Option<i64>)> {
        blog.save_compose("ports", services).await?;
        let ended = blog.deploy().await?;
        until(async || Ok(Deployment::find_or_fail(ended.id).await?.runner.is_none())).await?;
        let ended = Deployment::find_or_fail(ended.id).await?;
        assert_eq!(ended.status, "succeeded", "{ended:?}");
        let own = own().await?;
        Ok((log(&ended).to_owned(), own.port, own.container_port))
    };
    let web = |ports: &str| format!("  web:\n    image: APP-web:latest\n    ports: [{ports}]\n");
    let beside_db = |ports: &str| {
        format!(
            "{}    depends_on: [db]\n  db:\n    image: APP-db:1\n    ports: ['5432:5432']\n",
            web(ports)
        )
    };
    let (_, port, _) = deployed(&web("'8080:80'")).await?;
    assert_eq!(port, 8080);
    let hostname = own().await?.hostname;

    let (said, port, container) = deployed(&beside_db("'8081:80'")).await?;
    assert_eq!((port, container), (8081, Some(80)), "{said}");
    assert!(said.contains(&format!("{hostname} leads to port 8081 now.")), "{said}");
    let (said, port, container) = deployed(&beside_db("'9000-9002:79-81'")).await?;
    assert_eq!((port, container), (9001, Some(80)), "in a range: {said}");

    // Nothing leads to 80 any more, and a range is all there is.
    let (said, port, container) = deployed(&web("'9100-9101:3000-3001'")).await?;
    assert_eq!((port, container), (9100, Some(3000)), "{said}");
    let nowhere = format!(
        "! {hostname} still leads to port 9100, where Blog no longer answers: whoever gets that port \
         answers under the name. It follows once Blog is deployed with a TCP port the proxy reaches."
    );
    assert!(!said.contains(&nowhere), "{said}");
    for ports in ["", "'9200:80/udp'", "'127.0.0.1:9200:80'"] {
        let (said, port, _) = deployed(&web(ports)).await?;
        assert_eq!(port, 9100, "{ports}");
        assert!(said.contains(&nowhere), "{ports}: {said}");
    }
    let (said, port, _) = deployed(&web("'8082:80'")).await?;
    assert_eq!(port, 8082, "{said}");

    Ok(())
}

/// Both of its ports are others at once, so only the part of the file is left to go by.
#[laravel::test(app = wiki::hub)]
async fn the_hubs_own_name_stays_with_its_part_of_the_file(app: Application) -> laravel::Result<()> {
    let (server, _) = home("own-part").await?;
    proxy_on(&server, None).await?;
    let blog = installed(&app, "Blog", "8080:80").await?;
    let deployed = async |services: &str| -> laravel::Result<(i64, Option<i64>)> {
        blog.save_compose("part", services).await?;
        let ended = blog.deploy().await?;
        until(async || Ok(Deployment::find_or_fail(ended.id).await?.runner.is_none())).await?;
        let ended = Deployment::find_or_fail(ended.id).await?;
        assert_eq!(ended.status, "succeeded", "{ended:?}");
        let own = ServiceDomain::query()
            .filter(ServiceDomain::managed.eq(true))
            .first_or_fail()
            .await?;
        Ok((own.port, own.container_port))
    };
    let part = |name: &str, image: &str, port: &str, more: &str| {
        format!("  {name}:\n    image: {image}\n    ports: ['{port}']\n{more}")
    };
    let web = |port: &str, needs: &str| {
        let needs = format!("    depends_on: [{needs}]\n");
        part("web", "APP-web:latest", port, &needs)
    };
    let db = part("db", "docker.io/library/postgres:17", "5432:5432", "");
    let admin = part("admin", "APP-admin:1", "9001:9001", "");

    // A new name doesn't go to the database either, though that starts first.
    assert_eq!(deployed(&(web("8080:80", "db") + &db)).await?, (8080, Some(80)));
    assert_eq!(deployed(&(web("8081:3000", "db") + &db)).await?, (8081, Some(3000)));
    let beside_both = web("8082:4000", "db, admin") + &db + &admin;
    assert_eq!(deployed(&beside_both).await?, (8082, Some(4000)));

    // One that an older hub led to the database comes back.
    ServiceDomain::query()
        .filter(ServiceDomain::managed.eq(true))
        .update()
        .port(5432)
        .container_port(5432)
        .await?;
    assert_eq!(deployed(&(web("8082:4000", "db") + &db)).await?, (8082, Some(4000)));
    assert_eq!(deployed(&db).await?, (5432, Some(5432)), "nothing else is left");

    Ok(())
}

/// Its file reads the port from a database of its project, which is on another server and goes away.
#[laravel::test(app = wiki::hub)]
async fn a_service_holds_the_port_it_was_deployed_with_when_a_variable_goes(app: Application) -> laravel::Result<()> {
    home("variable").await?;
    let nas = nas("variable").await?;
    let blog = installed(&app, "Blog", "${DB_MAIN_PORT:-8080}:80").await?;
    let project = Project::find_or_fail(blog.service.project_id).await?;
    let database = create!(Database {
        project: &project,
        server_id: Some(nas.id),
        name: "main",
        engine: "postgres",
        container: "main-abc123",
        port: 5433,
        database_name: Some("main"),
        username: Some("main"),
        password: Some("0123456789abcdef0123"),
    })
    .await?;
    let good = blog.deploy().await?;
    assert_eq!(good.status, "succeeded", "{good:?}");
    let notes = service("Notes", "").await?;
    let held = "Port 5433 on home belongs to Blog.";
    assert_eq!(against(&notes, 5433).await?.as_deref(), Some(held));

    database.delete().await?;
    assert_eq!(against(&notes, 5433).await?.as_deref(), Some(held));
    assert!(is_free(&notes, 8080).await?);

    // Stopped, it has let that port go: its file says another one now.
    let stop = deploys::start(&blog.service().await?, Action::Stop, blog.hub()).await?;
    assert_eq!(blog.ended(stop.id).await?.status, "succeeded");
    assert!(is_free(&notes, 5433).await?);

    Ok(())
}

/// Two forms are sent within the same seconds: the second one was checked before the first was saved.
#[laravel::test]
async fn a_port_another_name_got_meanwhile_is_refused_when_the_name_is_saved(app: Application) -> laravel::Result<()> {
    let (server, _) = home("meanwhile").await?;
    let proxy = proxy_on(&server, None).await?;
    let hub = app.config().section::<app::config::hub::Hub>().clone();
    let (blog, notes) = (service("Blog", "").await?, service("Notes", "").await?);
    let mine = name(&notes, &proxy, "mine.lan", 8090).await?;
    let attach = async |hostname: &str, port: i64| {
        let route = proxies::Attachment {
            hostname,
            protocol: Protocol::Http,
            scope: Scope::Lan,
            port,
            container_port: None,
            public_port: None,
            srv_service: None,
            proxied: false,
            managed: false,
            middlewares: &[],
            guard: None,
        };
        let target = proxies::Target::Service(&notes);
        Box::pin(proxies::attach(&hub, target, proxy.clone(), route)).await
    };
    let change = async |port: i64| {
        let to = proxies::Change {
            proxy: proxy.clone(),
            outside: None,
            port,
            container_port: None,
            public_port: None,
            srv_service: None,
            proxied: false,
            middlewares: None,
        };
        proxies::change(&hub, mine.clone(), to).await
    };

    assert!(attach("before.lan", 8080).await.is_ok());
    name(&blog, &proxy, "blog.lan", 8095).await?;
    let refusal = "Port 8095 on home belongs to Blog: its name blog.lan leads there.";
    let refused = attach("late.lan", 8095).await.expect_err("Blog has it");
    assert!(format!("{refused:?}").contains(refusal), "{refused:?}");
    let refused = change(8095).await.expect_err("Blog has it");
    assert!(format!("{refused:?}").contains(refusal), "{refused:?}");
    assert_eq!(ServiceDomain::find_or_fail(mine.id).await?.port, 8090);
    app.assert_database_missing("service_domains", json!({ "hostname": "late.lan" }))
        .await;
    assert!(change(8091).await.is_ok());
    assert_eq!(ServiceDomain::find_or_fail(mine.id).await?.port, 8091);

    Ok(())
}

/// Nobody has the port while the image comes, so a name can still get it.
#[laravel::test(app = wiki::hub)]
async fn a_port_taken_during_the_pull_ends_the_deploy_before_it_starts_anything(
    app: Application,
) -> laravel::Result<()> {
    let (server, _) = home("pull").await?;
    let proxy = proxy_on(&server, None).await?;
    let blog = installed(&app, "Blog", "8080:80").await?;
    let notes = service("Notes", "").await?;
    let deploy_beside = async |hostname: &str, port: i64| -> laravel::Result<Deployment> {
        let calls = blog.calls().len();
        blog.put("hold", "^pull");
        let started = deploys::start(&blog.service().await?, Action::Deploy, blog.hub()).await?;
        until(async || Ok(blog.calls()[calls..].iter().any(|call| call.starts_with("pull")))).await?;
        assert!(is_free(&notes, u16::try_from(port).unwrap()).await?);
        name(&notes, &proxy, hostname, port).await?;
        blog.take("hold");
        blog.ended(started.id).await
    };

    let failed = deploy_beside("notes.lan", 8080).await?;
    assert_eq!(failed.status, "failed", "{failed:?}");
    let refusal =
        "Port 8080 on home belongs to Notes: its name notes.lan leads there. Write 8081:80 under ports of web.";
    assert!(log(&failed).contains(refusal), "{failed:?}");
    assert!(
        blog.calls().iter().all(|call| !call.starts_with("start")),
        "{:?}",
        blog.calls()
    );
    assert!(blog.containers().is_empty(), "{:?}", blog.containers());

    // Another port is nobody's business.
    ServiceDomain::query().delete().await?;
    let good = deploy_beside("other.lan", 8090).await?;
    assert_eq!(good.status, "succeeded", "{good:?}");

    Ok(())
}

/// Both rows are older than the rule that keeps two services off one port.
#[laravel::test]
async fn who_has_a_port_on_one_address_leaves_its_holder_the_others(_app: Application) -> laravel::Result<()> {
    home("addresses").await?;
    stopped("Blog", &publishing("0.0.0.0:8080:80")).await?;
    let notes = service("Notes", &publishing("127.0.0.1:8080:80")).await?;
    let garden = service("Garden", "").await?;
    let refusals = async |service: &Service, port: &str| {
        let mut service = service.clone();
        service.compose = publishing(port);
        proxy_ports::refusals(&service, &service.stack()?).await
    };
    assert!(refusals(&garden, "8080:80").await?[0].starts_with(STOPPED));

    did(&notes, "deploy", "succeeded").await?;
    assert!(refusals(&garden, "8080:80").await?[0].starts_with(STOPPED));
    assert!(refusals(&garden, "127.0.0.1:8080:80").await?[0].starts_with("Port 8080 on home belongs to Notes."));
    assert!(refusals(&notes, "127.0.0.1:8080:80").await?.is_empty(), "its own");
    assert!(
        refusals(&notes, "8080:80").await?[0].starts_with(STOPPED),
        "it never had that one"
    );

    Ok(())
}

#[laravel::test]
async fn a_stopped_service_saved_on_one_address_frees_the_others(_app: Application) -> laravel::Result<()> {
    home("narrower").await?;
    let mut wide = stopped("Wide", &publishing("0.0.0.0:8500:80")).await?;
    let other = service("Other", "").await?;
    let refusals = async |port: &str| {
        let mut other = other.clone();
        other.compose = publishing(port);
        proxy_ports::refusals(&other, &other.stack()?).await
    };

    assert_eq!(refusals("8500:80").await?.len(), 1);
    update!(wide {
        compose: publishing("127.0.0.1:8500:80")
    })
    .await?;
    assert!(refusals("8500:80").await?.is_empty());
    assert_eq!(refusals("127.0.0.1:8500:80").await?.len(), 1);

    Ok(())
}

/// The history keeps ten deploys, and the hub reads who has a port from it.
#[laravel::test]
async fn a_port_is_still_held_after_ten_refused_deploys(_app: Application) -> laravel::Result<()> {
    home("trimmed").await?;
    let mut blog = service("Blog", &publishing("8080:80")).await?;
    let ended = async |blog: &Service, action: &str, status: &str, changed: Option<bool>| {
        create!(Deployment {
            service: blog,
            action,
            status,
            changed,
        })
        .await
    };
    // From before the hub noted a file or an image.
    ended(&blog, "deploy", "succeeded", None).await?;
    ended(&blog, "stop", "succeeded", None).await?;
    ended(&blog, "remove", "failed", Some(true)).await?;
    for _ in 0..10 {
        ended(&blog, "deploy", "failed", Some(false)).await?;
    }
    rollbacks::trim(&blog).await?;

    let notes = service("Notes", "").await?;
    assert_eq!(against(&notes, 8080).await?.as_deref(), Some(STOPPED));
    update!(blog {
        compose: publishing("8081:80")
    })
    .await?;
    assert!(is_free(&notes, 8080).await?, "it is known to be stopped");

    Ok(())
}

/// The proxy opens 80 and 443 and its DNS server 53, which somebody may have who only rests.
#[laravel::test]
async fn a_proxy_and_its_dns_server_take_no_port_of_a_stopped_service(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (server, machine) = home("newcomer").await?;
    let mut shop = stopped("Shop", &publishing("0.0.0.0:443:443")).await?;
    let install = async || {
        app.post("/proxies")
            .with_cookies_from(&session)
            .from("/proxies")
            .json(json!({ "server": server.uuid }))
            .await
    };
    let stopped_with = |port: &str| {
        format!(
            "Port {port} on home belongs to Shop. Shop is stopped and keeps the port until you change it there or delete Shop."
        )
    };

    install()
        .await
        .assert_invalid_messages(&[("install", stopped_with("443").as_str())]);
    app.assert_database_count("proxies", 0).await;
    assert_eq!(machine.commands(), "", "nothing was changed there");
    update!(shop {
        compose: publishing("8443:443")
    })
    .await?;
    install().await.assert_redirect();
    let mut proxy = Proxy::query().first_or_fail().await?;
    assert_eq!(proxy.status, "running", "{proxy:?}");

    let set_dns = async |proxy: &Proxy| {
        app.put(format!("/local-dns/{}", proxy.uuid))
            .with_cookies_from(&session)
            .from("/local-dns")
            .json(json!({ "dns": true }))
            .await
    };
    update!(proxy {
        lan_address: Some("192.168.1.5")
    })
    .await?;
    update!(shop {
        compose: publishing("192.168.1.5:53:53/udp")
    })
    .await?;
    did(&shop, "deploy", "succeeded").await?;
    did(&shop, "stop", "succeeded").await?;
    set_dns(&proxy)
        .await
        .assert_invalid_messages(&[("dns", stopped_with("53/udp").as_str())]);
    assert!(!Proxy::find_or_fail(proxy.id).await?.dns);
    // It listens on two addresses, and this is neither.
    update!(shop {
        compose: publishing("127.0.0.1:53:53/udp")
    })
    .await?;
    did(&shop, "deploy", "succeeded").await?;
    set_dns(&proxy).await.assert_redirect();
    assert!(Proxy::find_or_fail(proxy.id).await?.dns);

    // On from the start, it comes to a home address together with the proxy.
    let set_lan = async |address: &str| {
        app.put(format!("/proxies/{}", proxy.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .json(json!({ "lan_address": address }))
            .await
    };
    let lan_address =
        async || -> laravel::Result<Option<String>> { Ok(Proxy::find_or_fail(proxy.id).await?.lan_address) };
    update!(shop {
        compose: publishing("192.168.1.6:53:53/udp")
    })
    .await?;
    did(&shop, "deploy", "succeeded").await?;
    did(&shop, "stop", "succeeded").await?;
    set_lan("192.168.1.6")
        .await
        .assert_invalid_messages(&[("lan_address", stopped_with("53/udp").as_str())]);
    assert_eq!(lan_address().await?.as_deref(), Some("192.168.1.5"));
    set_lan("192.168.1.7").await.assert_redirect().assert_valid(&[]);
    assert_eq!(lan_address().await?.as_deref(), Some("192.168.1.7"));
    Proxy::query().update().dns(false).await?;
    set_lan("192.168.1.6").await.assert_redirect().assert_valid(&[]);
    assert_eq!(
        lan_address().await?.as_deref(),
        Some("192.168.1.6"),
        "without a DNS server"
    );

    Ok(())
}

/// Its raw LAN names go to a new address with the proxy.
#[laravel::test]
async fn a_proxys_new_lan_address_takes_no_port_of_a_stopped_service(app: Application) -> laravel::Result<()> {
    let session = unlocked(&app).await?;
    let (server, _) = home("lan-address").await?;
    let mut proxy = proxy_on(&server, Some("192.168.1.7")).await?;
    update!(proxy { dns: false }).await?;
    stopped("Game", &publishing("192.168.1.5:25565:25565")).await?;
    let notes = service("Notes", "").await?;
    let raw = async |hostname: &str, scope: &str, public_port: i64| {
        create!(ServiceDomain {
            service_id: Some(notes.id),
            proxy: &proxy,
            hostname,
            protocol: "tcp",
            scope,
            port: 9000,
            public_port,
        })
        .await
    };
    raw("near.lan", "lan", 25566).await?;
    let mut far = raw("far.lan", "lan", 25565).await?;
    let set_lan = async |address: &str| {
        app.put(format!("/proxies/{}", proxy.uuid))
            .with_cookies_from(&session)
            .from("/proxies")
            .json(json!({ "lan_address": address }))
            .await
    };
    let lan_address =
        async || -> laravel::Result<Option<String>> { Ok(Proxy::find_or_fail(proxy.id).await?.lan_address) };

    let refusal = "Port 25565 on home belongs to Game. Game is stopped and keeps the port until you change it \
                   there or delete Game. The proxy needs it there for far.lan.";
    set_lan("192.168.1.5")
        .await
        .assert_invalid_messages(&[("lan_address", refusal)]);
    assert_eq!(lan_address().await?.as_deref(), Some("192.168.1.7"));
    set_lan("192.168.1.6").await.assert_redirect().assert_valid(&[]);
    assert_eq!(lan_address().await?.as_deref(), Some("192.168.1.6"));

    // One inside WireGuard alone never comes to the home network.
    update!(far { scope: "internal" }).await?;
    set_lan("192.168.1.5").await.assert_redirect().assert_valid(&[]);
    assert_eq!(lan_address().await?.as_deref(), Some("192.168.1.5"));

    Ok(())
}

/// One that failed keeps its port like one that runs, but never against one that runs.
#[laravel::test(app = wiki::hub)]
async fn a_running_service_comes_before_one_that_failed_later(app: Application) -> laravel::Result<()> {
    home("failed-later").await?;
    let notes = installed(&app, "Notes", "8080:80").await?;
    assert_eq!(notes.deploy().await?.status, "succeeded");
    let blog = installed(&app, "Blog", "8081:80").await?;
    let mut later = blog.deploy().await?;
    assert_eq!(later.status, "succeeded");
    // As if the hub had taken the port for both, which it did before it refused that.
    let same = later.compose.clone().unwrap().replace("8081:", "8080:");
    update!(later { compose: Some(same) }).await?;
    blog.image("web");
    blog.put("fail", "^start");
    let failed = blog.deploy().await?;
    assert_eq!(
        (failed.status.as_str(), failed.changed),
        ("failed", Some(true)),
        "neither the new nor the old one started: {failed:?}"
    );

    notes.image("web");
    let good = notes.deploy().await?;
    assert_eq!(good.status, "succeeded", "{good:?}");
    assert!(!log(&good).contains("belongs to"), "{good:?}");

    Ok(())
}
