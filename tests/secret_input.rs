//! What a refused form leaves behind: the framework keeps it in the session as old input, and
//! sessions are plain rows in the database.

use app::SECRET_FIELDS;
use app::models::{Project, Service, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

fn hub() -> Application {
    app::testing::configure()
        .with_env("SESSION_DRIVER", "database")
        .create()
}

#[laravel::test(app = crate::hub)]
async fn a_refused_form_leaves_no_secret_in_the_session(app: Application) -> laravel::Result<()> {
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
    let project = create!(Project { name: "Lab" }).await?;
    let new_service = format!("/projects/{}/services", project.uuid);
    let service = create!(Service {
        project: &project,
        name: "Blog",
        app_name: "blog-abc123",
        compose: "",
    })
    .await?;
    let source = format!("/services/{}/git-source", service.uuid);
    let forms: [(&str, &[(&str, &str)]); 9] = [
        ("/domains/providers", &[("name", ""), ("token", "TOP-SECRET")]),
        ("/git", &[("name", "typed-name"), ("kind", ""), ("token", "TOP-SECRET")]),
        (
            "/s3",
            &[("name", ""), ("access_key", "TOP-SECRET"), ("secret_key", "TOP-SECRET")],
        ),
        ("/sso", &[("username", ""), ("password", "TOP-SECRET")]),
        (
            &new_service,
            &[
                ("name", ""),
                ("server", "local"),
                ("env", "DB_PASSWORD=TOP-SECRET"),
                ("compose", "services: {db: {environment: {PASSWORD: TOP-SECRET}}}"),
            ],
        ),
        (
            &source,
            &[
                ("git_url", "https://me:TOP-SECRET@github.com/me/blog"),
                ("repository", "https://me:TOP-SECRET@github.com/me/blog"),
                ("compose_path", "compose.yaml"),
            ],
        ),
        ("/unlock", &[("to", "/"), ("code", "TOP-SECRET")]),
        (
            "/middlewares",
            &[
                ("name", ""),
                ("kind", "basic_auth"),
                ("users[0][name]", "anna"),
                ("users[0][password]", "TOP-SECRET"),
            ],
        ),
        (
            "/middlewares",
            &[
                ("name", ""),
                ("kind", "request_headers"),
                ("headers[0][name]", "X-Api-Key"),
                ("headers[0][value]", "TOP-SECRET"),
            ],
        ),
    ];

    for (path, fields) in forms {
        let request = match path.ends_with("/git-source") {
            true => app.put(path),
            false => app.post(path),
        };
        request
            .with_cookies_from(&session)
            .from("/")
            .form(fields)
            .await
            .assert_redirect();
        let stored: Vec<String> = db::table("sessions").pluck("payload").await?;

        assert!(
            stored.iter().any(|payload| payload.contains("_old_input")),
            "{path} was refused and kept what was typed: {stored:?}"
        );
        assert!(
            !stored.iter().any(|payload| payload.contains("TOP-SECRET")),
            "{path} left its secret in the session: {stored:?}"
        );
    }

    Ok(())
}

/// Fields whose names give nothing away, so the search below can't miss them.
#[test]
fn fields_that_only_hold_secrets_inside_are_kept_out_of_old_input() {
    for name in ["code", "compose", "env", "git_url", "repository", "webhook_url"] {
        assert!(SECRET_FIELDS.contains(&name), "{name}");
    }
}

/// Reads the handlers' source, because a form added later would otherwise leak until someone
/// looks into the sessions table.
#[test]
fn every_form_field_that_sounds_secret_is_kept_out_of_old_input() {
    // The framework leaves these out itself.
    const COVERED: [&str; 3] = ["password", "password_confirmation", "current_password"];
    let handlers = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/http/handlers");
    let mut missing = Vec::new();

    for entry in std::fs::read_dir(handlers).unwrap() {
        let path = entry.unwrap().path();
        let Ok(source) = std::fs::read_to_string(&path) else {
            continue;
        };
        for form in source.split("#[laravel::input").skip(1) {
            let fields = form.split("\n}").next().unwrap_or_default().lines().filter_map(|line| {
                let line = line.trim().trim_start_matches("pub ");
                let (name, kind) = line.split_once(": ")?;
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_')
                    .then_some((name, kind))
            });
            for (name, kind) in fields {
                let secret = ["token", "secret", "password", "credential", "passphrase", "_key"]
                    .iter()
                    .any(|word| name.contains(word));
                if secret && !kind.contains("Password") && !COVERED.contains(&name) && !SECRET_FIELDS.contains(&name) {
                    missing.push(format!("{}: {name}", path.display()));
                }
            }
        }
    }

    assert!(
        missing.is_empty(),
        "add these to SECRET_FIELDS in src/app.rs: {missing:#?}"
    );
}
