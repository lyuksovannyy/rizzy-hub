//! Signing in to the hub with an OpenID Connect provider, against a provider faked in-process:
//! discovery, the key set, and a token endpoint that checks the code, PKCE and the client.

use std::pin::{Pin, pin};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use app::models::{SsoIdentity, SsoProvider, User};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use laravel::db;
use laravel::http::client::{self, Request};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use ring::rand::SystemRandom;
use ring::rsa::{KeyPairComponents, PublicKeyComponents};
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair, RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

const ISSUER: &str = "https://idp.test/hub/";
const CLIENT: &str = "hub-client";
const SECRET: &str = "s3cret/with+signs";
const CODE: &str = "one-time-code";
const SUBJECT: &str = "9f1c-Egor";
const PAGE: &str = "/settings/accounts";
/// The same provider answers here, for a discovery document that lists them.
const LOCAL_KEYS: &str = "https://10.0.0.1/keys";
const LOCAL_TOKEN: &str = "https://10.0.0.1/token";

struct Idp {
    key: EcdsaKeyPair,
    /// The token the token endpoint hands out, and the PKCE challenge it wants met.
    token: Arc<Mutex<String>>,
    challenge: Arc<Mutex<String>>,
    /// Runs once, while the hub waits for the token endpoint.
    meanwhile: Arc<Mutex<Option<Meanwhile>>>,
    http: client::HttpFake,
}

type Meanwhile = Box<dyn FnOnce() + Send>;

/// What the hub sent the browser to the provider with.
struct Trip {
    response: TestResponse,
    state: String,
    nonce: String,
}

impl Idp {
    fn start() -> Self {
        Self::with_discovery(json!({}))
    }

    fn with_discovery(extra: Value) -> Self {
        let key = ec_key();
        let public = key.public_key().as_ref().to_vec();
        let mut discovery = json!({
            "issuer": ISSUER,
            "authorization_endpoint": "https://idp.test/authorize?tenant=home",
            "token_endpoint": "https://idp.test/token",
            "jwks_uri": "https://idp.test/keys",
        });
        discovery
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let keys = json!({ "keys": [
            { "kty": "unheard-of", "kid": "future" },
            {
                "kty": "EC", "crv": "P-256", "kid": "ec", "use": "sig", "alg": "ES256",
                "x": encode(&public[1..33]), "y": encode(&public[33..]),
            },
            { "kty": "RSA", "kid": "rsa", "n": &RSA["n"], "e": &RSA["e"] },
        ] });

        let token = Arc::new(Mutex::new(String::new()));
        let challenge = Arc::new(Mutex::new(String::new()));
        let meanwhile = Arc::new(Mutex::new(None::<Meanwhile>));
        let token_endpoint = {
            let (token, challenge) = (Arc::clone(&token), Arc::clone(&challenge));
            let meanwhile = Arc::clone(&meanwhile);
            move |request: &Request| {
                if let Some(happens) = meanwhile.lock().unwrap().take() {
                    happens();
                }
                answer_code(request, &token.lock().unwrap(), &challenge.lock().unwrap())
            }
        };
        let http = client::fake()
            .with("https://idp.test/hub/.well-known/openid-configuration", discovery)
            .with("https://idp.test/keys", keys.clone())
            .with("https://idp.test/token", token_endpoint.clone())
            .with(LOCAL_KEYS, keys)
            .with(LOCAL_TOKEN, token_endpoint)
            .prevent_stray_requests();

        Self {
            key,
            token,
            challenge,
            meanwhile,
            http,
        }
    }

    fn claims(&self, trip: &Trip) -> Value {
        let now = laravel::time::Timestamp::now().as_second();

        json!({
            "iss": ISSUER, "aud": CLIENT, "sub": SUBJECT, "nonce": trip.nonce,
            "iat": now, "exp": now + 300, "email": "egor@idp.test",
        })
    }

    fn hand_out(&self, claims: &Value) {
        self.hand_out_raw(self.signed(&json!({ "alg": "ES256", "kid": "ec" }), claims, &self.key));
    }

    fn hand_out_raw(&self, token: String) {
        *self.token.lock().unwrap() = token;
    }

    fn signed(&self, header: &Value, claims: &Value, key: &EcdsaKeyPair) -> String {
        let message = unsigned(header, claims);
        let signature = key.sign(&SystemRandom::new(), message.as_bytes()).unwrap();

        format!("{message}.{}", encode(signature.as_ref()))
    }

    /// Reads the hub's redirect to the provider, as a browser would.
    fn follow(&self, response: TestResponse) -> Trip {
        let url = Url::parse(response.header("location").expect("a redirect to the provider")).unwrap();
        assert_eq!(url.host_str(), Some("idp.test"));
        let value = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .unwrap_or_else(|| panic!("no {name} in {url}"))
                .1
                .into_owned()
        };
        assert_eq!(value("tenant"), "home");
        assert_eq!(value("response_type"), "code");
        assert_eq!(value("client_id"), CLIENT);
        assert_eq!(value("scope"), "openid email");
        assert_eq!(value("code_challenge_method"), "S256");
        assert_eq!(value("redirect_uri"), app::support::oidc::redirect_uri());
        *self.challenge.lock().unwrap() = value("code_challenge");

        Trip {
            state: value("state"),
            nonce: value("nonce"),
            response,
        }
    }

    async fn leave(&self, app: &Application, provider: &SsoProvider) -> Trip {
        self.follow(app.get(format!("/auth/sso/{}/redirect", provider.uuid)).await)
    }

    async fn leave_to_link(&self, app: &Application, provider: &SsoProvider, session: &TestResponse) -> Trip {
        self.follow(
            app.post(format!("/settings/sso-providers/{}/identities", provider.uuid))
                .with_cookies_from(session)
                .await,
        )
    }
}

/// Runs a future to its end without giving way, for the HTTP fake's callbacks, which can't wait.
fn at_once<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(tokio::task::unconstrained(future));
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The token endpoint: the right code, client, redirect URI and PKCE verifier, or an error.
fn answer_code(request: &Request, token: &str, challenge: &str) -> client::FakeResponse {
    let form = request.data();
    let encoded = |value: &str| -> String { url::form_urlencoded::byte_serialize(value.as_bytes()).collect() };
    let basic = format!(
        "Basic {}",
        STANDARD.encode(format!("{}:{}", encoded(CLIENT), encoded(SECRET)))
    );
    let posted = form["client_id"] == CLIENT && form["client_secret"] == SECRET;
    let verifier = form["code_verifier"].as_str().unwrap_or_default();

    let refusal = if !posted && !request.has_header("authorization", &basic) {
        "invalid_client"
    } else if form["grant_type"] != "authorization_code"
        || form["code"] != CODE
        || form["redirect_uri"] != app::support::oidc::redirect_uri()
        || encode(&Sha256::digest(verifier)) != challenge
    {
        "invalid_grant"
    } else {
        return client::response().json(json!({ "access_token": "a", "token_type": "Bearer", "id_token": token }));
    };

    client::response().status(400).json(json!({ "error": refusal }))
}

fn ec_key() -> EcdsaKeyPair {
    let random = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();

    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &random).unwrap()
}

fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn unsigned(header: &Value, claims: &Value) -> String {
    format!(
        "{}.{}",
        encode(header.to_string().as_bytes()),
        encode(claims.to_string().as_bytes())
    )
}

async fn provider() -> laravel::Result<SsoProvider> {
    create!(SsoProvider {
        name: "Authentik",
        issuer: ISSUER,
        client_id: CLIENT,
        client_secret: SECRET,
        scopes: "openid email",
        enabled: true,
        on_local_network: Some(false),
    })
    .await
}

