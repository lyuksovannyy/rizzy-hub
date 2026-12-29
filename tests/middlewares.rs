//! What stands in front of a name, and the sign-in in the same form. A stand-in for `ssh` plays the
//! servers, another one Authentik.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app::config::hub::Hub;
use app::models::{
    AuthentikSetup, Deployment, DomainMiddleware, Middleware, Project, Proxy, Server, Service, ServiceDomain,
    SetupState, User,
};
use app::support::proxy_ports::{self, Severity};
use app::support::{authentik_setup, guards, proxies};
use hub_ops::Stack;
use laravel::db::{self, col, values};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

mod fake_authentik;
mod fake_ssh;
mod overtaker;

use fake_authentik::{FakeAuthentik, fake};
use fake_ssh::FakeServer;
use overtaker::Overtaker;

/// Where everything that is served here leads.
const APP: &str = "http://10.213.7.2:8080";

struct Lab {
    hub: Hub,
    itself: Arc<FakeAuthentik>,
    machine: FakeServer,
    proxy: Proxy,
    authentik: Service,
    blog: Service,
    session: TestResponse,
    /// What the proxy calls the middlewares made here that decide who gets in.
    access: Mutex<Vec<String>>,
}

/// `test` keeps the servers of tests that run at the same time apart.
async fn lab(app: &Application, test: &str) -> laravel::Result<Lab> {
    let itself = fake(app);
    let machine = FakeServer::new(&format!("home-{test}.middlewares.test"));
    let server = create!(Server {
        name: "home",
        host: &machine.host,
        port: 22,
        username: "podman",
        public_key: "",
        wg_address: Some("10.213.7.2"),
        wg_endpoint: Some("203.0.113.7"),
    })
    .await?;
    let proxy = create!(Proxy {
        server: &server,
        lan_address: Some("192.168.1.5"),
    })
    .await?;
    let project = create!(Project { name: "Installed apps" }).await?;
    let service = async |name: &str, compose: &str| {
        create!(Service {
            project: &project,
            server_id: Some(server.id),
            name,
            app_name: format!("{}-abc123", name.to_lowercase()),
            compose,
            env: Some("ROOT_URL=https://auth.example.com/\n"),
            status: "running",
        })
        .await
    };
    let authentik = service(
        "Authentik",
        "services:\n  server:\n    image: ghcr.io/goauthentik/server:2026.11.0\n    command: server\n    ports: ['9000:9000']\n",
    )
    .await?;
    let blog = service(
        "Blog",
        "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['8080:80']\n",
    )
    .await?;
    let mut setup = AuthentikSetup::of(&authentik).await?;
    update!(setup {
        state: SetupState::Ready,
        admin_uuid: Some("0c9d6f3e-admin"),
        failure: None,
    })
    .await?;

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
    let session = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;

    Ok(Lab {
        hub: app.config().section::<Hub>().clone(),
        itself,
        machine,
        proxy,
        authentik,
        blog,
        session,
        access: Mutex::default(),
    })
}

impl Lab {
    async fn post(&self, app: &Application, path: &str, form: Value) -> TestResponse {
        app.post(path)
            .with_cookies_from(&self.session)
            .from("/middlewares")
            .json(form)
            .await
    }

    async fn put(&self, app: &Application, path: &str, form: Value) -> TestResponse {
        app.put(path)
            .with_cookies_from(&self.session)
            .from("/middlewares")
            .json(form)
            .await
    }

    async fn make(&self, app: &Application, form: Value) -> laravel::Result<Middleware> {
        let name = form["name"].as_str().unwrap().to_owned();
        self.post(app, "/middlewares", form)
            .await
            .assert_redirect_to("/middlewares");
        let made = Middleware::query()
            .filter(Middleware::name.eq(name))
            .first_or_fail()
            .await?;
        if ["ip_allow", "basic_auth"].contains(&made.kind.as_str()) {
            self.access.lock().unwrap().push(format!("mw-{}", made.id));
        }

        Ok(made)
    }

    async fn office(&self, app: &Application) -> laravel::Result<Middleware> {
        self.make(
            app,
            json!({ "name": "Office", "kind": "ip_allow", "sources": ["192.168.1.0/24"] }),
        )
        .await
    }

    async fn family(&self, app: &Application) -> laravel::Result<Middleware> {
        let users = json!([{ "name": "egor", "password": "correct-horse" }]);
        self.make(app, json!({ "name": "Family", "kind": "basic_auth", "users": users }))
            .await
    }

    /// Adds a name to the service, or an outside route to the very same place.
    async fn add(&self, app: &Application, hostname: &str, outside: bool, mut form: Value) -> TestResponse {
        form["hostname"] = json!(hostname);
        form["protocol"] = json!("http");
        let path = if outside {
            form["target"] = json!("10.213.7.2:8080");
            format!("/proxies/{}/routes", self.proxy.uuid)
        } else {
            form["port"] = json!("8080:80");
            format!("/services/{}/domains", self.blog.uuid)
        };
        self.post(app, &path, form).await
    }

    async fn added(&self, app: &Application, hostname: &str, form: Value) -> laravel::Result<ServiceDomain> {
        self.add(app, hostname, false, form).await.assert_redirect();

        named(hostname).await
    }

    /// Saves the form of a name as it is, but for `form`.
    async fn edit(&self, app: &Application, domain: &ServiceDomain, mut form: Value) -> TestResponse {
        match &domain.target_host {
            Some(host) => form["target"] = json!(format!("{host}:{}", domain.port)),
            None => form["port"] = json!("8080:80"),
        }
        self.put(app, &format!("/service-domains/{}", domain.uuid), form).await
    }

    async fn flashed(&self, app: &Application, key: &str) -> String {
        let page = app.get("/middlewares").with_cookies_from(&self.session).await;
        let page = json!(page.assert_inertia().page());

        page["flash"][key].as_str().unwrap_or_default().to_owned()
    }

