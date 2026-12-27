use std::sync::atomic::{AtomicUsize, Ordering};

use app::support::registry::{Reference, Registry, versions};
use hub_ops::Engine;
use laravel::http::client::{self, Request};
use laravel::testing::prelude::*;
use serde_json::json;

const INDEX: &str = "application/vnd.oci.image.index.v1+json";
const CHALLENGE: &str =
    r#"Bearer realm="https://auth.docker.io/token",service="registry.docker.io",scope="repository:me/app:pull""#;

fn digest(of: char) -> String {
    format!("sha256:{}", of.to_string().repeat(64))
}

fn image(name: &str) -> Reference {
    Reference::parse(name).unwrap()
}

#[laravel::test]
async fn a_registry_that_wants_a_token_gets_an_anonymous_one(_app: Application) {
    let http = client::fake()
        .with("auth.docker.io/token*", json!({ "token": "anonymous" }))
        .with("registry-1.docker.io/*", |request: &Request| {
            if request.has_header("authorization", "Bearer anonymous") {
                client::response()
                    .header("docker-content-digest", &digest('a'))
                    .header("content-type", INDEX)
            } else {
                client::response().status(401).header("www-authenticate", CHALLENGE)
            }
        });
    let registry = Registry::new();

    let found = registry.digest_of(&image("me/app:1"), &[digest('a')]).await.unwrap();

    assert_eq!(found.digest, digest('a'));
    assert!(found.is_among(&[digest('a')]));
    http.assert_sent(|request| {
        request.url() == "https://auth.docker.io/token?service=registry.docker.io&scope=repository%3Ame%2Fapp%3Apull"
    });
    http.assert_sent(|request| {
        request.method() == "HEAD"
            && request
                .header("accept")
                .is_some_and(|types| types.contains(INDEX) && types.contains("docker.distribution.manifest.v2+json"))
    });
    // Reading a manifest counts as a download, so one the machine has is not read.
    http.assert_not_sent(|request| request.method() == "GET" && request.url().contains("/manifests/"));

    // The token is good for the next question about the same image.
    let before = http.sent().len();
    assert_eq!(registry.knows(&image("me/app"), &digest('b')).await, Ok(true));
    assert_eq!(http.sent().len(), before + 1);
}