async fn account(email: &str) -> laravel::Result<User> {
    create!(User {
        name: "Egor",
        email,
        password: "correct-horse"
    })
    .await
}

async fn linked(user: &User, provider: &SsoProvider) -> laravel::Result<SsoIdentity> {
    create!(SsoIdentity {
        user,
        sso_provider: provider,
        subject: SUBJECT,
        linked_at: laravel::now().timestamp(),
    })
    .await
}

async fn unlocked(app: &Application, email: &str) -> TestResponse {
    let login = app
        .post("/login")
        .form([("email", email), ("password", "correct-horse")])
        .await;

    app.post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await
}

async fn come_back(app: &Application, trip: &Trip) -> TestResponse {
    app.get(format!("/auth/sso/callback?code={CODE}&state={}", trip.state))
        .with_cookies_from(&trip.response)
        .await
}

async fn assert_guest(app: &Application, session: &TestResponse) {
    app.get("/")
        .with_cookies_from(session)
        .await
        .assert_redirect_to("/login");
}

/// The error the next page shows.
async fn assert_error(app: &Application, response: &TestResponse, page: &str, text: &str) {
    response.assert_redirect_to(page);
    let shown = app.get(page).with_cookies_from(response).await;
    let flash = json!(shown.assert_inertia().page()).to_string();
    assert!(flash.contains(text), "expected {text:?} in {flash}");
}

/// Runs a whole sign-in with changed claims and expects it to end at the login page.
async fn assert_token_refused(app: &Application, change: impl FnOnce(&mut Value)) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;
    let trip = idp.leave(app, &provider).await;
    let mut claims = idp.claims(&trip);
    change(&mut claims);
    idp.hand_out(&claims);

    let back = come_back(app, &trip).await;
    assert_error(app, &back, "/login", "Signing in with Authentik failed").await;
    idp.http
        .assert_sent(|request| request.url() == "https://idp.test/token");
    assert_guest(app, &back).await;

    Ok(())
}

#[laravel::test]
async fn a_linked_identity_signs_in_and_leaves_full_access_locked(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    let user = account("egor@example.test").await?;
    let identity = linked(&user, &provider).await?;

    app.get("/login").await.assert_inertia().equals(
        "providers",
        json!([{ "uuid": provider.uuid, "label": "Continue with Authentik" }]),
    );

    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));
    let back = come_back(&app, &trip).await;
    back.assert_redirect_to("/").assert_session_missing("sso.pending");

    app.get("/")
        .with_cookies_from(&back)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("auth.email", "egor@example.test")
        .equals("unlockedUntil", Value::Null);
    app.get("/servers")
        .with_cookies_from(&back)
        .await
        .assert_status(403)
        .assert_inertia()
        .component("Locked");

    let identity = SsoIdentity::find_or_fail(identity.id).await?;
    assert_eq!(identity.email.as_deref(), Some("egor@idp.test"));
    assert!(identity.last_used_at.is_some());

    Ok(())
}

#[laravel::test]
async fn a_secret_that_no_longer_decrypts_leaves_the_password_login_working(app: Application) -> laravel::Result<()> {
    let provider = provider().await?;
    account("egor@example.test").await?;
    db::table("sso_providers")
        .update(db::values! { client_secret: "made with another APP_KEY" })
        .await?;

    app.get("/login")
        .await
        .assert_ok()
        .assert_inertia()
        .equals("providers.0.uuid", provider.uuid);
    app.post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await
        .assert_redirect_to("/");

    Ok(())
}

#[laravel::test]
async fn a_provider_whose_secret_no_longer_decrypts_can_be_repaired_or_removed(
    app: Application,
) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;
    let path = format!("/settings/sso-providers/{}", provider.uuid);
    let lose_the_secret = async || {
        db::table("sso_providers")
            .update(db::values! { client_secret: "made with another APP_KEY" })
            .await
    };

    lose_the_secret().await?;
    app.get(PAGE)
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("providers.0.provider.uuid", provider.uuid);
    let start = app.get(format!("/auth/sso/{}/redirect", provider.uuid)).await;
    assert_error(&app, &start, "/login", "can't sign anyone in right now").await;
    let checked = app.post(format!("{path}/checks")).with_cookies_from(&session).await;
    checked.assert_redirect_to(PAGE);
    let page = app.get(PAGE).with_cookies_from(&session).await;
    let shown = json!(page.assert_inertia().page()).to_string();
    assert!(shown.contains("Enter it again"), "{shown}");

    app.put(&path)
        .with_cookies_from(&session)
        .from(PAGE)
        .form(form(&[("issuer", ISSUER), ("enabled", "1")]))
        .await
        .assert_redirect_to(PAGE)
        .assert_session_missing("errors");
    idp.leave(&app, &provider).await;

    lose_the_secret().await?;
    app.delete(&path)
        .with_cookies_from(&session)
        .await
        .assert_redirect_to(PAGE);
    assert_eq!(SsoProvider::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn signing_in_drops_an_unlock_left_in_the_session(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;
    let now = laravel::time::Timestamp::now().as_second();

    let trip = idp.follow(
        app.get(format!("/auth/sso/{}/redirect", provider.uuid))
            .with_session(json!({ "unlock": { "nonce": "left", "started": now, "until": now + 600 } }))
            .cookie("hub_unlock", "left")
            .await,
    );
    idp.hand_out(&idp.claims(&trip));
    let back = app
        .get(format!("/auth/sso/callback?code={CODE}&state={}", trip.state))
        .with_cookies_from(&trip.response)
        .cookie("hub_unlock", "left")
        .await;

    back.assert_redirect_to("/").assert_session_missing("unlock.nonce");
    app.get("/servers")
        .with_cookies_from(&back)
        .cookie("hub_unlock", "left")
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test]
async fn a_sign_in_gets_a_new_session_id(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;
    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));

    let back = come_back(&app, &trip).await;
    back.assert_redirect_to("/");

    assert_guest(&app, &trip.response).await;

    Ok(())
}

#[laravel::test]
async fn an_rs256_token_and_a_client_secret_in_the_form_work_too(app: Application) -> laravel::Result<()> {
    let idp = Idp::with_discovery(json!({ "token_endpoint_auth_methods_supported": ["client_secret_post"] }));
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;
    let trip = idp.leave(&app, &provider).await;
    let message = unsigned(&json!({ "alg": "RS256", "kid": "rsa" }), &idp.claims(&trip));
    idp.hand_out_raw(format!("{message}.{}", encode(&rsa_signature(message.as_bytes()))));

    come_back(&app, &trip).await.assert_redirect_to("/");
    idp.http
        .assert_not_sent(|request| request.header("authorization").is_some());

    Ok(())
}

#[laravel::test]
async fn an_unknown_identity_is_refused_even_with_a_known_email(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    account("egor@example.test").await?;
    let trip = idp.leave(&app, &provider).await;
    let mut claims = idp.claims(&trip);
    claims["email"] = json!("egor@example.test");
    claims["email_verified"] = json!(true);
    idp.hand_out(&claims);

    let back = come_back(&app, &trip).await;
    assert_error(&app, &back, "/login", "isn't linked to a hub account").await;
    assert_guest(&app, &back).await;
    assert_eq!(User::query().count().await?, 1);
    assert_eq!(SsoIdentity::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_subject_in_another_case_is_another_person(app: Application) -> laravel::Result<()> {
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;

    assert!(SsoIdentity::of_subject(&provider, SUBJECT).await?.is_some());
    assert!(
        SsoIdentity::of_subject(&provider, &SUBJECT.to_lowercase())
            .await?
            .is_none()
    );
    drop(app);

    Ok(())
}

#[laravel::test]
async fn a_callback_works_once(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));
    let first = come_back(&app, &trip).await;
    linked(&account("egor@example.test").await?, &provider).await?;

    let replay = app
        .get(format!("/auth/sso/callback?code={CODE}&state={}", trip.state))
        .with_cookies_from(&first)
        .await;
    assert_error(&app, &replay, "/login", "already used or has expired").await;
    assert_guest(&app, &replay).await;

    Ok(())
}