    /// Whether the first host of `/hosts` and of the service's page wait for the proxy to take what
    /// stands in front of them.
    async fn waits(&self, app: &Application) -> [bool; 2] {
        let hosts = app.get("/hosts").with_cookies_from(&self.session).await;
        let hosts = json!(hosts.assert_inertia().page().props["hosts"]);
        let path = format!("/services/{}?tab=domains", self.blog.uuid);
        let service = app.get(&path).with_cookies_from(&self.session).await;
        let service = json!(service.assert_inertia().page().props["domains"]);

        [hosts, service].map(|rows| rows[0]["middlewares_pending"].as_bool().expect("a row"))
    }

    fn router(&self, domain: &ServiceDomain) -> Vec<String> {
        chain(&self.machine.routes(), &format!("domain-{}", domain.id))
    }

    fn unheard(&self, hostnames: &[&str]) {
        *self.itself.unheard.lock().unwrap() = hostnames.iter().map(|name| (*name).to_owned()).collect();
    }

    async fn push(&self) -> laravel::Result<Result<String, String>> {
        proxies::sync(&self.hub, &mut self.proxy.clone()).await
    }

    /// Whether anybody at all gets to the app through this name.
    fn is_open(&self, domain: &ServiceDomain) -> bool {
        self.opens(&self.machine.routes(), domain.id)
    }

    /// Whether these routes ask nobody who they are. Not every middleware does.
    fn opens(&self, routes: &str, domain: u64) -> bool {
        let name = format!("domain-{domain}");
        let access = self.access.lock().unwrap();
        let asks = |acts: &String| *acts == format!("{name}-sign-in") || access.contains(acts);

        servers(routes, &name).contains(APP) && !chain(routes, &name).iter().any(asks)
    }

    async fn until_asked(&self, domain: &ServiceDomain) {
        let sign_in = format!("domain-{}-sign-in", domain.id);
        for _ in 0..200 {
            if self.router(domain).contains(&sign_in) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "{} never asked for a sign-in: {}",
            domain.hostname,
            self.machine.routes()
        );
    }
}

async fn named(hostname: &str) -> laravel::Result<ServiceDomain> {
    ServiceDomain::query()
        .filter(ServiceDomain::hostname.eq(hostname))
        .first_or_fail()
        .await
}

/// The part of the proxy's file about one router or service, which YAML indents under its name.
fn block<'a>(routes: &'a str, section: &str, name: &str) -> &'a str {
    let Some((_, http)) = routes.split_once("http:\n") else {
        return "";
    };
    let Some((_, section)) = http.split_once(&format!("  {section}:\n")) else {
        return "";
    };
    let Some((_, block)) = section.split_once(&format!("    {name}:\n")) else {
        return "";
    };
    let end = block
        .match_indices('\n')
        .find(|(at, _)| !block[at + 1..].starts_with("     "))
        .map_or(block.len(), |(at, _)| at);

    &block[..end]
}

/// What acts on the requests of one name, in order.
fn chain(routes: &str, name: &str) -> Vec<String> {
    let router = block(routes, "routers", name);
    let Some((_, list)) = router.split_once("middlewares:\n") else {
        return Vec::new();
    };

    list.lines()
        .map_while(|line| line.trim_start().strip_prefix("- "))
        .map(str::to_owned)
        .collect()
}

fn servers<'a>(routes: &'a str, name: &str) -> &'a str {
    block(routes, "services", name)
}

#[laravel::test]
async fn what_a_person_makes_is_listed_without_its_passwords(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "listed").await?;
    lab.office(&app).await?;
    let family = lab.family(&app).await?;
    let stored = family.options.reveal().expect("readable");
    assert!(
        stored.contains("$2b$08$") && !stored.contains("correct-horse"),
        "{stored}"
    );
    let hash = serde_json::from_str::<Value>(&stored)?["users"][0]["hash"].clone();
    assert!(bcrypt::verify("correct-horse", hash.as_str().unwrap()).unwrap());
    let raw: String = db::table("middlewares")
        .filter(col("id").eq(family.id))
        .value("options")
        .await?
        .expect("options");
    assert!(!raw.contains("$2b$"), "encrypted");

    let page = app.get("/middlewares").with_cookies_from(&lab.session).await;
    let page = page.assert_inertia();
    page.component("Middlewares/Index")
        .has_count("middlewares", 4)
        .equals("middlewares.0.value", "builtin:security-headers")
        .equals("middlewares.2.name", "Family")
        .equals("middlewares.2.options", json!({ "users": [{ "name": "egor" }] }))
        .equals("middlewares.3.summary", "Lets in 192.168.1.0/24")
        .equals("middlewares.3.options.sources.0", "192.168.1.0/24");
    assert!(!json!(page.page()).to_string().contains("$2b$"));

    let choices = app
        .get("/middleware-choices")
        .with_cookies_from(&lab.session)
        .await
        .assert_ok()
        .json();
    assert_eq!(choices["installs"][0]["name"], "Authentik");
    assert_eq!(choices["installs"][0]["blocked"], Value::Null);
    assert_eq!(choices["middlewares"].as_array().unwrap().len(), 4);
    assert_eq!(choices["middlewares"][3]["needs_visitors"], true);
    assert!(!choices.to_string().contains("$2b$"));

    Ok(())
}

