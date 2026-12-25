//! What a `DataList` asks a handler for, against real rows.

use app::models::{Deployment, Project, Service};
use app::support::lists::{Group, ListQuery, Paged};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;

/// Two projects with a service each; the wiki has a failed deploy among its three.
async fn history() -> laravel::Result<()> {
    for (project, service, deployments) in [
        (
            "Вики",
            "Wiki",
            vec![
                ("deploy", "succeeded", "2026-12-20T10:00:00Z"),
                ("deploy", "failed", "2026-12-22T22:30:00Z"),
                ("stop", "succeeded", "2026-12-23T08:00:00Z"),
            ],
        ),
        (
            "Blog",
            "100%_real",
            vec![
                ("deploy", "succeeded", "2026-12-23T09:00:00Z"),
                ("deploy", "succeeded", "2026-12-23T09:00:00Z"),
            ],
        ),
    ] {
        let project = create!(Project { name: project }).await?;
        let service = create!(Service {
            project: &project,
            server_id: None,
            name: service,
            app_name: format!("app-{}", project.id),
            compose: "services: {}",
        })
        .await?;
        for (action, status, at) in deployments {
            create!(Deployment {
                service: &service,
                action,
                status,
                created_at: at.parse::<Timestamp>()?,
            })
            .await?;
        }
    }

    Ok(())
}

/// The ids on the page, the oldest deployment being 1.
async fn ids(query: &str) -> laravel::Result<Paged<u64>> {
    let berlin = TimeZone::get("Europe/Berlin")?;
    let rows = Deployment::query()
        .join("services", Service::id.eq(Deployment::service_id))
        .join("projects", Project::id.eq(Service::project_id));

    ListQuery::parse(query)
        .list("d", rows)
        .search(|word| Service::name.contains(word) | Project::name.contains(word))
        .multi("status", |status| {
            ["succeeded", "failed"]
                .contains(&status)
                .then(|| Deployment::status.eq(status))
        })
        .select("action", |action| Some(Deployment::action.eq(action)))
        .boolean("stop", Deployment::action.eq("stop"))
        .date("created", Deployment::created_at, &berlin)
        .number("id", Deployment::id)
        .sortable("created", Deployment::created_at)
        .sortable("status", Deployment::status)
        .sortable_text("service", "services.name")
        .group_by::<String>("status", Deployment::status, ["failed", "succeeded"])
        .group_by_named::<Uuid>("project", Project::uuid, "projects.name")
        .group_by_day("day", Deployment::created_at, &berlin)
        .initially("-created", None)
        .rows(Deployment::id, [Deployment::id])
        .await
}

async fn rows(query: &str) -> laravel::Result<Vec<u64>> {
    Ok(ids(query).await?.rows)
}

fn counts(groups: Option<Vec<Group>>) -> Vec<(String, u64)> {
    groups
        .unwrap_or_default()
        .into_iter()
        .map(|group| (group.label.unwrap_or(group.key), group.count))
        .collect()
}

#[laravel::test]
async fn a_list_sorts_by_what_it_allows_and_settles_ties(_app: Application) -> laravel::Result<()> {
    history().await?;

    // 4 and 5 are of the same moment, so the newer row leads...
    assert_eq!(rows("").await?, [5, 4, 3, 2, 1]);
    assert_eq!(rows("d.sort=created").await?, [1, 2, 3, 5, 4]);
    assert_eq!(rows("d.sort=status,-created").await?, [2, 5, 4, 3, 1]);
    assert_eq!(rows("d.sort=none").await?, [5, 4, 3, 2, 1]);
    // Neither a column of the table nor SQL gets through...
    assert_eq!(rows("d.sort=log,id;drop").await?, [5, 4, 3, 2, 1]);
    // ...and another list's parameters are not this one's.
    assert_eq!(rows("other.sort=created&sort=created").await?, [5, 4, 3, 2, 1]);

    Ok(())
}

#[laravel::test]
async fn every_word_and_every_filter_narrows_a_list(_app: Application) -> laravel::Result<()> {
    history().await?;

    assert_eq!(rows("d.q=wiki").await?, [3, 2, 1]);
    assert_eq!(rows("d.q=вИки+wiki").await?, [3, 2, 1]);
    assert_eq!(rows("d.q=wiki+blog").await?, [0_u64; 0]);
    // What `like` would take for wildcards is text...
    assert_eq!(rows("d.q=0%25_r").await?, [5, 4]);
    assert_eq!(rows("d.q=w%25i").await?, [0_u64; 0]);

    assert_eq!(rows("d.f.status=failed").await?, [2]);
    assert_eq!(rows("d.f.status=failed,succeeded").await?, [5, 4, 3, 2, 1]);
    assert_eq!(rows("d.f.status=succeeded&d.f.action=deploy").await?, [5, 4, 1]);
    assert_eq!(rows("d.f.stop=yes").await?, [3]);
    assert_eq!(rows("d.f.stop=no").await?, [5, 4, 2, 1]);
    assert_eq!(rows("d.f.id=2..3").await?, [3, 2]);
    assert_eq!(rows("d.f.id=4..").await?, [5, 4]);

    Ok(())
}