#[laravel::test]
async fn a_callback_nobody_started_is_refused(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    account("egor@example.test").await?;

    let back = app.get(format!("/auth/sso/callback?code={CODE}&state=forged")).await;
    assert_error(&app, &back, "/login", "already used or has expired").await;
    idp.http.assert_nothing_sent();

    Ok(())
}

/// Behind the hub's own proxy every guest has the same address, so one of them must not be able to
/// use up the way in for the others.
#[laravel::test]
async fn a_flood_of_guests_leaves_the_way_in_open(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;

    for _ in 0..40 {
        app.get("/auth/sso/callback?state=forged")
            .await
            .assert_redirect_to("/login");
        idp.leave(&app, &provider).await;
    }

    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));
    come_back(&app, &trip).await.assert_redirect_to("/");

    Ok(())
}

#[laravel::test]
async fn a_provider_that_is_down_is_not_asked_on_every_click(app: Application) -> laravel::Result<()> {
    let provider = provider().await?;
    let path = format!("/auth/sso/{}/redirect", provider.uuid);
    let down = client::fake().with("https://idp.test/*", client::response().status(502));
    for _ in 0..40 {
        app.get(&path).await.assert_redirect_to("/login");
    }
    down.assert_sent_count(6);
    drop(down);

    app.travel(11.seconds());
    let idp = Idp::start();
    idp.leave(&app, &provider).await;

    Ok(())
}

#[laravel::test]
async fn another_state_or_a_late_answer_is_refused(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;

    let trip = idp.leave(&app, &provider).await;
    let forged = app
        .get(format!("/auth/sso/callback?code={CODE}&state=forged"))
        .with_cookies_from(&trip.response)
        .await;
    assert_error(&app, &forged, "/login", "already used or has expired").await;

    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));
    app.travel(11.minutes());
    let late = come_back(&app, &trip).await;
    assert_error(&app, &late, "/login", "already used or has expired").await;
    idp.http
        .assert_not_sent(|request| request.url() == "https://idp.test/token");

    Ok(())
}

#[laravel::test]
async fn a_token_with_another_nonce_is_refused(app: Application) -> laravel::Result<()> {
    assert_token_refused(&app, |claims| claims["nonce"] = json!("another")).await
}

#[laravel::test]
async fn a_token_without_a_nonce_is_refused(app: Application) -> laravel::Result<()> {
    assert_token_refused(&app, |claims| claims["nonce"] = Value::Null).await
}

#[laravel::test]
async fn a_token_for_another_application_is_refused(app: Application) -> laravel::Result<()> {
    assert_token_refused(&app, |claims| claims["aud"] = json!("grafana")).await
}

#[laravel::test]
async fn a_token_another_application_asked_for_is_refused(app: Application) -> laravel::Result<()> {
    assert_token_refused(&app, |claims| {
        claims["aud"] = json!([CLIENT, "grafana"]);
        claims["azp"] = json!("grafana");
    })
    .await
}

#[laravel::test]
async fn a_token_from_another_issuer_is_refused(app: Application) -> laravel::Result<()> {
    assert_token_refused(&app, |claims| claims["iss"] = json!("https://idp.test/other/")).await
}

#[laravel::test]
async fn an_expired_token_is_refused(app: Application) -> laravel::Result<()> {
    assert_token_refused(&app, |claims| {
        claims["exp"] = json!(laravel::time::Timestamp::now().as_second() - 61);
    })
    .await
}

#[laravel::test]
async fn a_token_the_provider_did_not_sign_is_refused(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;

    for forge in [
        // The provider's key id over someone else's key.
        |idp: &Idp, claims: &Value| idp.signed(&json!({ "alg": "ES256", "kid": "ec" }), claims, &ec_key()),
        // A key the provider doesn't publish.
        |idp: &Idp, claims: &Value| idp.signed(&json!({ "alg": "ES256", "kid": "new" }), claims, &idp.key),
        // No signature at all.
        |_: &Idp, claims: &Value| format!("{}.", unsigned(&json!({ "alg": "none" }), claims)),
        // The client secret as an HMAC key.
        |_: &Idp, claims: &Value| {
            let message = unsigned(&json!({ "alg": "HS256" }), claims);
            let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, SECRET.as_bytes());
            format!(
                "{message}.{}",
                encode(ring::hmac::sign(&key, message.as_bytes()).as_ref())
            )
        },
        // Claims changed after signing.
        |idp: &Idp, claims: &Value| {
            let header = json!({ "alg": "ES256", "kid": "ec" });
            let token = idp.signed(&header, &json!({ "sub": "someone else" }), &idp.key);
            let signature = token.rsplit_once('.').unwrap().1;
            format!("{}.{signature}", unsigned(&header, claims))
        },
    ] {
        let trip = idp.leave(&app, &provider).await;
        idp.hand_out_raw(forge(&idp, &idp.claims(&trip)));
        let back = come_back(&app, &trip).await;
        assert_error(&app, &back, "/login", "Signing in with Authentik failed").await;
        assert_guest(&app, &back).await;
    }

    Ok(())
}

#[laravel::test]
async fn an_answer_naming_another_provider_is_refused(app: Application) -> laravel::Result<()> {
    let idp = Idp::with_discovery(json!({ "authorization_response_iss_parameter_supported": true }));
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;

    for (iss, page) in [
        ("&iss=https://evil.test/", "/login"),
        ("", "/login"),
        ("&iss=https://idp.test/hub/", "/"),
    ] {
        let trip = idp.leave(&app, &provider).await;
        idp.hand_out(&idp.claims(&trip));
        app.get(format!("/auth/sso/callback?code={CODE}&state={}{iss}", trip.state))
            .with_cookies_from(&trip.response)
            .await
            .assert_redirect_to(page);
    }

    Ok(())
}

#[laravel::test]
async fn declining_at_the_provider_goes_back_to_the_login_page(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    account("egor@example.test").await?;
    let trip = idp.leave(&app, &provider).await;

    let back = app
        .get(format!(
            "/auth/sso/callback?error=access_denied&error_description=%3Cb%3Ex%3C%2Fb%3E&state={}",
            trip.state
        ))
        .with_cookies_from(&trip.response)
        .await;
    assert_error(&app, &back, "/login", "Authentik didn't sign you in.").await;

    Ok(())
}

#[laravel::test]
async fn a_provider_turned_off_neither_starts_nor_finishes_a_sign_in(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let mut provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;
    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));
    update!(provider { enabled: false }).await?;

    let back = come_back(&app, &trip).await;
    assert_error(&app, &back, "/login", "turned off").await;
    assert_guest(&app, &back).await;

    let start = app.get(format!("/auth/sso/{}/redirect", provider.uuid)).await;
    assert_error(&app, &start, "/login", "turned off").await;
    app.get("/login").await.assert_inertia().equals("providers", json!([]));

    Ok(())
}