#[laravel::test]
async fn options_that_would_not_work_are_refused_at_their_field(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "refused").await?;
    lab.office(&app).await?;
    for (form, field) in [
        (json!({ "name": "office", "kind": "compress" }), "kind"),
        (
            json!({ "name": "office", "kind": "ip_allow", "sources": ["10.0.0.1"] }),
            "name",
        ),
        (
            json!({ "name": "Compression", "kind": "ip_allow", "sources": ["10.0.0.1"] }),
            "name",
        ),
        (
            json!({ "name": "A", "kind": "ip_allow", "sources": ["nas.lan"] }),
            "sources",
        ),
        (json!({ "name": "A", "kind": "ip_allow" }), "sources"),
        (
            json!({ "name": "A", "kind": "basic_auth", "users": [{ "name": "egor" }] }),
            "users.0.password",
        ),
        (
            json!({ "name": "A", "kind": "basic_auth", "users": [{ "name": "egor", "password": "short" }] }),
            "users.0.password",
        ),
        (json!({ "name": "A", "kind": "rate_limit", "average": 10 }), "burst"),
        (
            json!({ "name": "A", "kind": "redirect", "to": "path", "target": "admin" }),
            "target",
        ),
        (
            json!({ "name": "A", "kind": "strip_prefix", "paths": ["api"] }),
            "paths",
        ),
        (
            json!({ "name": "A", "kind": "request_headers", "headers": [{ "name": "X-Forwarded-For", "value": "1" }] }),
            "headers.0.name",
        ),
    ] {
        lab.post(&app, "/middlewares", form)
            .await
            .assert_invalid_messages(&[(field, "")]);
    }
    app.assert_database_count("middlewares", 1).await;

    Ok(())
}

#[laravel::test]
async fn names_get_middlewares_and_keep_them_through_an_edit_that_says_nothing(
    app: Application,
) -> laravel::Result<()> {
    let lab = lab(&app, "names").await?;
    let (office, family) = (lab.office(&app).await?, lab.family(&app).await?);
    let picks = json!({ "middlewares": ["builtin:compress", family.uuid, office.uuid] });
    let service = lab.added(&app, "blog.lan", picks.clone()).await?;
    lab.add(&app, "nas.example.com", true, picks).await.assert_redirect();
    let outside = named("nas.example.com").await?;

    let order = [
        format!("mw-{}", office.id),
        format!("mw-{}", family.id),
        "mw-compress".to_owned(),
    ];
    for domain in [&service, &outside] {
        assert_eq!(lab.router(domain), order, "{}", lab.machine.routes());
    }
    let sent = lab.machine.routes() + &lab.machine.commands();
    assert!(
        sent.contains("secrets.yml") && !sent.contains("$2b$"),
        "no hash in an argument"
    );

    for domain in [&service, &outside] {
        lab.edit(&app, domain, json!({})).await.assert_redirect();
        assert_eq!(lab.router(domain), order);
        lab.edit(&app, domain, json!({ "middlewares": [office.uuid] }))
            .await
            .assert_redirect();
        assert_eq!(lab.router(domain), order[..1]);
        lab.edit(&app, domain, json!({ "middlewares": [] }))
            .await
            .assert_redirect();
        assert!(lab.router(domain).is_empty() && lab.is_open(domain));
    }

    let hosts = app.get("/hosts").with_cookies_from(&lab.session).await;
    hosts.assert_inertia().equals("hosts.0.middlewares", json!([]));

    Ok(())
}

#[laravel::test]
async fn what_does_not_go_together_is_refused(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "together").await?;
    let (office, family) = (lab.office(&app).await?, lab.family(&app).await?);
    let circle = lab
        .make(
            &app,
            json!({ "name": "Moved", "kind": "redirect", "to": "host", "target": "nas.example.com" }),
        )
        .await?;

    for (form, message) in [
        (
            json!({ "middlewares": [family.uuid], "authentik": lab.authentik.uuid }),
            "not both",
        ),
        (
            json!({ "middlewares": [office.uuid], "proxied": true }),
            "only Cloudflare's addresses",
        ),
        (json!({ "middlewares": [circle.uuid] }), "round in a circle"),
        (json!({ "middlewares": [lab.blog.uuid] }), "removed meanwhile"),
        (json!({ "middlewares": ["builtin:forward-auth"] }), "removed meanwhile"),
    ] {
        lab.add(&app, "nas.example.com", true, form)
            .await
            .assert_invalid_messages(&[("middlewares", message)]);
    }
    let raw = json!({
        "hostname": "play.example.com", "protocol": "tcp", "target": "10.213.7.2:25565", "middlewares": [office.uuid],
    });
    lab.post(&app, &format!("/proxies/{}/routes", lab.proxy.uuid), raw)
        .await
        .assert_invalid_messages(&[("middlewares", "Only HTTPS names")]);
    app.assert_database_count("service_domains", 0).await;

    // One that has it can't become the place it leads to.
    let blog = lab
        .added(&app, "blog.lan", json!({ "middlewares": [circle.uuid] }))
        .await?;
    let path = format!("/middlewares/{}", circle.uuid);
    let there = json!({ "name": "Moved", "kind": "redirect", "to": "host", "target": "Blog.lan." });
    lab.put(&app, &path, there)
        .await
        .assert_invalid_messages(&[("target", "round in a circle")]);

    // Nor can a place it leads to by way of others.
    let back = lab
        .make(
            &app,
            json!({ "name": "Back", "kind": "redirect", "to": "host", "target": "blog.lan" }),
        )
        .await?;
    let on = lab
        .make(
            &app,
            json!({ "name": "On", "kind": "redirect", "to": "host", "target": "old.lan" }),
        )
        .await?;
    lab.added(&app, "old.lan", json!({ "middlewares": [back.uuid] }))
        .await?;
    lab.add(&app, "nas.example.com", true, json!({ "middlewares": [on.uuid] }))
        .await
        .assert_invalid_messages(&[("middlewares", "sends visitors to old.lan, and that sends them back")]);
    let there = json!({ "name": "Moved", "kind": "redirect", "to": "host", "target": "old.lan" });
    lab.put(&app, &path, there)
        .await
        .assert_invalid_messages(&[("target", "round in a circle")]);

    // The automatic connection doesn't put Authentik on top of a password either.
    lab.edit(&app, &blog, json!({ "middlewares": [family.uuid] }))
        .await
        .assert_redirect();
    let refusal = guards::unanswered(&lab.hub, &blog, &lab.authentik).await?;
    assert!(refusal.expect("a reason").contains("password of Family"));

    Ok(())
}

