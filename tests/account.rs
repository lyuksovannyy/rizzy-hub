//! Settings of one's own account and of the others: sessions, the password, deleting.

use app::models::{Passkey, User};
use app::support::account_sessions::public_id;
use laravel::db::{self, col};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const FIREFOX: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:146.0) Gecko/20100101 Firefox/146.0";

/// Sessions in the database, as a real hub keeps them.
fn hub() -> Application {
    app::testing::configure()
        .with_env("SESSION_DRIVER", "database")
        .create()
}

async fn account(email: &str) -> laravel::Result<User> {
    create!(User {
        name: "Egor",
        email,
        password: "correct-horse"
    })
    .await
}

async fn login(app: &Application, email: &str) -> TestResponse {
    let login = app
        .post("/login")
        .header("user-agent", FIREFOX)
        .form([("email", email), ("password", "correct-horse")])
        .await;
    login.assert_redirect_to("/");

    login
}

async fn unlocked(app: &Application, email: &str) -> TestResponse {
    app.post("/unlock")
        .with_cookies_from(&login(app, email).await)
        .header("user-agent", FIREFOX)
        .form([("password", "correct-horse")])
        .await
}

async fn sessions(app: &Application, session: &TestResponse) -> Vec<Value> {
    let page = app
        .get("/settings")
        .header("user-agent", FIREFOX)
        .with_cookies_from(session)
        .await;
    page.assert_ok();

    json!(page.assert_inertia().page())["props"]["sessions"]
        .as_array()
        .unwrap()
        .clone()
}

async fn opens(app: &Application, session: &TestResponse) -> bool {
    app.get("/").with_cookies_from(session).await.status() == 200
}

#[laravel::test(app = crate::hub)]
async fn a_session_is_listed_and_ended_from_another_device(app: Application) -> laravel::Result<()> {
    account("egor@example.test").await?;
    account("friend@example.test").await?;
    let phone = login(&app, "egor@example.test").await;
    let friend = login(&app, "friend@example.test").await;
    let desk = login(&app, "egor@example.test").await;
    let here = app
        .post("/unlock")
        .with_cookies_from(&desk)
        .header("user-agent", FIREFOX)
        .form([("password", "correct-horse")])
        .await;

    let listed = sessions(&app, &here).await;
    assert_eq!(listed.len(), 2, "only this account's: {listed:?}");
    assert!(listed.iter().all(|s| s["device"] == "Firefox on Linux"));
    assert!(listed.iter().all(|s| s["ip"] == "127.0.0.1"));
    let ids: Vec<String> = db::table("sessions").pluck("id").await?;
    let shown = json!(listed).to_string();
    assert!(
        ids.iter().all(|id| !shown.contains(id.as_str())),
        "a session's id opens it"
    );

    let current = listed.iter().find(|s| s["current"] == true).unwrap();
    let other = listed.iter().find(|s| s["current"] == false).unwrap();
    app.delete(format!("/settings/sessions/{}", current["id"].as_str().unwrap()))
        .with_cookies_from(&here)
        .await;
    assert_eq!(sessions(&app, &here).await.len(), 2, "one's own session stays");

    let friends: String = db::table("sessions")
        .filter(col("user_id").eq(2_u64))
        .value("id")
        .await?
        .unwrap();
    let guess = app
        .delete(format!("/settings/sessions/{}", public_id(&friends)))
        .with_cookies_from(&here)
        .await;
    assert!(opens(&app, &friend).await, "another account's session is out of reach");

    // The phone also has a "remember me" cookie, which must not open a new session.
    let ended = app
        .delete(format!("/settings/sessions/{}", other["id"].as_str().unwrap()))
        .with_cookies_from(&desk)
        .with_cookies_from(&guess)
        .cookie("hub_unlock", unlock_cookie(&here))
        .await;
    ended.assert_redirect();
    ended.assert_cookie_present("remember_web");
    assert!(!opens(&app, &phone).await);
    assert!(opens(&app, &ended).await);

    Ok(())
}

fn unlock_cookie(session: &TestResponse) -> String {
    session.cookie("hub_unlock").expect("an unlock cookie")
}