#[laravel::test]
async fn an_unlocked_account_links_itself_and_then_signs_in(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    let user = account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;

    let trip = idp.leave_to_link(&app, &provider, &session).await;
    idp.hand_out(&idp.claims(&trip));
    let back = app
        .get(format!("/auth/sso/callback?code={CODE}&state={}", trip.state))
        .with_cookies_from(&session)
        .await;
    back.assert_redirect_to(PAGE);

    app.get(PAGE)
        .with_cookies_from(&session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Settings/Accounts")
        .equals("providers.0.accounts", 1)
        .equals("providers.0.identity.email", "egor@idp.test")
        .equals("redirect_uri", app::support::oidc::redirect_uri());
    let identity = SsoIdentity::query().first_or_fail().await?;
    assert_eq!((identity.user_id, identity.subject.as_str()), (user.id, SUBJECT));

    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));
    let login = come_back(&app, &trip).await;
    login.assert_redirect_to("/");
    app.get("/servers").with_cookies_from(&login).await.assert_status(403);

    Ok(())
}

#[laravel::test]
async fn linking_needs_the_same_account_still_unlocked(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;

    let trip = idp.leave_to_link(&app, &provider, &session).await;
    idp.hand_out(&idp.claims(&trip));
    app.delete("/unlock")
        .with_cookies_from(&session)
        .await
        .assert_redirect_to("/");
    app.get(format!("/auth/sso/callback?code={CODE}&state={}", trip.state))
        .with_cookies_from(&session)
        .await
        .assert_redirect_to(PAGE);
    assert_eq!(SsoIdentity::query().count().await?, 0);
    idp.http
        .assert_not_sent(|request| request.url() == "https://idp.test/token");

    let session = unlocked(&app, "egor@example.test").await;
    let trip = idp.leave_to_link(&app, &provider, &session).await;
    idp.hand_out(&idp.claims(&trip));
    let other = account("friend@example.test").await?;
    app.get(format!("/auth/sso/callback?code={CODE}&state={}", trip.state))
        .with_cookies_from(&session)
        .acting_as(&other)
        .await
        .assert_redirect_to(PAGE);
    assert_eq!(SsoIdentity::query().count().await?, 0);

    Ok(())
}

/// A subject means something only at the issuer that named it. Kept under another issuer's
/// provider, it would let whoever has it there into this account.
#[laravel::test]
async fn a_provider_changed_while_its_answer_is_checked_links_and_signs_in_nobody(
    app: Application,
) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    account("egor@example.test").await?;
    let move_away = || {
        at_once(
            db::table("sso_providers").update(db::values! { issuer: "https://other.test/", discovery: None::<String> }),
        )
        .unwrap();
    };

    let session = unlocked(&app, "egor@example.test").await;
    let trip = idp.leave_to_link(&app, &provider, &session).await;
    idp.hand_out(&idp.claims(&trip));
    *idp.meanwhile.lock().unwrap() = Some(Box::new(move_away));
    let back = app
        .get(format!("/auth/sso/callback?code={CODE}&state={}", trip.state))
        .with_cookies_from(&session)
        .await;
    assert_error(&app, &back, PAGE, "was changed in the meantime").await;
    assert_eq!(SsoIdentity::query().count().await?, 0);

    // The same subject, linked at the new issuer before the old one's answer has been checked.
    db::table("sso_providers")
        .update(db::values! { issuer: ISSUER })
        .await?;
    let user = account("friend@example.test").await?;
    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));
    *idp.meanwhile.lock().unwrap() = Some(Box::new({
        let provider = provider.clone();
        move || {
            move_away();
            at_once(linked(&user, &provider)).unwrap();
        }
    }));
    let back = come_back(&app, &trip).await;
    assert_error(&app, &back, "/login", "was changed in the meantime").await;
    assert_guest(&app, &back).await;

    Ok(())
}

#[laravel::test]
async fn a_trip_ends_when_its_provider_changes_on_the_way(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let mut provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;
    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));
    update!(provider { scopes: "openid" }).await?;

    let back = come_back(&app, &trip).await;
    assert_error(&app, &back, "/login", "was changed in the meantime").await;
    assert_guest(&app, &back).await;
    idp.http
        .assert_not_sent(|request| request.url() == "https://idp.test/token");

    Ok(())
}

/// The kept secret would go to whatever token endpoint the new issuer names.
#[laravel::test]
async fn another_issuer_or_client_needs_its_own_secret(app: Application) -> laravel::Result<()> {
    let _idp = Idp::start().http.with(
        "https://other.test/.well-known/openid-configuration",
        json!({
            "issuer": "https://other.test",
            "authorization_endpoint": "https://other.test/authorize",
            "token_endpoint": "https://other.test/token",
            "jwks_uri": "https://other.test/keys",
        }),
    );
    let provider = provider().await?;
    account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;
    let save = |changes: &[(&'static str, &'static str)]| {
        app.put(format!("/settings/sso-providers/{}", provider.uuid))
            .with_cookies_from(&session)
            .from(PAGE)
            .form(form(changes))
    };

    for change in [("issuer", "https://other.test"), ("client_id", "other")] {
        save(&[change, ("client_secret", "")])
            .await
            .assert_redirect_back_with_errors(&["client_secret"]);
    }
    let kept = SsoProvider::find_or_fail(provider.id).await?;
    assert_eq!((kept.issuer.as_str(), kept.client_id.as_str()), (ISSUER, CLIENT));

    // Another spelling of the same issuer is no other issuer.
    save(&[("client_secret", "")])
        .await
        .assert_redirect_to(PAGE)
        .assert_session_missing("errors");
    save(&[("issuer", "https://other.test"), ("client_secret", "fresh")])
        .await
        .assert_redirect_to(PAGE)
        .assert_session_missing("errors");
    let moved = SsoProvider::find_or_fail(provider.id).await?;
    assert_eq!(moved.issuer, "https://other.test");
    assert_eq!(moved.client_secret.reveal().as_deref(), Some("fresh"));

    Ok(())
}