#[laravel::test]
async fn an_edit_reaches_every_proxy_that_uses_it(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "pushed").await?;
    let (office, family) = (lab.office(&app).await?, lab.family(&app).await?);
    let blog = lab
        .added(&app, "blog.lan", json!({ "middlewares": [office.uuid, family.uuid] }))
        .await?;
    let path = format!("/middlewares/{}", office.uuid);
    let form = |source: &str| json!({ "name": "Office", "kind": "ip_allow", "sources": [source] });
    lab.put(&app, &path, form("10.8.0.0/24")).await.assert_redirect();
    assert!(lab.machine.routes().contains("10.8.0.0/24"));

    lab.machine.refuses_routes();
    lab.put(&app, &path, form("10.9.0.0/24")).await.assert_redirect();
    let said = lab.flashed(&app, "error").await;
    assert!(said.contains("The proxy on home didn't confirm it"), "{said}");
    lab.machine.takes_routes();

    // The same once more, now that the proxy answers. Nothing about the options changes.
    assert!(!lab.machine.routes().contains("10.9.0.0/24"));
    lab.put(&app, &path, form("10.9.0.0/24")).await.assert_redirect();
    assert_eq!(lab.flashed(&app, "toast").await, "Office saved.");
    assert!(lab.machine.routes().contains("10.9.0.0/24"));

    // Nobody has to save it again either.
    lab.machine.refuses_routes();
    lab.put(&app, &path, form("10.10.0.0/24")).await.assert_redirect();
    lab.machine.takes_routes();
    app.tick("reopen-guards").await?;
    assert!(lab.machine.routes().contains("10.10.0.0/24"));

    // A password that isn't typed again stays; another user needs one.
    let before = family.options.reveal();
    let path = format!("/middlewares/{}", family.uuid);
    let users = |users: Value| json!({ "name": "Family", "kind": "basic_auth", "users": users });
    lab.put(&app, &path, users(json!([{ "name": "egor", "password": "" }])))
        .await
        .assert_redirect();
    assert_eq!(Middleware::find_or_fail(family.id).await?.options.reveal(), before);
    lab.put(&app, &path, users(json!([{ "name": "egor" }, { "name": "anna" }])))
        .await
        .assert_invalid_messages(&[("users.1.password", "")]);

    // Under another name it is the same user; a new one can't take over what that one had.
    let hash = |of: &Middleware| {
        let stored: Value = serde_json::from_str(&of.options.reveal().unwrap()).unwrap();
        stored["users"][0].clone()
    };
    let old = hash(&family)["hash"].clone();
    lab.put(
        &app,
        &path,
        users(json!([{ "was": "egor", "name": "Egor", "password": "" }, { "name": "egor" }])),
    )
    .await
    .assert_invalid_messages(&[("users.1.password", "")]);
    lab.put(
        &app,
        &path,
        users(json!([{ "was": "egor", "name": "Egor", "password": "" }])),
    )
    .await
    .assert_redirect();
    let renamed = hash(&Middleware::find_or_fail(family.id).await?);
    assert_eq!(renamed, json!({ "name": "Egor", "hash": old }));

    app.delete(&path)
        .with_cookies_from(&lab.session)
        .from("/middlewares")
        .await
        .assert_redirect();
    let said = lab.flashed(&app, "error").await;
    assert!(said.contains("Family stands in front of blog.lan"), "{said}");
    app.assert_model_exists(&family).await;

    // It goes with the name, and then nothing holds it.
    blog.delete().await?;
    app.assert_database_count("domain_middlewares", 0).await;
    app.delete(&path)
        .with_cookies_from(&lab.session)
        .from("/middlewares")
        .await
        .assert_redirect();
    app.assert_database_count("middlewares", 1).await;

    Ok(())
}

#[laravel::test]
async fn a_lost_access_rule_closes_its_name(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "lost").await?;
    let office = lab.office(&app).await?;
    let paths = lab
        .make(
            &app,
            json!({ "name": "Api", "kind": "strip_prefix", "paths": ["/api"] }),
        )
        .await?;
    let blog = lab
        .added(
            &app,
            "blog.lan",
            json!({ "middlewares": [office.uuid, "builtin:compress"] }),
        )
        .await?;
    let wiki = lab
        .added(&app, "wiki.lan", json!({ "middlewares": [paths.uuid] }))
        .await?;

    // As after APP_KEY changed.
    db::table("middlewares").update(values! { options: "nonsense" }).await?;
    let notes = lab.push().await?.unwrap();
    assert!(
        notes.contains("! blog.lan answers 503") && notes.contains("Office"),
        "{notes}"
    );
    assert!(notes.contains("! wiki.lan goes without its middleware, Api"), "{notes}");
    let routes = lab.machine.routes();
    let blog_name = format!("domain-{}", blog.id);
    assert!(servers(&routes, &blog_name).contains("servers: []"), "{routes}");
    assert!(chain(&routes, &blog_name).is_empty());
    assert!(servers(&routes, &format!("domain-{}", wiki.id)).contains(APP));

    app.get("/middlewares")
        .with_cookies_from(&lab.session)
        .await
        .assert_inertia()
        .equals("middlewares.3.name", "Office")
        .equals("middlewares.3.readable", false);
    let mended = json!({ "name": "Office", "kind": "ip_allow", "sources": ["10.8.0.0/24"] });
    lab.put(&app, &format!("/middlewares/{}", office.uuid), mended)
        .await
        .assert_redirect();
    assert_eq!(lab.router(&blog), [format!("mw-{}", office.id), "mw-compress".into()]);

    // One this version doesn't know counts as a rule about who gets in.
    create!(DomainMiddleware {
        service_domain_id: wiki.id,
        middleware_id: None,
        builtin: Some("geo-block".to_owned()),
    })
    .await?;
    lab.push().await?.unwrap();
    assert!(servers(&lab.machine.routes(), &format!("domain-{}", wiki.id)).contains("servers: []"));

    Ok(())
}