#[laravel::test]
async fn a_private_image_is_said_to_want_a_login(_app: Application) {
    let _http = client::fake()
        .with("auth.docker.io/token*", json!({ "token": "anonymous" }))
        .with(
            "registry-1.docker.io/*",
            client::response().status(401).header("www-authenticate", CHALLENGE),
        )
        .with(
            "plain.test/*",
            client::response()
                .status(401)
                .header("www-authenticate", r#"Bearer realm="http://plain.test/token""#),
        )
        .with(
            "ghcr.io/v2/*",
            client::response().status(401).header(
                "www-authenticate",
                r#"Bearer realm="https://ghcr.io/token",service="ghcr.io""#,
            ),
        )
        .with("ghcr.io/token*", 403);
    let registry = Registry::new();

    for (name, error) in [
        ("me/app", "docker.io wants a login for me/app"),
        ("ghcr.io/me/app", "ghcr.io wants a login for me/app"),
        // A token over plain http could be read and swapped on the way.
        ("plain.test/app", "plain.test wants a login for app"),
    ] {
        assert_eq!(registry.digest_of(&image(name), &[]).await, Err(error.to_owned()));
    }
}

#[laravel::test]
async fn a_new_index_is_read_for_its_platforms(_app: Application) {
    let _http = client::fake().with("ghcr.io/*", |request: &Request| {
        let answer = client::response()
            .header("docker-content-digest", &digest('a'))
            .header("content-type", INDEX);
        if request.method() == "HEAD" {
            answer
        } else {
            answer.json(json!({ "manifests": [{ "digest": digest('b') }, { "digest": digest('c') }] }))
        }
    });

    let found = Registry::new()
        .digest_of(&image("ghcr.io/me/app:1"), &[digest('c')])
        .await
        .unwrap();

    assert_eq!(found.platforms, [digest('b'), digest('c')]);
    assert!(
        found.is_among(&[digest('c')]),
        "the engine kept its own platform's digest"
    );
    assert!(!found.is_among(&[digest('d')]));
}

#[laravel::test]
async fn a_digest_the_registry_leaves_out_is_worked_out(_app: Application) {
    let _http = client::fake().with("ghcr.io/*", "{}");

    let found = Registry::new().digest_of(&image("ghcr.io/me/app"), &[]).await.unwrap();

    assert_eq!(
        found.digest,
        "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
    );
}

#[laravel::test]
async fn an_unknown_tag_or_digest_is_no_failure_of_the_registry(_app: Application) {
    let _http = client::fake().with("ghcr.io/*", 404);
    let registry = Registry::new();

    assert_eq!(registry.knows(&image("ghcr.io/me/app"), &digest('a')).await, Ok(false));
    assert_eq!(
        registry.digest_of(&image("ghcr.io/me/app:2"), &[]).await,
        Err("ghcr.io has no me/app:2".to_owned())
    );
}

#[laravel::test]
async fn ten_services_on_one_image_ask_once(_app: Application) {
    let http = client::fake().with(
        "ghcr.io/*",
        client::response().header("docker-content-digest", &digest('a')),
    );
    let registry = Registry::new();
    let app = image("ghcr.io/me/app:1");

    for _ in 0..10 {
        registry.digest_of(&app, &[]).await.unwrap();
    }
    let (one, other) = laravel::task::join!(registry.digest_of(&app, &[]), registry.digest_of(&app, &[]));

    assert_eq!(one, other);
    http.assert_sent_count(1);
}

#[laravel::test]
async fn a_registry_that_was_asked_too_often_is_left_alone(_app: Application) {
    let http = client::fake()
        .with("ghcr.io/*", 429)
        .with("quay.io/*", json!({ "tags": ["1"] }));
    let registry = Registry::new();
    let refused = Err("ghcr.io was asked too often and wants the hub to wait".to_owned());

    assert_eq!(registry.tags(&image("ghcr.io/me/app")).await, refused);
    assert_eq!(registry.tags(&image("ghcr.io/me/other")).await, refused);
    http.assert_sent_count(1);
    assert_eq!(registry.tags(&image("quay.io/me/app")).await, Ok(vec!["1".to_owned()]));
}

#[laravel::test]
async fn a_registry_that_is_away_is_waited_for_once(_app: Application) {
    let http = client::fake().with("*", client::failed_connection());
    let registry = Registry::new();

    for _ in 0..2 {
        assert_eq!(
            registry.tags(&image("ghcr.io/me/app")).await,
            Err("ghcr.io did not answer".to_owned())
        );
    }
    http.assert_sent_count(1);
}

#[laravel::test]
async fn tags_are_read_page_by_page_to_the_end(_app: Application) {
    let _http = client::fake().with("ghcr.io/*", |request: &Request| {
        if request.url().contains("last=2") {
            client::response().json(json!({ "tags": ["3"] }))
        } else {
            client::response()
                .header("link", r#"</v2/me/app/tags/list?last=2&n=1000>; rel="next""#)
                .json(json!({ "tags": ["1", "2"] }))
        }
    });

    let tags = Registry::new().tags(&image("ghcr.io/me/app")).await.unwrap();

    assert_eq!(tags, ["1", "2", "3"]);
}

/// Answers every page with a link to another one.
fn endless(host: &str) -> client::HttpFake {
    client::fake().with(host, |_: &Request| {
        static PAGE: AtomicUsize = AtomicUsize::new(0);
        let page = PAGE.fetch_add(1, Ordering::Relaxed);
        client::response()
            .header("link", &format!(r#"</v2/x/tags/list?last={page}>; rel="next""#))
            .json(json!({ "tags": ["1.2.3"] }))
    })
}

#[laravel::test]
async fn a_list_of_tags_that_does_not_end_is_an_error(_app: Application) {
    let http = endless("*");

    assert_eq!(
        Registry::new().tags(&image("me/app")).await,
        Err("docker.io has too many tags of me/app to read".to_owned())
    );
    http.assert_sent_count(50);
}

#[laravel::test]
async fn the_next_page_of_another_host_is_not_followed(_app: Application) {
    let http = client::fake().with(
        "ghcr.io/*",
        client::response()
            .header("link", r#"<https://10.0.0.1/v2/x>; rel="next""#)
            .json(json!({ "tags": ["1"] })),
    );

    assert!(Registry::new().tags(&image("ghcr.io/me/app")).await.is_err());
    http.assert_sent_count(1);
}

#[laravel::test]
async fn the_newest_release_is_remembered_for_a_day(app: Application) {
    let http = client::fake().with(
        "registry-1.docker.io/*",
        json!({ "tags": ["18", "18.1", "17.7", "latest"] }),
    );

    for _ in 0..2 {
        let found = versions(Engine::Postgres).await;
        assert_eq!(found.latest, "18.1");
        assert!(found.from_registry);
        assert_eq!(found.choices.len(), 2);
    }
    http.assert_sent_count(1);

    app.travel(25.hours());
    versions(Engine::Postgres).await;
    http.assert_sent_count(2);
}

#[laravel::test]
async fn without_a_whole_list_the_built_in_version_is_used_and_not_remembered(_app: Application) {
    {
        let _http = endless("*");
        let found = versions(Engine::Redis).await;
        assert!(!found.from_registry);
        assert_eq!(found.latest, Engine::Redis.default_version());
        assert_eq!(found.choices.len(), 1);
    }

    let _http = client::fake().with("*", json!({ "tags": ["8.4.0"] }));
    assert_eq!(versions(Engine::Redis).await.latest, "8.4.0");
}