#[laravel::test]
async fn an_identity_belongs_to_one_account(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    let first = account("egor@example.test").await?;
    let identity = linked(&first, &provider).await?;
    account("friend@example.test").await?;
    let session = unlocked(&app, "friend@example.test").await;

    let trip = idp.leave_to_link(&app, &provider, &session).await;
    idp.hand_out(&idp.claims(&trip));
    let back = app
        .get(format!("/auth/sso/callback?code={CODE}&state={}", trip.state))
        .with_cookies_from(&session)
        .await;
    back.assert_redirect_to(PAGE);
    assert_eq!(SsoIdentity::find_or_fail(identity.id).await?.user_id, first.id);
    assert_eq!(SsoIdentity::query().count().await?, 1);

    app.delete(format!("/settings/sso-identities/{}", identity.uuid))
        .with_cookies_from(&session)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn unlinking_needs_full_access_and_ends_that_way_in(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    let user = account("egor@example.test").await?;
    let identity = linked(&user, &provider).await?;
    let path = format!("/settings/sso-identities/{}", identity.uuid);

    app.delete(&path).acting_as(&user).await.assert_status(403);
    assert_eq!(SsoIdentity::query().count().await?, 1);

    let session = unlocked(&app, "egor@example.test").await;
    app.delete(&path)
        .with_cookies_from(&session)
        .await
        .assert_redirect_to(PAGE);

    let trip = idp.leave(&app, &provider).await;
    idp.hand_out(&idp.claims(&trip));
    let back = come_back(&app, &trip).await;
    back.assert_redirect_to("/login");
    assert_guest(&app, &back).await;

    Ok(())
}

fn form(changes: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    let mut form = vec![
        ("name", "Authentik"),
        ("issuer", "https://idp.test/hub"),
        ("client_id", CLIENT),
        ("client_secret", SECRET),
    ];
    for (name, value) in changes {
        form.retain(|(field, _)| field != name);
        form.push((name, value));
    }

    form
}

#[laravel::test]
async fn a_provider_is_added_once_its_discovery_answers(app: Application) -> laravel::Result<()> {
    let _idp = Idp::start();
    account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;
    let add = |fields| {
        app.post("/settings/sso-providers")
            .with_cookies_from(&session)
            .from(PAGE)
            .form(fields)
    };

    for issuer in [
        "http://idp.test/hub",
        "https://idp.test/nothing-here",
        "https://user:pass@idp.test/hub",
        "idp.test",
    ] {
        add(form(&[("issuer", issuer)]))
            .await
            .assert_redirect_back_with_errors(&["issuer"]);
    }
    add(form(&[("client_secret", "")]))
        .await
        .assert_redirect_back_with_errors(&["client_secret"]);
    assert_eq!(SsoProvider::query().count().await?, 0);

    add(form(&[])).await.assert_redirect_to(PAGE);
    let provider = SsoProvider::query().first_or_fail().await?;
    assert_eq!(provider.issuer, ISSUER, "the provider's own spelling is kept");
    assert_eq!(provider.scopes, "openid email");
    assert!(provider.enabled);

    let page = app.get(PAGE).with_cookies_from(&session).await;
    let props = json!(page.assert_inertia().page()).to_string();
    assert!(!props.contains("s3cret"), "the secret never reaches the page");

    Ok(())
}

#[laravel::test]
async fn a_refused_form_keeps_the_client_secret_out_of_the_session(app: Application) -> laravel::Result<()> {
    let _idp = Idp::start();
    let provider = provider().await?;
    account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;
    let path = format!("/settings/sso-providers/{}", provider.uuid);

    // Refused by the handler, and by the rules before it.
    for (field, value) in [("issuer", "http://idp.test/hub"), ("name", "")] {
        for request in [app.post("/settings/sso-providers"), app.put(&path)] {
            request
                .with_cookies_from(&session)
                .from(PAGE)
                .form(form(&[(field, value)]))
                .await
                .assert_redirect_back_with_errors(&[field])
                .assert_session_missing_input("client_secret");
        }
    }

    Ok(())
}

#[laravel::test]
async fn endpoints_on_the_hubs_own_machine_need_an_issuer_there(app: Application) -> laravel::Result<()> {
    let document = |issuer: &str, token_endpoint: &str| {
        json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/authorize"),
            "token_endpoint": token_endpoint,
            "jwks_uri": format!("{issuer}/keys"),
        })
    };

    for endpoint in [
        "http://127.0.0.1:9000/t",
        "http://localhost:9000/t",
        "http://[::1]:9000/t",
        "https://127.0.0.1:9000/t",
        "https://[::ffff:127.0.0.1]/t",
        "https://0.0.0.0/t",
        "https://localhost./t",
        "http://idp.test/t",
    ] {
        let _idp = client::fake().with("https://idp.test/*", document("https://idp.test", endpoint));
        assert!(
            app::support::oidc::discover("https://idp.test", false).await.is_err(),
            "{endpoint}"
        );
    }

    let local = "http://127.0.0.1:9000";
    let _idp = client::fake().with("http://127.0.0.1:9000/*", document(local, "http://127.0.0.1:9000/t"));
    assert!(app::support::oidc::discover(local, false).await.is_ok());
    drop(app);

    Ok(())
}

/// The kept discovery document is used for an hour, so every request checks where it goes.
#[laravel::test]
async fn a_sign_in_follows_endpoints_onto_a_local_network_only_for_an_issuer_saved_there(
    app: Application,
) -> laravel::Result<()> {
    let user = account("egor@example.test").await?;

    for (endpoint, url) in [("token_endpoint", LOCAL_TOKEN), ("jwks_uri", LOCAL_KEYS)] {
        for on_local_network in [false, true] {
            SsoProvider::query().delete().await?;
            let idp = Idp::with_discovery(json!({ endpoint: url }));
            let mut provider = provider().await?;
            update!(provider {
                on_local_network: Some(on_local_network)
            })
            .await?;
            linked(&user, &provider).await?;

            let trip = idp.leave(&app, &provider).await;
            idp.hand_out(&idp.claims(&trip));
            let back = come_back(&app, &trip).await;
            if on_local_network {
                back.assert_redirect_to("/");
                idp.http.assert_sent(move |request| request.url() == url);
            } else {
                assert_error(&app, &back, "/login", "Signing in with Authentik failed").await;
                idp.http.assert_not_sent(move |request| request.url() == url);
            }
        }
    }

    Ok(())
}

#[laravel::test]
async fn saving_and_testing_name_an_endpoint_no_sign_in_could_reach(app: Application) -> laravel::Result<()> {
    let provider = provider().await?;
    account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;

    for (endpoint, url) in [("token_endpoint", LOCAL_TOKEN), ("jwks_uri", LOCAL_KEYS)] {
        let idp = Idp::with_discovery(json!({ endpoint: url }));

        app.post("/settings/sso-providers")
            .with_cookies_from(&session)
            .from(PAGE)
            .form(form(&[]))
            .await
            .assert_redirect_back_with_errors(&["issuer"]);
        assert_eq!(SsoProvider::query().count().await?, 1);

        app.post(format!("/settings/sso-providers/{}/checks", provider.uuid))
            .with_cookies_from(&session)
            .await
            .assert_redirect_to(PAGE);
        let page = app.get(PAGE).with_cookies_from(&session).await;
        let shown = json!(page.assert_inertia().page()).to_string();
        assert!(shown.contains("10.0.0.1 leads to"), "{shown}");
        idp.http.assert_not_sent(move |request| request.url() == url);
    }

    Ok(())
}

/// Whoever runs the issuer's DNS can move it, so only saving the provider decides this again.
#[laravel::test]
async fn saving_a_provider_decides_whether_it_is_on_a_local_network(app: Application) -> laravel::Result<()> {
    let discovery = |issuer: &str| {
        json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/authorize"),
            "token_endpoint": format!("{issuer}/token"),
            "jwks_uri": format!("{issuer}/keys"),
        })
    };
    let (local, public) = ("https://192.168.0.5", "https://203.0.113.7");
    let _idp = client::fake()
        .with("https://192.168.0.5/*", discovery(local))
        .with("https://203.0.113.7/*", discovery(public));
    account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;
    let stored = async || {
        SsoProvider::query()
            .first_or_fail()
            .await
            .map(|provider| provider.on_local_network)
    };

    app.post("/settings/sso-providers")
        .with_cookies_from(&session)
        .from(PAGE)
        .form(form(&[("issuer", local)]))
        .await
        .assert_redirect_to(PAGE);
    assert_eq!(stored().await?, Some(true));
    let mut provider = SsoProvider::query().first_or_fail().await?;
    let path = format!("/settings/sso-providers/{}", provider.uuid);
    let save = |issuer: &'static str| {
        app.put(&path)
            .with_cookies_from(&session)
            .from(PAGE)
            .form(form(&[("issuer", issuer), ("enabled", "1")]))
    };

    save(public).await.assert_redirect_to(PAGE);
    assert_eq!(stored().await?, Some(false));

    // As if its name led elsewhere when it was saved. A sign-in doesn't notice, saving does.
    update!(provider {
        issuer: local,
        on_local_network: Some(false)
    })
    .await?;
    app.get(format!("/auth/sso/{}/redirect", provider.uuid)).await;
    assert_eq!(stored().await?, Some(false));
    save(local).await.assert_redirect_to(PAGE);
    assert_eq!(stored().await?, Some(true));

    // A provider from before this was kept settles it at its first use.
    update!(provider {
        on_local_network: None::<bool>
    })
    .await?;
    app.get(format!("/auth/sso/{}/redirect", provider.uuid)).await;
    assert_eq!(stored().await?, Some(true));

    // The only way in stays open, whatever its name leads to while it is saved.
    update!(provider {
        issuer: public,
        on_local_network: Some(true),
        required_since: laravel::now().timestamp(),
    })
    .await?;
    save(public).await.assert_redirect_to(PAGE);
    assert_eq!(stored().await?, Some(true));

    Ok(())
}