#[laravel::test]
async fn a_rule_the_proxy_did_not_take_is_said_to_be_missing(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "missed").await?;
    let office = lab.office(&app).await?;
    let blog = lab.added(&app, "blog.lan", json!({})).await?;
    lab.machine.refuses_routes();
    lab.edit(&app, &blog, json!({ "middlewares": [office.uuid] }))
        .await
        .assert_redirect();
    let said = lab.flashed(&app, "error").await;
    assert!(
        said.contains("Saved, but the proxy didn't take it: anyone can still reach it."),
        "{said}"
    );
    assert!(lab.is_open(&blog));
    assert_eq!(lab.waits(&app).await, [true, true], "both lists say it isn't in force");

    // It still doesn't on the second try, and nobody claims that all is well.
    lab.edit(&app, &blog, json!({ "middlewares": [office.uuid] }))
        .await
        .assert_redirect();
    let said = lab.flashed(&app, "error").await;
    assert!(said.contains("anyone may still reach it"), "{said}");

    lab.machine.takes_routes();
    lab.edit(&app, &blog, json!({ "middlewares": [office.uuid] }))
        .await
        .assert_redirect();
    assert_eq!(lab.router(&blog), [format!("mw-{}", office.id)]);
    assert_eq!(lab.waits(&app).await, [false, false]);
    lab.edit(&app, &blog, json!({ "middlewares": [office.uuid] }))
        .await
        .assert_redirect();
    let said = lab.flashed(&app, "toast").await;
    assert!(said.contains("already was as you set it"), "{said}");

    Ok(())
}

#[laravel::test]
async fn a_rule_the_proxy_did_not_take_is_sent_again_by_itself(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "again").await?;
    let (office, family) = (lab.office(&app).await?, lab.family(&app).await?);
    let blog = lab.added(&app, "blog.lan", json!({})).await?;
    let wiki = lab
        .added(&app, "wiki.lan", json!({ "middlewares": [family.uuid] }))
        .await?;

    lab.machine.goes_down();
    lab.edit(&app, &blog, json!({ "middlewares": [office.uuid] }))
        .await
        .assert_redirect();
    app.tick("reopen-guards").await?;
    assert!(lab.is_open(&blog));
    // The one that was there before is not in doubt.
    assert_eq!(lab.waits(&app).await, [true, true]);
    let hosts = app.get("/hosts").with_cookies_from(&lab.session).await;
    hosts
        .assert_inertia()
        .equals("hosts.1.hostname", "wiki.lan")
        .equals("hosts.1.middlewares_pending", false);

    lab.machine.comes_back();
    app.tick("reopen-guards").await?;
    assert_eq!(lab.router(&blog), [format!("mw-{}", office.id)]);
    assert_eq!(lab.waits(&app).await, [false, false]);

    // One that is taken off is not left standing.
    lab.machine.goes_down();
    lab.edit(&app, &wiki, json!({ "middlewares": [] }))
        .await
        .assert_redirect();
    lab.machine.comes_back();
    app.tick("reopen-guards").await?;
    assert!(lab.router(&wiki).is_empty());

    // A proxy that has everything is left alone.
    let synced = Proxy::find_or_fail(lab.proxy.id).await?.synced_at;
    app.tick("reopen-guards").await?;
    assert_eq!(Proxy::find_or_fail(lab.proxy.id).await?.synced_at, synced);

    Ok(())
}

/// The value of a header is often a key: it goes in and never comes out again.
#[laravel::test]
async fn header_values_never_come_back(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "keys").await?;
    let keys = lab
        .make(
            &app,
            json!({ "name": "Keys", "kind": "request_headers", "headers": [
                { "name": "X-Api-Key", "value": "TOP-SECRET" }, { "name": "X-Debug" },
            ] }),
        )
        .await?;
    let page = app.get("/middlewares").with_cookies_from(&lab.session).await;
    let page = page.assert_inertia();
    page.equals("middlewares.2.name", "Keys").equals(
        "middlewares.2.options.headers",
        json!([{ "name": "X-Api-Key", "has_value": true }, { "name": "X-Debug", "has_value": false }]),
    );
    assert!(!json!(page.page()).to_string().contains("TOP-SECRET"));
    let choices = app.get("/middleware-choices").with_cookies_from(&lab.session).await;
    assert!(!choices.assert_ok().json().to_string().contains("TOP-SECRET"));

    let path = format!("/middlewares/{}", keys.uuid);
    let form = |headers: Value| json!({ "name": "Keys", "kind": "request_headers", "headers": headers });
    for (headers, stored) in [
        // Left empty it stays, under another name too.
        (
            json!([{ "was": "X-Api-Key", "name": "X-Api-Key" }, { "was": "X-Debug", "name": "X-Debug" }]),
            json!([{ "name": "X-Api-Key", "value": "TOP-SECRET" }, { "name": "X-Debug", "value": "" }]),
        ),
        (
            json!([{ "was": "X-Api-Key", "name": "X-Key" }, { "name": "X-Api-Key" }]),
            json!([{ "name": "X-Key", "value": "TOP-SECRET" }, { "name": "X-Api-Key", "value": "" }]),
        ),
        // Taking the header off the request has to be said.
        (
            json!([{ "was": "X-Key", "name": "X-Key", "removed": true }]),
            json!([{ "name": "X-Key", "value": "" }]),
        ),
    ] {
        lab.put(&app, &path, form(headers)).await.assert_redirect();
        let now = Middleware::find_or_fail(keys.id).await?.options.reveal().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&now)?["headers"], stored);
    }

    Ok(())
}