#[laravel::test(app = crate::hub)]
async fn every_other_session_ends_at_once(app: Application) -> laravel::Result<()> {
    account("egor@example.test").await?;
    let others = [
        login(&app, "egor@example.test").await,
        unlocked(&app, "egor@example.test").await,
    ];
    let here = unlocked(&app, "egor@example.test").await;

    let ended = app.delete("/settings/sessions").with_cookies_from(&here).await;
    ended.assert_redirect();
    for other in &others {
        assert!(!opens(&app, other).await);
    }
    app.get("/settings")
        .with_cookies_from(&ended)
        .cookie("hub_unlock", unlock_cookie(&here))
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn a_new_password_needs_the_old_one_and_signs_out_the_rest(app: Application) -> laravel::Result<()> {
    account("egor@example.test").await?;
    let phone = login(&app, "egor@example.test").await;
    let here = unlocked(&app, "egor@example.test").await;
    let change = |current: &'static str, new: &'static str, again: &'static str| {
        app.put("/settings/password")
            .with_cookies_from(&here)
            .from("/settings")
            .form([
                ("current_password", current),
                ("password", new),
                ("password_confirmation", again),
            ])
    };

    change("wrong", "battery-staple", "battery-staple")
        .await
        .assert_redirect_back_with_errors(&["current_password"]);
    change("correct-horse", "battery-staple", "battery")
        .await
        .assert_redirect_back_with_errors(&["password"]);
    assert!(opens(&app, &phone).await);

    let changed = change("correct-horse", "battery-staple", "battery-staple").await;
    changed.assert_redirect_to("/settings");
    assert!(opens(&app, &changed).await);
    assert!(!opens(&app, &phone).await);
    app.post("/login")
        .form([("email", "egor@example.test"), ("password", "battery-staple")])
        .await
        .assert_redirect_to("/");

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn guessing_the_current_password_runs_out(app: Application) -> laravel::Result<()> {
    let user = account("egor@example.test").await?;
    let here = unlocked(&app, "egor@example.test").await;
    let before = user.password.to_owned();

    for password in ["a", "b", "c", "d", "e", "correct-horse"] {
        app.put("/settings/password")
            .with_cookies_from(&here)
            .from("/settings")
            .form([
                ("current_password", password),
                ("password", "battery-staple"),
                ("password_confirmation", "battery-staple"),
            ])
            .await
            .assert_redirect_back_with_errors(&["current_password"]);
    }
    assert!(User::find_or_fail(user.id).await?.password == before);

    Ok(())
}

#[laravel::test(app = crate::hub)]
async fn accounts_can_be_deleted_down_to_the_last(app: Application) -> laravel::Result<()> {
    let own = account("egor@example.test").await?;
    let friend = account("friend@example.test").await?;
    create!(Passkey {
        user: &friend,
        name: "Phone",
        credential: "{}"
    })
    .await?;
    let theirs = login(&app, "friend@example.test").await;
    let here = unlocked(&app, "egor@example.test").await;

    app.get("/settings/accounts")
        .with_cookies_from(&here)
        .await
        .assert_inertia()
        .component("Settings/Accounts")
        .equals("accounts.0.you", true)
        .equals("accounts.1.email", "friend@example.test")
        .equals("accounts.1.you", false)
        .has_count("providers", 0)
        .equals("enforcement.on", false);
    app.get("/settings/sign-in")
        .with_cookies_from(&here)
        .await
        .assert_redirect_to("/settings/accounts");

    app.delete(format!("/settings/accounts/{}", friend.uuid))
        .with_cookies_from(&here)
        .await
        .assert_redirect_to("/settings/accounts");
    assert_eq!(Passkey::query().count().await?, 0);
    assert!(!opens(&app, &theirs).await);

    let path = format!("/settings/accounts/{}", own.uuid);
    app.delete(&path).with_cookies_from(&here).await.assert_redirect();
    assert_eq!(User::query().count().await?, 1, "the last account stays");

    app.post("/settings/accounts")
        .with_cookies_from(&here)
        .form([
            ("name", "Next"),
            ("email", "next@example.test"),
            ("password", "correct-horse"),
            ("password_confirmation", "correct-horse"),
        ])
        .await
        .assert_redirect_to("/settings/accounts");
    let gone = app.delete(&path).with_cookies_from(&here).await;
    gone.assert_redirect_to("/login");
    assert!(!opens(&app, &gone).await);
    assert!(!opens(&app, &here).await);
    assert_eq!(User::query().first_or_fail().await?.email, "next@example.test");
    unlocked(&app, "next@example.test").await.assert_redirect_to("/");

    Ok(())
}

fn behind_a_proxy() -> Application {
    app::testing::configure()
        .with_env("SESSION_DRIVER", "database")
        .with_env("HUB_TRUSTED_PROXIES", "10.89.0.0/24, 10.213.7.1")
        .create()
}

/// Logs in through whatever connected from `peer`, with a header saying who asked it to.
async fn login_through(app: &Application, peer: [u8; 4], visitor: &str, password: &str) -> TestResponse {
    app.post("/login")
        .with_ip(peer)
        .header("x-forwarded-for", visitor)
        .form([("email", "egor@example.test"), ("password", password)])
        .await
}

#[laravel::test(app = crate::behind_a_proxy)]
async fn a_visitor_is_known_by_their_own_address_behind_the_proxy_only(app: Application) -> laravel::Result<()> {
    account("egor@example.test").await?;

    login_through(&app, [10, 89, 0, 5], "203.0.113.7", "correct-horse").await;
    login_through(&app, [198, 51, 100, 9], "203.0.113.8", "correct-horse").await;
    let addresses: Vec<Option<String>> = db::table("sessions")
        .filter(col("user_id").is_not_null())
        .pluck("ip_address")
        .await?;

    assert!(addresses.contains(&Some("203.0.113.7".to_owned())), "{addresses:?}");
    assert!(addresses.contains(&Some("198.51.100.9".to_owned())), "{addresses:?}");

    Ok(())
}

#[laravel::test(app = crate::behind_a_proxy)]
async fn guesses_from_one_address_do_not_lock_out_another(app: Application) -> laravel::Result<()> {
    account("egor@example.test").await?;

    for _ in 0..6 {
        login_through(&app, [10, 89, 0, 5], "203.0.113.66", "a-wild-guess").await;
    }

    login_through(&app, [10, 89, 0, 5], "203.0.113.7", "correct-horse")
        .await
        .assert_redirect_to("/");

    Ok(())
}

#[laravel::test(app = crate::behind_a_proxy)]
async fn made_up_addresses_do_not_buy_more_guesses(app: Application) -> laravel::Result<()> {
    account("egor@example.test").await?;

    for guess in 0..50 {
        login_through(&app, [10, 89, 0, 5], &format!("203.0.113.{guess}"), "a-wild-guess")
            .await
            .assert_redirect();
    }
    login_through(&app, [10, 89, 0, 5], "203.0.113.99", "correct-horse")
        .await
        .assert_status(429);

    app.travel(3.minutes());
    login_through(&app, [10, 89, 0, 5], "203.0.113.99", "correct-horse")
        .await
        .assert_redirect_to("/");

    Ok(())
}

#[test]
fn the_whole_internet_is_never_a_trusted_proxy() {
    let trusting = |proxies: &str| app::config::hub::Hub {
        trusted_proxies: proxies.to_owned(),
        ..app::testing::create()
            .config()
            .section::<app::config::hub::Hub>()
            .clone()
    };

    assert_eq!(
        trusting("10.89.0.0/24,127.0.0.1").trusted_proxies(),
        Ok(vec!["10.89.0.0/24", "127.0.0.1"])
    );
    assert_eq!(trusting("127.0.0.1, *").trusted_proxies(), Err("*"));
    assert_eq!(trusting("0.0.0.0/0").trusted_proxies(), Err("0.0.0.0/0"));
    assert_eq!(trusting("").trusted_proxies(), Ok(Vec::new()));
}

#[laravel::test(app = crate::hub)]
async fn a_search_url_is_kept_when_it_says_where_the_words_go(app: Application) -> laravel::Result<()> {
    account("egor@example.test").await?;
    let session = unlocked(&app, "egor@example.test").await;
    let save = async |url: &str| {
        app.put("/settings")
            .from("/settings")
            .with_cookies_from(&session)
            .form([("search_url", url)])
            .await
    };

    save("https://search.example.test/?q=")
        .await
        .assert_redirect_to("/settings");
    let kept = async || {
        User::query()
            .first()
            .await
            .map(|user| user.and_then(|user| user.search_url))
    };
    assert_eq!(kept().await?, None);

    save("https://search.example.test/?q={query}").await;
    assert_eq!(kept().await?.as_deref(), Some("https://search.example.test/?q={query}"));

    Ok(())
}