/// Over a real socket: the HTTP fake answers all at once.
#[laravel::test]
async fn a_provider_that_trickles_its_answer_is_given_up_on(app: Application) -> laravel::Result<()> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let issuer = format!("http://{}", listener.local_addr()?);
    std::thread::spawn(move || {
        use std::io::{Read, Write};

        let (mut socket, _) = listener.accept().unwrap();
        let _ = socket.read(&mut [0; 4096]);
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\n");
        while socket.write_all(b" ").is_ok() {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });

    let answer = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        app::support::oidc::discover(&issuer, false),
    )
    .await;
    assert!(answer.expect("the hub gives up by itself").is_err());
    drop(app);

    Ok(())
}

#[laravel::test]
async fn a_document_of_another_issuer_is_asked_for_again(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let mut provider = provider().await?;
    let mut old = provider.current_discovery().await?.unwrap();
    old.issuer = "https://old.test".to_owned();
    old.token_endpoint = "https://old.test/token".to_owned();
    // What a slow request leaves behind when the issuer changes under it.
    update!(provider { discovery: Some(old) }).await?;

    let found = provider.current_discovery().await?.unwrap();
    assert_eq!(
        (found.issuer.as_str(), found.token_endpoint.as_str()),
        (ISSUER, "https://idp.test/token")
    );
    drop((idp, app));

    Ok(())
}