/// The three kinds of names a sign-in can stand in front of: a service's own, an outside route, and
/// the one the hub gave a service.
#[laravel::test]
async fn every_kind_of_name_gets_loses_and_changes_its_sign_in_in_its_form(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "kinds").await?;
    let service = lab.added(&app, "blog.lan", json!({})).await?;
    lab.add(&app, "nas.example.com", true, json!({}))
        .await
        .assert_redirect();
    let outside = named("nas.example.com").await?;
    proxies::ensure_internal(&lab.hub, &lab.blog).await?;
    let managed = ServiceDomain::query()
        .filter(ServiceDomain::managed.eq(true))
        .first_or_fail()
        .await?;

    for domain in [service, outside, managed] {
        lab.edit(&app, &domain, json!({ "authentik": lab.authentik.uuid }))
            .await
            .assert_redirect();
        lab.until_asked(&domain).await;

        // Whoever doesn't speak of it changes nothing about it.
        lab.edit(&app, &domain, json!({})).await.assert_redirect();
        let now = ServiceDomain::find_or_fail(domain.id).await?;
        assert_eq!(now.authentik_id, Some(lab.authentik.id), "{}", domain.hostname);
        assert!(!lab.is_open(&domain));

        lab.edit(&app, &domain, json!({ "authentik": "" }))
            .await
            .assert_redirect();
        let now = ServiceDomain::find_or_fail(domain.id).await?;
        assert!(!now.is_guarded() && lab.is_open(&domain), "{}", domain.hostname);

        // Its Authentik went away: closed until somebody says otherwise.
        let mut now = now;
        update!(now { guarded: true }).await?;
        lab.edit(&app, &domain, json!({})).await.assert_redirect();
        assert!(ServiceDomain::find_or_fail(domain.id).await?.guarded);
        lab.edit(&app, &domain, json!({ "authentik": lab.authentik.uuid }))
            .await
            .assert_redirect();
        lab.until_asked(&domain).await;

        if domain.managed {
            lab.edit(&app, &domain, json!({ "middlewares": ["builtin:compress"] }))
                .await
                .assert_invalid_messages(&[("middlewares", "")]);
            lab.edit(&app, &domain, json!({ "middlewares": [] }))
                .await
                .assert_redirect();
        }
    }

    Ok(())
}

/// Looks at everything the proxy was told about `hostname` while `work` ran.
async fn never_open<T>(lab: &Lab, hostname: &str, work: impl Future<Output = T>) -> T {
    let before = lab.machine.took().len();
    let outcome = Box::pin(work).await;
    let took = lab.machine.took();
    for routes in &took[before..] {
        let Some((above, _)) = routes.split_once(&format!("Host(`{hostname}`)")) else {
            continue;
        };
        let id = above
            .rsplit("domain-")
            .next()
            .and_then(|name| name.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|id| id.parse().ok())
            .expect("a router");
        assert!(!lab.opens(routes, id), "{hostname} was open: {routes}");
    }

    outcome
}

/// A database file of its own, where every request has its own connection.
fn app_with_connections() -> Application {
    static MADE: AtomicU32 = AtomicU32::new(0);
    let made = MADE.fetch_add(1, Ordering::Relaxed);
    let file = format!("{}/middlewares-{made}.sqlite", env!("CARGO_TARGET_TMPDIR"));
    for left_over in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{file}{left_over}"));
    }

    app::testing::without_refresh()
        .with_envs([
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", &format!("sqlite://{file}?mode=rwc&journal_mode=wal")),
        ])
        .create()
}

fn app_on_mariadb() -> Application {
    let url = std::env::var("RIZZY_TEST_MARIADB").expect("RIZZY_TEST_MARIADB is mariadb://user:password@host:port/db");

    app::testing::without_refresh()
        .with_envs([("DB_CONNECTION", "mariadb"), ("DATABASE_URL", &url)])
        .create()
}

#[laravel::test(app = app_with_connections)]
async fn a_push_never_reads_a_name_between_two_rules(app: Application) -> laravel::Result<()> {
    rules_change_while_a_push_reads(app).await
}

/// Needs an empty database: `RIZZY_TEST_MARIADB=mariadb://… cargo test --test middlewares -- --ignored`.
#[laravel::test(app = app_on_mariadb)]
#[ignore = "needs a MariaDB"]
async fn a_push_never_reads_a_name_between_two_rules_on_mariadb(app: Application) -> laravel::Result<()> {
    rules_change_while_a_push_reads(app).await
}

/// What stands in front of a name is read in several statements, and somebody may exchange it after
/// any of them.
async fn rules_change_while_a_push_reads(app: Application) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();
    let lab = lab(&app, "between").await?;
    let family = lab.family(&app).await?;
    let blog = lab
        .added(&app, "blog.lan", json!({ "middlewares": [family.uuid] }))
        .await?;
    // Authentik never learns of the name, so nothing but the overtaken push says what is served.
    lab.unheard(&["blog.lan"]);
    let overtaker = Overtaker::listen(&["service_domains", "domain_middlewares"]);

    for statement in 1.. {
        db::table("domain_middlewares").delete().await?;
        create!(DomainMiddleware {
            service_domain_id: blog.id,
            middleware_id: Some(family.id),
        })
        .await?;
        let mut open = ServiceDomain::find_or_fail(blog.id).await?;
        update!(open {
            guarded: false,
            authentik_id: None,
            guarded_by_id: None,
            open_until: None,
        })
        .await?;
        let swap = json!({ "port": "8080:80", "middlewares": [], "authentik": lab.authentik.uuid });
        let swap = app
            .put(format!("/service-domains/{}", blog.uuid))
            .with_cookies_from(&lab.session)
            .from("/middlewares")
            .json(swap);

        overtaker.wait_for(statement, swap.into_future());
        never_open(&lab, "blog.lan", async {
            lab.push().await?.map_err(laravel::Error::msg)
        })
        .await?;
        if !overtaker.finish().await {
            assert!(statement > 2, "nothing was overtaken");
            break;
        }
    }

    Ok(())
}

#[laravel::test(app = app_with_connections)]
async fn an_edit_that_says_nothing_of_middlewares_keeps_one_added_meanwhile(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let lab = lab(&app, "meanwhile").await?;
    let family = lab.family(&app).await?;
    let blog = lab.added(&app, "blog.lan", json!({})).await?;
    let path = format!("/service-domains/{}", blog.uuid);
    let overtaker = Overtaker::listen(&["domain_middlewares"]);

    for statement in 1.. {
        db::table("domain_middlewares").delete().await?;
        let port = if statement % 2 == 0 { "8080:80" } else { "8081:81" };
        let protect = app
            .put(&path)
            .with_cookies_from(&lab.session)
            .from("/middlewares")
            .json(json!({ "port": "8080:80", "middlewares": [family.uuid] }));

        overtaker.wait_for(statement, protect.into_future());
        lab.put(&app, &path, json!({ "port": port })).await.assert_redirect();
        if !overtaker.finish().await {
            assert!(statement > 1, "nothing was overtaken");
            break;
        }
        assert_eq!(
            DomainMiddleware::query().count().await?,
            1,
            "after statement {statement}"
        );
        lab.push().await?.unwrap();
        assert!(!lab.is_open(&blog), "after statement {statement}");
    }

    Ok(())
}