#[laravel::test]
async fn an_unknown_filter_value_matches_nothing(_app: Application) -> laravel::Result<()> {
    history().await?;

    assert_eq!(ids("d.f.status=exploded").await?.total, 0);
    assert_eq!(rows("d.f.status=exploded,failed").await?, [2]);
    assert_eq!(ids("d.f.action=exploded").await?.total, 0);
    // The browser shows no chip for what isn't a value at all, so neither narrows...
    assert_eq!(
        ids("d.f.status=&d.f.created=yesterday..&d.f.id=x..&d.f.stop=maybe")
            .await?
            .total,
        5
    );
    assert_eq!(ids("d.f.log=anything").await?.total, 5);

    Ok(())
}

#[laravel::test]
async fn dates_are_whole_days_where_the_hub_is(_app: Application) -> laravel::Result<()> {
    history().await?;

    // 22:30 in UTC is already the 22nd's last hour in Berlin, 23:30...
    assert_eq!(rows("d.f.created=2026-12-22..2026-12-22").await?, [2]);
    assert_eq!(rows("d.f.created=2026-12-23..").await?, [5, 4, 3]);
    assert_eq!(rows("d.f.created=..2026-12-20").await?, [1]);

    Ok(())
}

#[laravel::test]
async fn a_page_past_the_end_is_the_last_one(_app: Application) -> laravel::Result<()> {
    history().await?;
    let service = Service::query().first_or_fail().await?;
    for _ in 0..20 {
        create!(Deployment { service: &service }).await?;
    }

    let first = ids("").await?;
    assert_eq!((first.total, first.page, first.rows.len()), (25, 1, 25));
    let last = ids("d.size=10&d.page=99").await?;
    assert_eq!((last.total, last.page, last.rows.len()), (25, 3, 5));
    let empty = ids("d.q=nothing&d.page=4").await?;
    assert_eq!((empty.total, empty.page, empty.rows.len()), (0, 1, 0));
    // Only the sizes the list offers...
    assert_eq!(ids("d.size=100000&d.page=0").await?.rows.len(), 25);

    let mut seen = Vec::new();
    for page in 1..=3 {
        seen.extend(rows(&format!("d.size=10&d.page={page}&d.sort=status")).await?);
    }
    seen.sort_unstable();
    assert_eq!(seen, (1..=25).collect::<Vec<u64>>());

    Ok(())
}

#[laravel::test]
async fn groups_lead_the_order_and_count_every_matching_row(_app: Application) -> laravel::Result<()> {
    history().await?;

    let by_status = ids("d.group=status").await?;
    assert_eq!(by_status.rows, [2, 5, 4, 3, 1]);
    assert_eq!(
        counts(by_status.groups),
        [("failed".into(), 1), ("succeeded".into(), 4)]
    );

    let by_project = ids("d.group=project&d.f.status=succeeded").await?;
    assert_eq!(by_project.rows, [5, 4, 3, 1]);
    assert_eq!(by_project.total, 4);
    assert_eq!(counts(by_project.groups), [("Blog".into(), 2), ("Вики".into(), 2)]);

    let by_day = ids("d.group=day&d.sort=created").await?;
    assert_eq!(by_day.rows, [3, 5, 4, 2, 1]);
    assert_eq!(
        counts(by_day.groups),
        [
            ("2026-12-23".into(), 3),
            ("2026-12-22".into(), 1),
            ("2026-12-20".into(), 1)
        ]
    );

    assert!(ids("d.group=none").await?.groups.is_none());
    assert!(ids("d.group=log").await?.groups.is_none());

    Ok(())
}

#[laravel::test]
async fn names_are_ordered_whatever_their_case(_app: Application) -> laravel::Result<()> {
    for name in ["Zigbee2MQTT", "aria2", "Grafana", "qBittorrent"] {
        let project = create!(Project { name }).await?;
        let service = create!(Service {
            project: &project,
            server_id: None,
            name,
            app_name: format!("app-{}", project.id),
            compose: "services: {}",
        })
        .await?;
        create!(Deployment { service: &service }).await?;
    }

    assert_eq!(rows("d.sort=service").await?, [2, 3, 4, 1]);
    assert_eq!(rows("d.sort=-service").await?, [1, 4, 3, 2]);
    let by_project = ids("d.group=project").await?;
    assert_eq!(by_project.rows, [2, 3, 4, 1]);
    assert_eq!(
        counts(by_project.groups),
        ["aria2", "Grafana", "qBittorrent", "Zigbee2MQTT"].map(|name| (name.to_owned(), 1))
    );

    Ok(())
}

#[laravel::test]
async fn days_run_on_over_a_page_break(_app: Application) -> laravel::Result<()> {
    history().await?;
    let service = Service::query().first_or_fail().await?;
    for minute in 10..27 {
        create!(Deployment {
            service: &service,
            created_at: format!("2026-12-21T10:{minute}:00Z").parse::<Timestamp>()?,
        })
        .await?;
    }

    let first = ids("d.group=day&d.size=10").await?;
    let second = ids("d.group=day&d.size=10&d.page=2").await?;
    let third = ids("d.group=day&d.size=10&d.page=3").await?;
    assert_eq!(first.rows, [5, 4, 3, 2, 22, 21, 20, 19, 18, 17]);
    assert_eq!(second.rows, [16, 15, 14, 13, 12, 11, 10, 9, 8, 7]);
    assert_eq!(third.rows, [6, 1]);
    assert_eq!(first.groups, third.groups);

    Ok(())
}