#[laravel::test]
async fn an_issuer_with_linked_accounts_stays(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;
    let session = unlocked(&app, "egor@example.test").await;
    let path = format!("/settings/sso-providers/{}", provider.uuid);

    app.put(&path)
        .with_cookies_from(&session)
        .from(PAGE)
        .form(form(&[("issuer", ISSUER), ("client_secret", ""), ("name", "Home")]))
        .await
        .assert_redirect_to(PAGE);
    let saved = SsoProvider::find_or_fail(provider.id).await?;
    assert_eq!((saved.name.as_str(), saved.enabled), ("Home", false));
    assert_eq!(
        saved.client_secret.reveal().as_deref(),
        Some(SECRET),
        "an empty secret keeps the stored one"
    );
    idp.http.assert_nothing_sent();
    drop(idp);

    let _elsewhere = client::fake().with(
        "https://other.test/.well-known/openid-configuration",
        json!({
            "issuer": "https://other.test",
            "authorization_endpoint": "https://other.test/authorize",
            "token_endpoint": "https://other.test/token",
            "jwks_uri": "https://other.test/keys",
        }),
    );
    app.put(&path)
        .with_cookies_from(&session)
        .from(PAGE)
        .form(form(&[("issuer", "https://other.test")]))
        .await
        .assert_redirect_back_with_errors(&["issuer"]);
    assert_eq!(SsoProvider::find_or_fail(provider.id).await?.issuer, ISSUER);

    app.delete(&path)
        .with_cookies_from(&session)
        .await
        .assert_redirect_to(PAGE);
    assert_eq!(SsoIdentity::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_connection_test_says_what_is_wrong(app: Application) -> laravel::Result<()> {
    let provider = provider().await?;
    account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;
    let discovery = |extra: Value| {
        let mut discovery = json!({
            "issuer": ISSUER,
            "authorization_endpoint": "https://idp.test/authorize",
            "token_endpoint": "https://idp.test/token",
            "jwks_uri": "https://idp.test/keys",
        });
        discovery
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        discovery
    };
    let rsa = json!({ "keys": [{ "kty": "RSA", "n": &RSA["n"], "e": &RSA["e"] }] });

    for (discovery, keys, answer) in [
        (
            discovery(json!({})),
            rsa.clone(),
            "with 1 signing key the hub can check",
        ),
        (json!({}), rsa.clone(), "didn't answer with the JSON"),
        (
            discovery(json!({ "issuer": "https://idp.test/hub" })),
            rsa.clone(),
            "calls itself https://idp.test/hub.",
        ),
        (
            discovery(json!({ "id_token_signing_alg_values_supported": ["HS256"] })),
            rsa,
            "signs ID tokens with HS256",
        ),
        (
            discovery(json!({})),
            json!({}),
            "https://idp.test/keys lists no signing key",
        ),
        (
            discovery(json!({})),
            json!({ "keys": [{ "kty": "RSA", "use": "enc", "n": &RSA["n"], "e": &RSA["e"] }] }),
            "https://idp.test/keys lists no signing key",
        ),
    ] {
        let _idp = client::fake()
            .with("https://idp.test/hub/.well-known/openid-configuration", discovery)
            .with("https://idp.test/keys", keys)
            .prevent_stray_requests();
        let tested = app
            .post(format!("/settings/sso-providers/{}/checks", provider.uuid))
            .with_cookies_from(&session)
            .await;
        tested.assert_redirect_to(PAGE);
        let page = app.get(PAGE).with_cookies_from(&session).await;
        let shown = json!(page.assert_inertia().page()).to_string();
        assert!(shown.contains(answer), "expected {answer:?} in {shown}");
    }

    Ok(())
}

const ENFORCEMENT: &str = "/settings/sso-enforcement";

/// Signs in through the provider, unlocks with the password and turns password logins off.
async fn enforced(app: &Application, idp: &Idp, provider: &SsoProvider) -> TestResponse {
    let session = signed_in_and_unlocked(app, idp, provider).await;
    app.post(ENFORCEMENT)
        .with_cookies_from(&session)
        .await
        .assert_redirect_to(PAGE);

    session
}

async fn signed_in_and_unlocked(app: &Application, idp: &Idp, provider: &SsoProvider) -> TestResponse {
    let trip = idp.leave(app, provider).await;
    idp.hand_out(&idp.claims(&trip));
    let login = come_back(app, &trip).await;
    login.assert_redirect_to("/");

    let unlock = app
        .post("/unlock")
        .with_cookies_from(&login)
        .form([("password", "correct-horse")])
        .await;
    app.get(PAGE).with_cookies_from(&unlock).await.assert_ok();

    unlock
}

#[laravel::test]
async fn enforced_sign_in_refuses_passwords_until_the_console_allows_them(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    let user = account("egor@example.test").await?;
    linked(&user, &provider).await?;
    account("friend@example.test").await?;
    let remembered = app
        .post("/login")
        .form([("email", "egor@example.test"), ("password", "correct-horse")])
        .await;
    remembered.assert_cookie_present("remember_web");
    let log_in = |email| {
        app.post("/login")
            .form([("email", email), ("password", "correct-horse")])
    };

    let session = enforced(&app, &idp, &provider).await;
    app.get(PAGE)
        .with_cookies_from(&session)
        .await
        .assert_inertia()
        .equals("enforcement.on", true)
        .equals("enforcement.unlinked", json!(["friend@example.test"]));

    for email in ["egor@example.test", "friend@example.test"] {
        let refused = log_in(email).await;
        assert_error(&app, &refused, "/login", "Password logins are off").await;
        assert_guest(&app, &refused).await;
    }
    app.get("/login")
        .await
        .assert_inertia()
        .equals("wayOut", "cargo run -- hub:sso-off");
    assert!(User::find_or_fail(user.id).await?.remember_token.is_none());

    // The provider still opens the startpage, and the password still unlocks.
    signed_in_and_unlocked(&app, &idp, &provider).await;

    // Even when nothing in the provider's row can be decrypted any more.
    db::table("sso_providers")
        .update(db::values! { client_secret: "made with another APP_KEY" })
        .await?;
    app.command("hub:sso-off")
        .await
        .assert_successful()
        .assert_error_output_contains("Password logins are on again");
    log_in("friend@example.test").await.assert_redirect_to("/");
    app.command("hub:sso-off")
        .await
        .assert_successful()
        .assert_error_output_contains("already on");

    Ok(())
}

#[laravel::test]
async fn enforcing_needs_a_session_the_provider_opened_as_it_is_now(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let mut provider = provider().await?;
    linked(&account("egor@example.test").await?, &provider).await?;
    let refused = async |session: &TestResponse| -> laravel::Result<()> {
        app.post(ENFORCEMENT)
            .with_cookies_from(session)
            .await
            .assert_redirect_to(PAGE);
        assert!(!SsoProvider::is_required().await?);
        app.get(PAGE)
            .with_cookies_from(session)
            .await
            .assert_inertia()
            .equals("enforcement.proven", Value::Null);

        Ok(())
    };

    refused(&unlocked(&app, "egor@example.test").await).await?;

    let session = signed_in_and_unlocked(&app, &idp, &provider).await;
    update!(provider {
        client_secret: "a typo"
    })
    .await?;
    refused(&session).await?;

    update!(provider { client_secret: SECRET }).await?;
    app.post(ENFORCEMENT).with_cookies_from(&session).await;
    assert!(SsoProvider::is_required().await?);

    app.delete(ENFORCEMENT)
        .with_cookies_from(&session)
        .await
        .assert_redirect_to(PAGE);
    assert!(!SsoProvider::is_required().await?);

    Ok(())
}

#[laravel::test]
async fn the_only_way_in_stays_as_it_was_proven(app: Application) -> laravel::Result<()> {
    let idp = Idp::start();
    let provider = provider().await?;
    let identity = linked(&account("egor@example.test").await?, &provider).await?;
    let session = enforced(&app, &idp, &provider).await;
    let path = format!("/settings/sso-providers/{}", provider.uuid);
    let save = |changes: &[(&'static str, &'static str)]| {
        app.put(&path)
            .with_cookies_from(&session)
            .from(PAGE)
            .form(form(&[&[("issuer", ISSUER), ("enabled", "1")], changes].concat()))
    };

    for (field, value) in [
        ("enabled", "0"),
        ("issuer", "https://other.test"),
        ("client_id", "other"),
        ("client_secret", "a typo"),
        ("scopes", "openid"),
    ] {
        save(&[(field, value)]).await.assert_redirect_back_with_errors(&[field]);
    }
    save(&[("name", "Home"), ("button_label", "Go")])
        .await
        .assert_redirect_to(PAGE);

    // A secret that a changed APP_KEY has lost is the exception: entering it again is the repair.
    db::table("sso_providers")
        .update(db::values! { client_secret: "made with another APP_KEY" })
        .await?;
    save(&[]).await.assert_redirect_to(PAGE);
    let repaired = SsoProvider::find_or_fail(provider.id).await?;
    assert_eq!(repaired.client_secret.reveal().as_deref(), Some(SECRET));

    for path in [path.clone(), format!("/settings/sso-identities/{}", identity.uuid)] {
        app.delete(&path)
            .with_cookies_from(&session)
            .await
            .assert_redirect_to(PAGE);
    }
    assert_eq!(SsoProvider::query().count().await?, 1);
    assert_eq!(SsoIdentity::query().count().await?, 1);

    app.post("/settings/accounts")
        .with_cookies_from(&session)
        .from("/settings/accounts")
        .form([
            ("name", "Friend"),
            ("email", "friend@example.test"),
            ("password", "correct-horse"),
            ("password_confirmation", "correct-horse"),
        ])
        .await
        .assert_redirect_back_with_errors(&["email"]);
    assert_eq!(User::query().count().await?, 1);

    // Nor may the last account that can sign in go, however many others there are.
    account("friend@example.test").await?;
    let own = User::find_or_fail(identity.user_id).await?;
    app.delete(format!("/settings/accounts/{}", own.uuid))
        .with_cookies_from(&session)
        .await
        .assert_redirect();
    assert_eq!(User::query().count().await?, 2);

    Ok(())
}

/// On a database file of its own, where every request has its own connection.
fn app_with_connections() -> Application {
    let file = concat!(env!("CARGO_TARGET_TMPDIR"), "/panel_sso.sqlite");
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

/// Turning password logins off rests on a link. Whatever takes that link away at the same moment
/// must notice, or be noticed: together they would leave no way in. So each overtakes the other
/// after every statement about sign-in providers. Nor may an enforcement that was accepted be undone
/// without a word: its owner was told that passwords are off.
#[laravel::test(app = app_with_connections)]
async fn password_logins_never_go_together_with_the_last_link(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let idp = Idp::start();
    let overtaker = Overtaker::listen();
    let (mut locked_out, mut undone) = (Vec::new(), Vec::new());

    for ending in [
        "unlink",
        "delete the account",
        "turn the provider off",
        "remove the provider",
    ] {
        for enforcing_first in [true, false] {
            for statement in 1.. {
                SsoProvider::query().delete().await?;
                User::query().delete().await?;
                let provider = provider().await?;
                let user = account("egor@example.test").await?;
                let identity = linked(&user, &provider).await?;
                account("friend@example.test").await?;
                let session = signed_in_and_unlocked(&app, &idp, &provider).await;
                let friend = unlocked(&app, "friend@example.test").await;
                // Accepting an enforcement clears these, which shows later that it happened.
                db::table("users")
                    .update(db::values! { remember_token: "kept" })
                    .await?;

                let enforce = app.post(ENFORCEMENT).with_cookies_from(&session);
                let end = match ending {
                    "unlink" => app
                        .delete(format!("/settings/sso-identities/{}", identity.uuid))
                        .with_cookies_from(&session),
                    "delete the account" => app
                        .delete(format!("/settings/accounts/{}", user.uuid))
                        .with_cookies_from(&friend),
                    "turn the provider off" => app
                        .put(format!("/settings/sso-providers/{}", provider.uuid))
                        .with_cookies_from(&friend)
                        .form(form(&[("issuer", ISSUER), ("enabled", "0")])),
                    _ => app
                        .delete(format!("/settings/sso-providers/{}", provider.uuid))
                        .with_cookies_from(&friend),
                };
                let (first, second) = if enforcing_first {
                    (enforce, end)
                } else {
                    (end, enforce)
                };

                overtaker.wait_for(statement, second.into_future());
                first.await;
                if !overtaker.finish().await {
                    assert!(statement > 1, "{ending}: nothing was overtaken");
                    break;
                }

                let off = SsoProvider::query()
                    .filter(!SsoProvider::required_since.is_null())
                    .exists()
                    .await?;
                let open = SsoIdentity::query().exists().await?
                    && SsoProvider::query()
                        .filter(SsoProvider::enabled.eq(true))
                        .exists()
                        .await?;
                if off && !open {
                    locked_out.push((ending, enforcing_first, statement));
                }
                let accepted = User::query().filter(User::remember_token.is_null()).exists().await?;
                if accepted && !off {
                    undone.push((ending, enforcing_first, statement));
                }
            }
        }
    }
    assert!(
        locked_out.is_empty(),
        "(ending, enforcing first, statement): {locked_out:?}"
    );
    assert!(undone.is_empty(), "(ending, enforcing first, statement): {undone:?}");

    Ok(())
}

type Overtaking = Pin<Box<dyn Future<Output = TestResponse> + Send>>;

/// Runs one request in the middle of another, right after a chosen statement of that one.
#[derive(Clone, Default)]
struct Overtaker {
    /// How many statements about sign-in providers to let pass, and what to run then.
    next: Arc<Mutex<Option<(usize, Overtaking)>>>,
    /// What had to wait for the overtaken request.
    held_up: Arc<Mutex<Option<Overtaking>>>,
}

impl Overtaker {
    fn listen() -> Self {
        let overtaker = Self::default();
        db::listen({
            let overtaker = overtaker.clone();
            move |query| {
                if query.sql.contains("sso_") {
                    overtaker.count();
                }
            }
        });

        overtaker
    }

    fn wait_for(&self, statement: usize, request: Overtaking) {
        *self.next.lock().unwrap() = Some((statement, request));
    }

    fn count(&self) {
        let due = self.next.lock().unwrap().take_if(|(left, _)| {
            *left -= 1;
            *left == 0
        });
        let Some((_, mut request)) = due else { return };

        let until = Instant::now() + Duration::from_millis(300);
        let mut context = Context::from_waker(Waker::noop());
        while pin!(tokio::task::unconstrained(&mut request))
            .poll(&mut context)
            .is_pending()
        {
            if Instant::now() > until {
                *self.held_up.lock().unwrap() = Some(request);
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Answers whether the statement was ever reached.
    async fn finish(&self) -> bool {
        let held_up = self.held_up.lock().unwrap().take();
        if let Some(request) = held_up {
            request.await;
        }

        self.next.lock().unwrap().take().is_none()
    }
}

fn rsa_signature(message: &[u8]) -> Vec<u8> {
    let part = |name: &str| URL_SAFE_NO_PAD.decode(&RSA[name]).unwrap();
    let key = RsaKeyPair::from_components(&KeyPairComponents {
        public_key: PublicKeyComponents {
            n: part("n"),
            e: part("e"),
        },
        d: part("d"),
        p: part("p"),
        q: part("q"),
        dP: part("dp"),
        dQ: part("dq"),
        qInv: part("qi"),
    })
    .unwrap();
    let mut signature = vec![0; key.public().modulus_len()];
    key.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), message, &mut signature)
        .unwrap();

    signature
}

/// The example key RFC 7515 prints in appendix A.2, private half included. Public on purpose.
struct RfcKey;
static RSA: RfcKey = RfcKey;

impl std::ops::Index<&str> for RfcKey {
    type Output = str;

    fn index(&self, part: &str) -> &str {
        match part {
            "n" => {
                concat!(
                    "ofgWCuLjybRlzo0tZWJjNiuSfb4p4fAkd_wWJcyQoTbji9k0l8W26mPddxHmfHQp-Vaw-4qPCJrcS2mJPMEzP1Pt0B",
                    "m4d4QlL-yRT-SFd2lZS-pCgNMsD1W_YpRPEwOWvG6b32690r2jZ47soMZo9wGzjb_7OMg0LOL-bSf63kpaSHSXndS5",
                    "z5rexMdbBYUsLA9e-KXBdQOS-UTo7WTBEMa2R2CapHg665xsmtdVMTBQY4uDZlxvb3qCo5ZwKh9kG4LT6_I5IhlJH7",
                    "aGhyxXFvUK-DWNmoudF8NAco9_h9iaGNj8q2ethFkMLs91kzk2PAcDTW9gb54h4FRWyuXpoQ",
                )
            }
            "e" => "AQAB",
            "d" => {
                concat!(
                    "Eq5xpGnNCivDflJsRQBXHx1hdR1k6Ulwe2JZD50LpXyWPEAeP88vLNO97IjlA7_GQ5sLKMgvfTeXZx9SE-7YwVol2N",
                    "XOoAJe46sui395IW_GO-pWJ1O0BkTGoVEn2bKVRUCgu-GjBVaYLU6f3l9kJfFNS3E0QbVdxzubSu3Mkqzjkn439X0M",
                    "_V51gfpRLI9JYanrC4D4qAdGcopV_0ZHHzQlBjudU2QvXt4ehNYTCBr6XCLQUShb1juUO1ZdiYoFaFQT5Tw8bGUl_x",
                    "_jTj3ccPDVZFD9pIuhLhBOneufuBiB4cS98l2SR_RQyGWSeWjnczT0QU91p1DhOVRuOopznQ",
                )
            }
            "p" => {
                concat!(
                    "4BzEEOtIpmVdVEZNCqS7baC4crd0pqnRH_5IB3jw3bcxGn6QLvnEtfdUdiYrqBdss1l58BQ3KhooKeQTa9AB0Hw_Py",
                    "5PJdTJNPY8cQn7ouZ2KKDcmnPGBY5t7yLc1QlQ5xHdwW1VhvKn-nXqhJTBgIPgtldC-KDV5z-y2XDwGUc",
                )
            }
            "q" => {
                concat!(
                    "uQPEfgmVtjL0Uyyx88GZFF1fOunH3-7cepKmtH4pxhtCoHqpWmT8YAmZxaewHgHAjLYsp1ZSe7zFYHj7C6ul7TjeLQ",
                    "eZD_YwD66t62wDmpe_HlB-TnBA-njbglfIsRLtXlnDzQkv5dTltRJ11BKBBypeeF6689rjcJIDEz9RWdc",
                )
            }
            "dp" => {
                concat!(
                    "BwKfV3Akq5_MFZDFZCnW-wzl-CCo83WoZvnLQwCTeDv8uzluRSnm71I3QCLdhrqE2e9YkxvuxdBfpT_PI7Yz-FOKnu",
                    "1R6HsJeDCjn12Sk3vmAktV2zb34MCdy7cpdTh_YVr7tss2u6vneTwrA86rZtu5Mbr1C1XsmvkxHQAdYo0",
                )
            }
            "dq" => {
                concat!(
                    "h_96-mK1R_7glhsum81dZxjTnYynPbZpHziZjeeHcXYsXaaMwkOlODsWa7I9xXDoRwbKgB719rrmI2oKr6N3Do9U0a",
                    "jaHF-NKJnwgjMd2w9cjz3_-kyNlxAr2v4IKhGNpmM5iIgOS1VZnOZ68m6_pbLBSp3nssTdlqvd0tIiTHU",
                )
            }
            "qi" => {
                concat!(
                    "IYd7DHOhrWvxkwPQsRM2tOgrjbcrfvtQJipd-DlcxyVuuM9sQLdgjVk2oy26F0EmpScGLq2MowX7fhd_QJQ3ydy5cY",
                    "7YIBi87w93IKLEdfnbJtoOPLUW0ITrJReOgo1cq9SbsxYawBgfp_gh6A5603k2-ZQwVK0JKSHuLFkuQ3U",
                )
            }
            _ => unreachable!("the key has no {part}"),
        }
    }
}