#[laravel::test]
async fn a_middleware_that_lets_everybody_in_leaves_a_name_open(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "harmless").await?;
    let office = lab.office(&app).await?;
    let blog = lab
        .added(&app, "blog.lan", json!({ "middlewares": ["builtin:compress"] }))
        .await?;
    assert!(lab.is_open(&blog), "{}", lab.machine.routes());

    lab.edit(&app, &blog, json!({ "middlewares": ["builtin:compress", office.uuid] }))
        .await
        .assert_redirect();
    assert!(!lab.is_open(&blog), "{}", lab.machine.routes());

    Ok(())
}

const NOTES: &str = "services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports: ['8080:80']\n";

/// A service that was stopped for good yields its port to the one that replaces it, which gets its name
/// before its first deploy.
#[laravel::test]
async fn a_stopped_service_keeps_its_port_until_it_is_changed_or_deleted(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "replaced").await?;
    let mut blog = lab.blog.clone();
    let did = async |service: &Service, action: &str, status: &str| {
        create!(Deployment {
            service: service,
            server_id: service.server_id,
            action,
            status,
            compose: (action == "deploy").then_some(NOTES),
        })
        .await
    };
    did(&blog, "deploy", "succeeded").await?;
    let mut notes = create!(Service {
        project_id: blog.project_id,
        server_id: blog.server_id,
        name: "Notes",
        app_name: "notes-abc123",
        compose: NOTES,
    })
    .await?;
    let add = async |service: &Service, hostname: &str| {
        let form = json!({ "hostname": hostname, "protocol": "http", "port": "8080" });
        lab.post(&app, &format!("/services/{}/domains", service.uuid), form)
            .await
    };
    let refused = async |service: &Service, sentence: &str| {
        add(service, "notes.lan")
            .await
            .assert_invalid_messages(&[("port", sentence)]);
    };
    let runs = "Port 8080 on home belongs to Blog.";

    // The status says nothing: a deploy changes it before it asks.
    for status in ["running", "deploying", "stopped"] {
        update!(blog { status }).await?;
        refused(&notes, runs).await;
        let named = add(&notes, "notes.lan").await;
        assert!(!named.text().contains("is stopped"), "{status}");
    }
    did(&blog, "deploy", "failed").await?;
    refused(
        &notes,
        &format!("{runs} Blog has failed: change it there and deploy, or stop Blog"),
    )
    .await;

    did(&blog, "stop", "succeeded").await?;
    let stopped = format!("{runs} Blog is stopped and keeps the port until you change it there or delete Blog.");
    refused(&notes, &stopped).await;
    assert!(named("notes.lan").await.is_err());

    // Saving the change is enough.
    update!(blog {
        compose: NOTES.replace("8080", "8081")
    })
    .await?;
    add(&notes, "notes.lan").await.assert_redirect();
    let said = lab.flashed(&app, "toast").await;
    assert!(!said.contains("Blog"), "{said}");
    named("notes.lan").await?;

    // The one that runs there has it, even when the stopped one was deployed later.
    update!(blog { compose: NOTES }).await?;
    did(&notes, "deploy", "succeeded").await?;
    did(&blog, "deploy", "succeeded").await?;
    did(&blog, "stop", "succeeded").await?;
    update!(notes { status: "running" }).await?;
    add(&notes, "wiki.lan").await.assert_redirect();
    let said = lab.flashed(&app, "toast").await;
    assert!(!said.contains("Blog"), "{said}");
    add(&blog, "old.lan")
        .await
        .assert_invalid_messages(&[("port", "Port 8080 on home belongs to Notes.")]);

    Ok(())
}

/// Two services of one machine: the second one's name would open the first one's app.
#[laravel::test]
async fn a_name_cannot_lead_to_the_port_of_another_service(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "neighbour").await?;
    create!(Deployment {
        service: &lab.blog,
        server_id: lab.blog.server_id,
        action: "deploy",
        status: "succeeded",
        compose: Some(lab.blog.compose.clone()),
    })
    .await?;
    let notes = create!(Service {
        project_id: lab.blog.project_id,
        server_id: lab.blog.server_id,
        name: "Notes",
        app_name: "notes-abc123",
        compose: "",
    })
    .await?;
    let add = async |hostname: &str, port: &str| {
        let form = json!({ "hostname": hostname, "protocol": "http", "port": port });
        lab.post(&app, &format!("/services/{}/domains", notes.uuid), form).await
    };

    // What is saved and was never deployed holds no port.
    let mut notes = notes.clone();
    for compose in ["", NOTES] {
        update!(notes { compose }).await?;
        add("notes.lan", "8080")
            .await
            .assert_invalid_messages(&[("port", "Port 8080 on home belongs to Blog.")]);
    }
    assert!(named("notes.lan").await.is_err());
    assert!(!lab.machine.routes().contains("notes.lan"));

    add("notes.lan", "8090").await.assert_redirect();
    assert!(lab.flashed(&app, "toast").await.contains("doesn't publish 8090 yet"));
    let mut domain = named("notes.lan").await?;
    let path = format!("/service-domains/{}", domain.uuid);
    lab.put(&app, &path, json!({ "port": "8080" }))
        .await
        .assert_invalid_messages(&[("port", "belongs to Blog")]);

    // One from before can still be shut.
    let office = lab.office(&app).await?;
    update!(domain { port: 8080 }).await?;
    lab.put(&app, &path, json!({ "port": "8080", "middlewares": [office.uuid] }))
        .await
        .assert_redirect();
    assert!(!lab.is_open(&domain));

    // Blog itself may have any number of names.
    lab.added(&app, "blog.lan", json!({})).await?;

    // Deployed there after Blog was stopped, it has the port.
    create!(Deployment {
        service: &notes,
        server_id: notes.server_id,
        action: "deploy",
        status: "succeeded",
        compose: Some(NOTES),
    })
    .await?;
    add("wiki.lan", "8080").await.assert_redirect();
    named("wiki.lan").await?;
    add("late.lan", "8095").await.assert_redirect();
    let later = "services:\n  web:\n    image: x\n    ports: ['8095:80']\n";
    let stack = Stack::parse("blog", later, &BTreeMap::new()).unwrap();
    let said = async |service: &Service| {
        let findings = proxy_ports::findings(service, &stack, later).await?;
        Ok::<_, laravel::Error>(
            findings
                .into_iter()
                .map(|f| (f.severity, f.message))
                .collect::<Vec<_>>(),
        )
    };
    // The name was there first...
    assert_eq!(
        said(&lab.blog).await?,
        [(
            Severity::Error,
            "Port 8095 on home belongs to Notes: its name late.lan leads there. Write 8096:80 under ports of web."
                .to_owned()
        )]
    );
    assert!(said(&notes).await?.is_empty());
    // ...unless Blog has the port already, from before the hub refused that.
    create!(Deployment {
        service: &lab.blog,
        server_id: lab.blog.server_id,
        action: "deploy",
        status: "succeeded",
        compose: Some(later),
    })
    .await?;
    assert_eq!(
        said(&lab.blog).await?,
        [(
            Severity::Warning,
            "late.lan of Notes leads to port 8095 on home, which Blog publishes. Change that port, or the name opens Blog."
                .to_owned()
        )]
    );

    Ok(())
}

