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

#[laravel::test]
async fn a_bookmark_can_be_edited_with_its_own_icon(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bookmark = create!(Bookmark {
        user: &user,
        title: "Old",
        url: "https://example.com"
    })
    .await?;
    let icon = "data:image/png;base64,iVBORw0KGgo=";

    app.put(format!("/bookmarks/{}", bookmark.uuid))
        .acting_as(&user)
        .from("/")
        .json(json!({ "title": "New", "url": "https://example.org", "category": "Dev", "icon": icon }))
        .await
        .assert_redirect_to("/");
    app.assert_database_has(
        "bookmarks",
        json!({ "id": bookmark.id, "title": "New", "url": "https://example.org", "category": "Dev", "icon": icon }),
    )
    .await;

    app.put(format!("/bookmarks/{}", bookmark.uuid))
        .acting_as(&user)
        .from("/")
        .json(json!({ "title": "New", "url": "https://example.org", "icon": "data:image/svg+xml;base64,PHN2Zz4=" }))
        .await
        .assert_status(422);

    let other = User::factory().create().await?;
    app.put(format!("/bookmarks/{}", bookmark.uuid))
        .acting_as(&other)
        .json(json!({ "title": "Stolen", "url": "https://example.org" }))
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_group_is_renamed_and_removed_for_its_owner_only(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let other = User::factory().create().await?;
    for (owner, title) in [(&user, "Mine"), (&other, "Theirs")] {
        create!(Bookmark {
            user: owner,
            title,
            url: "https://example.com",
            category: "Work"
        })
        .await?;
    }

    app.put("/bookmark-groups")
        .acting_as(&user)
        .from("/")
        .json(json!({ "name": "Work", "to": "Jobs" }))
        .await
        .assert_redirect_to("/");
    app.assert_database_has("bookmarks", json!({ "title": "Mine", "category": "Jobs" }))
        .await;
    app.assert_database_has("bookmarks", json!({ "title": "Theirs", "category": "Work" }))
        .await;

    app.delete("/bookmark-groups")
        .acting_as(&user)
        .from("/")
        .json(json!({ "name": "Jobs" }))
        .await
        .assert_redirect_to("/");
    app.assert_database_missing("bookmarks", json!({ "title": "Mine" }))
        .await;
    app.assert_database_has("bookmarks", json!({ "title": "Theirs" })).await;

    Ok(())
}

#[laravel::test]
async fn a_bookmark_may_have_no_name(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/bookmarks")
        .acting_as(&user)
        .from("/")
        .form([("title", ""), ("url", "https://example.com")])
        .await
        .assert_redirect_to("/");
    app.assert_database_has(
        "bookmarks",
        json!({ "user_id": user.id, "title": "", "url": "https://example.com" }),
    )
    .await;

    Ok(())
}
