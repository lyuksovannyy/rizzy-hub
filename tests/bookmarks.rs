use app::models::{Bookmark, User};
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn bookmarks_need_only_a_login(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/bookmarks")
        .acting_as(&user)
        .from("/")
        .form([("title", "GitHub"), ("url", "https://github.com"), ("category", "Dev")])
        .await
        .assert_redirect_to("/");

    app.assert_database_has(
        "bookmarks",
        json!({ "user_id": user.id, "title": "GitHub", "category": "Dev" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn nobody_deletes_another_accounts_bookmark(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let other = User::factory().create().await?;
    let bookmark = create!(Bookmark {
        user: &owner,
        title: "Mine",
        url: "https://example.com"
    })
    .await?;

    app.delete(format!("/bookmarks/{}", bookmark.uuid))
        .acting_as(&other)
        .await
        .assert_not_found();
    app.assert_model_exists(&bookmark).await;

    Ok(())
}

#[laravel::test]
async fn a_bookmark_can_point_at_a_hub_page_but_not_a_script(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/bookmarks")
        .acting_as(&user)
        .from("/")
        .form([("title", "Projects"), ("url", "/projects"), ("category", "Panel")])
        .await
        .assert_redirect_to("/");
    app.assert_database_has("bookmarks", json!({ "user_id": user.id, "url": "/projects" }))
        .await;

    for url in ["javascript:alert(1)", "//evil.example", "projects"] {
        app.post("/bookmarks")
            .acting_as(&user)
            .from("/")
            .form([("title", "Bad"), ("url", url)])
            .await
            .assert_redirect_back_with_errors(&["url"]);
    }
    app.assert_database_missing("bookmarks", json!({ "title": "Bad" }))
        .await;

    Ok(())
}