#[laravel::test]
async fn a_name_made_with_a_sign_in_is_never_open(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "closed").await?;
    for (hostname, outside) in [("blog.lan", false), ("nas.example.com", true)] {
        lab.unheard(&[hostname]);
        let work = async {
            lab.add(&app, hostname, outside, json!({ "authentik": lab.authentik.uuid }))
                .await
                .assert_redirect();
            let domain = named(hostname).await?;
            assert!(domain.guarded && domain.open_until.is_none());
            assert!(servers(&lab.machine.routes(), &format!("domain-{}", domain.id)).contains("servers: []"));
            let hosts = app.get("/hosts").with_cookies_from(&lab.session).await;
            let hosts = hosts.assert_inertia().page().props["hosts"].clone();
            let shown = hosts
                .as_array()
                .unwrap()
                .iter()
                .find(|host| host["hostname"] == hostname);
            assert_eq!(shown.unwrap()["guard"], "starting");
            lab.push().await?.unwrap();
            app.tick("reopen-guards").await?;

            lab.unheard(&[]);
            lab.until_asked(&domain).await;
            Ok::<_, laravel::Error>(())
        };
        never_open(&lab, hostname, work).await?;
    }

    // Nothing is made when nobody could answer for it.
    *lab.itself.outpost.lock().unwrap() = Ok(None);
    lab.add(&app, "wiki.lan", false, json!({ "authentik": lab.authentik.uuid }))
        .await
        .assert_invalid_messages(&[("authentik", "")]);
    assert!(named("wiki.lan").await.is_err());

    Ok(())
}

#[laravel::test]
async fn a_name_stays_shut_while_one_rule_takes_the_place_of_another(app: Application) -> laravel::Result<()> {
    let lab = lab(&app, "swapped").await?;
    let (office, family) = (lab.office(&app).await?, lab.family(&app).await?);
    let blog = lab
        .added(&app, "blog.lan", json!({ "middlewares": [family.uuid] }))
        .await?;
    let password = format!("mw-{}", family.id);

    never_open(&lab, "blog.lan", async {
        // The password stays until Authentik knows the name...
        lab.unheard(&["blog.lan"]);
        lab.edit(
            &app,
            &blog,
            json!({ "middlewares": [], "authentik": lab.authentik.uuid }),
        )
        .await
        .assert_redirect();
        assert_eq!(lab.router(&blog), std::slice::from_ref(&password));
        assert!(DomainMiddleware::query().count().await? == 0);
        // ...and any push meanwhile shuts it.
        lab.push().await?.unwrap();
        assert!(lab.router(&blog).is_empty() && !lab.is_open(&blog));
        lab.unheard(&[]);
        lab.until_asked(&blog).await;

        // The other way round the password is there before the sign-in goes.
        lab.edit(&app, &blog, json!({ "middlewares": [family.uuid], "authentik": "" }))
            .await
            .assert_redirect();
        assert_eq!(lab.router(&blog), std::slice::from_ref(&password));

        // An address rule that goes in the same step doesn't leave a gap either.
        lab.edit(&app, &blog, json!({ "middlewares": [office.uuid] }))
            .await
            .assert_redirect();
        lab.edit(
            &app,
            &blog,
            json!({ "middlewares": [], "authentik": lab.authentik.uuid }),
        )
        .await
        .assert_redirect();
        lab.until_asked(&blog).await;
        Ok::<_, laravel::Error>(())
    })
    .await?;

    // A sign-in that can't be had changes nothing at all.
    lab.edit(&app, &blog, json!({ "middlewares": [], "authentik": "" }))
        .await
        .assert_redirect();
    lab.edit(&app, &blog, json!({ "middlewares": [office.uuid] }))
        .await
        .assert_redirect();
    let mut setup = AuthentikSetup::of(&lab.authentik).await?;
    update!(setup {
        state: SetupState::Incomplete
    })
    .await?;
    assert!(authentik_setup::ready(&lab.authentik).await?.is_err());
    lab.edit(
        &app,
        &blog,
        json!({ "middlewares": [], "authentik": lab.authentik.uuid }),
    )
    .await
    .assert_invalid_messages(&[("authentik", "")]);
    assert_eq!(lab.router(&blog), [format!("mw-{}", office.id)]);

    Ok(())
}
