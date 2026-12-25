//! The server's half of a `DataList` whose rows are too many to send at once: histories.
//!
//! The list writes what the reader asked for into the URL as `{id}.q`, `{id}.f.{column}`,
//! `{id}.sort`, `{id}.group`, `{id}.page` and `{id}.size` (`resources/js/lib/list.ts` writes them).
//! A handler takes a [`ListQuery`], declares what its list allows, and answers with a [`Paged`]:
//!
//! ```ignore
//! let deployments = asked
//!     .list("deployments", Deployment::query().filter(Deployment::service_id.eq(service.id)))
//!     .search(|word| Deployment::action.contains(word))
//!     .multi("status", |status| Some(Deployment::status.eq(status)))
//!     .date("created", Deployment::created_at, &hub.timezone())
//!     .sortable("created", Deployment::created_at)
//!     .group_by_day("day", Deployment::created_at, &hub.timezone())
//!     .initially("-created", None)
//!     .models(Deployment::id)
//!     .await?;
//! ```
//!
//! Whatever is not declared is ignored, so nothing from the URL ever names a column.

use std::convert::Infallible;
use std::fmt::Display;
use std::ops::Range;
use std::pin::Pin;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use laravel::db::{self, AssertSqlSafe, Builder, Condition, Decode, Expr, FromRow, IntoColumn, IntoSelections};
use laravel::model::Model;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, civil};
use serde::Serialize;

const SIZES: [u64; 4] = [10, 25, 50, 100];
const DEFAULT_SIZE: u64 = 25;

/// Every list's part of the request's query string. Take it as a handler argument.
#[derive(Debug, Clone, Default)]
pub struct ListQuery(Vec<(String, String)>);

impl<S: Send + Sync> FromRequestParts<S> for ListQuery {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Infallible> {
        Ok(Self::parse(parts.uri.query().unwrap_or_default()))
    }
}

impl ListQuery {
    pub fn parse(query: &str) -> Self {
        Self(url::form_urlencoded::parse(query.as_bytes()).into_owned().collect())
    }

    /// Starts the list with this `DataList` id over `rows`: everything it may ever show.
    pub fn list<M: Model>(&self, id: &'static str, rows: Builder<M>) -> List<'_, M> {
        List {
            asked: self,
            id,
            rows,
            sorts: Vec::new(),
            groupings: Vec::new(),
            sort: "",
            group: None,
        }
    }

    fn get(&self, id: &str, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| {
                key.strip_prefix(id)
                    .and_then(|rest| rest.strip_prefix('.'))
                    .is_some_and(|rest| rest == name)
            })
            .map(|(_, value)| value.as_str())
    }
}

/// One page of a list, in the shape `DataList`'s server source takes.
#[derive(Debug, Clone, Serialize)]
pub struct Paged<T> {
    pub rows: Vec<T>,
    /// Every row that matches.
    pub total: u64,
    /// The page these rows are, which is the last one when the page asked for is past it.
    pub page: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<Group>>,
}

impl<T> Paged<T> {
    pub fn map<R>(self, row: impl FnMut(T) -> R) -> Paged<R> {
        Paged {
            rows: self.rows.into_iter().map(row).collect(),
            total: self.total,
            page: self.page,
            groups: self.groups,
        }
    }
}

/// How many of all matching rows are in one group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub count: u64,
}

type Counting = Pin<Box<dyn Future<Output = laravel::Result<Vec<Group>>> + Send>>;

enum Grouping {
    Column {
        key: Expr,
        label: Option<&'static str>,
        /// The keys that come first, in this order.
        first: Vec<&'static str>,
        count: fn(Builder) -> Counting,
    },
    Day {
        at: Expr,
        tz: TimeZone,
    },
}

/// A list being declared. Filters apply as they are declared; the rest waits for the end.
#[must_use = "a list asks for nothing until `rows` or `models`"]
pub struct List<'a, M> {
    asked: &'a ListQuery,
    id: &'static str,
    rows: Builder<M>,
    sorts: Vec<(&'static str, Vec<Expr>)>,
    groupings: Vec<(&'static str, Grouping)>,
    sort: &'static str,
    group: Option<&'static str>,
}

impl<'a, M: Model> List<'a, M> {
    /// Says how a row matches one word of the search. Every word has to.
    pub fn search(mut self, matches: impl Fn(&str) -> Condition) -> Self {
        let words = self.asked.get(self.id, "q").unwrap_or_default();
        for word in words.split_whitespace() {
            self.rows = self
                .rows
                .filter(db::any(casings(word).iter().map(|word| matches(word))));
        }
        self
    }

    /// A `text` filter, or a `select` whose values `matches` knows. One it doesn't know (None)
    /// matches no row, because the list still shows its chip.
    pub fn select(mut self, column: &str, matches: impl Fn(&str) -> Option<Condition>) -> Self {
        if let Some(value) = self.filter(column).filter(|value| !value.trim().is_empty()) {
            self.rows = self.rows.filter(db::any(matches(value)));
        }
        self
    }

    /// A `multi` filter: rows that match any of the values. See `select` about unknown ones.
    pub fn multi(mut self, column: &str, matches: impl Fn(&str) -> Option<Condition>) -> Self {
        let chosen: Vec<String> = self
            .filter(column)
            .unwrap_or_default()
            .split(',')
            .filter(|value| !value.is_empty())
            .map(|value| value.replace("%2C", ",").replace("%25", "%"))
            .collect();
        if !chosen.is_empty() {
            self.rows = self
                .rows
                .filter(db::any(chosen.iter().filter_map(|value| matches(value))));
        }
        self
    }

    /// A `boolean` filter. `condition` must not be NULL for any row, or `no` leaves that row out.
    pub fn boolean(mut self, column: &str, condition: Condition) -> Self {
        self.rows = match self.filter(column) {
            Some("yes") => self.rows.filter(condition),
            Some("no") => self.rows.filter(!condition),
            _ => self.rows,
        };
        self
    }

    /// A `date` filter: whole days in `tz`, both ends included. An end that is no date is left
    /// out, as the browser does.
    pub fn date(mut self, column: &str, at: impl IntoColumn, tz: &TimeZone) -> Self {
        let at = at.into_column();
        let (from, to) = self.range(column);
        let from = from.and_then(day).and_then(|day| start_of(day, tz));
        let until = to
            .and_then(day)
            .and_then(|day| day.tomorrow().ok())
            .and_then(|day| start_of(day, tz));
        self.rows = self
            .rows
            .filter(from.map(|from| at.clone().ge(from)))
            .filter(until.map(|until| at.lt(until)));
        self
    }

    /// A `number` filter, both ends included.
    pub fn number(mut self, column: &str, value: impl IntoColumn) -> Self {
        let value = value.into_column();
        let (from, to) = self.range(column);
        let number = |text: &str| text.trim().parse::<f64>().ok().filter(|number| number.is_finite());
        self.rows = self
            .rows
            .filter(from.and_then(number).map(|from| value.clone().ge(from)))
            .filter(to.and_then(number).map(|to| value.le(to)));
        self
    }

    /// Lets the reader sort by this column. Rows without a value come last either way.
    pub fn sortable(mut self, column: &'static str, by: impl IntoColumn) -> Self {
        self.sorts.push((column, vec![by.into_column()]));
        self
    }

    /// `sortable` for names, given as `table.column`, in the order people read them. See
    /// [`alphabetical`].
    pub fn sortable_text(mut self, column: &'static str, by: &'static str) -> Self {
        self.sorts.push((column, alphabetical(by).to_vec()));
        self
    }

    /// A grouping by a few known values, such as statuses: those in `first` lead, in that order.
    pub fn group_by<K: Decode + Display + Send + 'static>(
        self,
        grouping: &'static str,
        key: impl IntoColumn,
        first: impl IntoIterator<Item = &'static str>,
    ) -> Self {
        self.group_column::<K>(grouping, key.into_column(), None, first.into_iter().collect())
    }

    /// A grouping by a record, such as a project's UUID, in the order of the records' names, given
    /// as `table.column`.
    pub fn group_by_named<K: Decode + Display + Send + 'static>(
        self,
        grouping: &'static str,
        key: impl IntoColumn,
        name: &'static str,
    ) -> Self {
        self.group_column::<K>(grouping, key.into_column(), Some(name), Vec::new())
    }

    fn group_column<K: Decode + Display + Send + 'static>(
        mut self,
        grouping: &'static str,
        key: Expr,
        label: Option<&'static str>,
        first: Vec<&'static str>,
    ) -> Self {
        let count = count_groups::<K>;
        self.groupings.push((
            grouping,
            Grouping::Column {
                key,
                label,
                first,
                count,
            },
        ));
        self
    }

    /// A grouping by day in `tz`, the newest first. A group's key is [`day_of`] its rows, so put
    /// that in the row. `at` must not be nullable.
    pub fn group_by_day(mut self, grouping: &'static str, at: impl IntoColumn, tz: &TimeZone) -> Self {
        let (at, tz) = (at.into_column(), tz.clone());
        self.groupings.push((grouping, Grouping::Day { at, tz }));
        self
    }

    /// What the page's `initial` says: the sort as the URL would write it (`-created,name`) and
    /// the grouping.
    pub fn initially(mut self, sort: &'static str, group: Option<&'static str>) -> Self {
        (self.sort, self.group) = (sort, group);
        self
    }

    /// The page's rows with only these columns, for lists whose table holds more than they show,
    /// such as logs. `unique` settles the order of rows that are otherwise equal, newest first.
    pub async fn rows<T: FromRow>(
        self,
        unique: impl IntoColumn,
        columns: impl IntoSelections,
    ) -> laravel::Result<Paged<T>> {
        let page = self.arrange(unique.into_column()).await?;
        let rows = narrow(page.query).select(columns).get::<T>().await?;

        Ok(Paged {
            rows,
            total: page.total,
            page: page.number,
            groups: page.groups,
        })
    }

    /// The page's rows as whole models, with the relations the query was given.
    pub async fn models(self, unique: impl IntoColumn) -> laravel::Result<Paged<M>> {
        let page = self.arrange(unique.into_column()).await?;

        Ok(Paged {
            rows: page.query.get().await?,
            total: page.total,
            page: page.number,
            groups: page.groups,
        })
    }

    async fn arrange(mut self, unique: Expr) -> laravel::Result<Page<M>> {
        let size = self.size();
        let sort = self.sorted_by();
        let wanted = match self.asked.get(self.id, "group") {
            Some("none") => None,
            Some(asked) if self.groupings.iter().any(|(id, _)| *id == asked) => Some(asked.to_owned()),
            _ => self.group.map(str::to_owned),
        };
        let grouping = wanted.and_then(|wanted| {
            let place = self.groupings.iter().position(|(id, _)| *id == wanted)?;
            Some(self.groupings.swap_remove(place).1)
        });

        let (mut query, total, number, mut skip, groups) = match grouping {
            None => {
                let total = self.rows.count().await?;
                let number = self.page(total, size);
                (self.rows, total, number, (number - 1) * size, None)
            }
            Some(Grouping::Column {
                key,
                label,
                first,
                count,
            }) => {
                let order = |query: Builder<M>| {
                    let query = query.in_order_of(key.clone(), first.iter().copied());
                    label
                        .into_iter()
                        .flat_map(alphabetical)
                        .fold(query, |query, by| query.order_by(by.asc()))
                        .order_by(key.clone().asc())
                };
                let name = label.map_or_else(|| key.clone(), db::col);
                let counts = narrow(order(self.rows.clone()))
                    .select((
                        key.clone().alias("list_key"),
                        name.clone().alias("list_label"),
                        db::col("*").count().alias("list_count"),
                    ))
                    .group_by([key.clone(), name]);
                let mut groups = count(counts).await?;
                if label.is_none() {
                    groups.iter_mut().for_each(|group| group.label = None);
                }
                let total = groups.iter().map(|group| group.count).sum();
                let number = self.page(total, size);
                (order(self.rows), total, number, (number - 1) * size, Some(groups))
            }
            Some(Grouping::Day { at, tz }) => {
                let days = days(&self.rows, &at, &tz).await?;
                let total = days.iter().map(|(_, count)| count).sum();
                let number = self.page(total, size);
                let first = (number - 1) * size;
                let (here, before) = window(&days, first..first + size);
                let query = in_days(self.rows, &at, &tz, here);
                let groups = days
                    .into_iter()
                    .map(|(day, count)| Group {
                        key: day.to_string(),
                        label: None,
                        count,
                    })
                    .collect();
                (query, total, number, first - before, Some(groups))
            }
        };

        for (by, descending) in sort {
            for by in by {
                query = query.order_by(db::expr(by.clone().is_null()).asc());
                query = query.order_by(if descending { by.desc() } else { by.asc() });
            }
        }
        // An empty list has nothing to skip...
        skip = skip.min(total);

        Ok(Page {
            query: query.order_by(unique.desc()).offset(skip).limit(size),
            total,
            number,
            groups,
        })
    }

    fn filter(&self, column: &str) -> Option<&'a str> {
        self.asked.get(self.id, &format!("f.{column}"))
    }

    /// `from..to`, either of which may be missing.
    fn range(&self, column: &str) -> (Option<&'a str>, Option<&'a str>) {
        let mut ends = self.filter(column).unwrap_or_default().split("..");
        (ends.next(), ends.next())
    }

    fn size(&self) -> u64 {
        self.asked
            .get(self.id, "size")
            .and_then(|size| size.parse().ok())
            .filter(|size| SIZES.contains(size))
            .unwrap_or(DEFAULT_SIZE)
    }

    fn page(&self, total: u64, size: u64) -> u64 {
        self.asked
            .get(self.id, "page")
            .and_then(|page| page.parse().ok())
            .unwrap_or(1)
            .clamp(1, total.div_ceil(size).max(1))
    }

    /// The columns to sort by and whether each descends. One that is unknown or repeated is left
    /// out; when none is left, the initial sort stands.
    fn sorted_by(&self) -> Vec<(Vec<Expr>, bool)> {
        let read = |sort: &str| {
            let mut seen = Vec::new();
            let mut by = Vec::new();
            for part in sort.split(',') {
                let (column, descending) = match part.strip_prefix('-') {
                    Some(column) => (column, true),
                    None => (part, false),
                };
                let known = self.sorts.iter().find(|(id, _)| *id == column);
                if let Some((_, expr)) = known
                    && !seen.contains(&column)
                {
                    seen.push(column);
                    by.push((expr.clone(), descending));
                }
            }
            by
        };

        match self.asked.get(self.id, "sort") {
            Some("none") => Vec::new(),
            Some(asked) => Some(read(asked))
                .filter(|by| !by.is_empty())
                .unwrap_or_else(|| read(self.sort)),
            None => read(self.sort),
        }
    }
}

struct Page<M> {
    query: Builder<M>,
    total: u64,
    number: u64,
    groups: Option<Vec<Group>>,
}

/// The same rows without their model, so a query can pick its own columns.
fn narrow<M: Model>(query: Builder<M>) -> Builder {
    query.select_column(db::col("*"))
}

fn count_groups<K: Decode + Display + Send + 'static>(query: Builder) -> Counting {
    Box::pin(async move {
        let rows = query.get::<(Option<K>, Option<String>, u64)>().await?;

        Ok(rows
            .into_iter()
            .map(|(key, label, count)| Group {
                key: key.map(|key| key.to_string()).unwrap_or_default(),
                label,
                count,
            })
            .collect())
    })
}

/// Every day that has rows, the newest first, with how many. Counted here, because databases
/// don't agree on time zones.
async fn days<M: Model>(rows: &Builder<M>, at: &Expr, tz: &TimeZone) -> laravel::Result<Vec<(civil::Date, u64)>> {
    let times = rows
        .clone()
        .select_column(at.clone())
        .order_by(at.clone().desc())
        .get::<Timestamp>()
        .await?;

    let mut days: Vec<(civil::Date, u64)> = Vec::new();
    for time in times {
        let day = time.to_zoned_datetime(tz.clone()).date();
        match days.last_mut() {
            Some((last, count)) if *last == day => *count += 1,
            _ => days.push((day, 1)),
        }
    }

    Ok(days)
}

/// The days with a row in this range of all rows, and how many rows come before the first one.
fn window(days: &[(civil::Date, u64)], range: Range<u64>) -> (&[(civil::Date, u64)], u64) {
    let mut start = 0;
    let mut before = 0;
    let mut place = None;
    let mut end = 0;
    for (index, (_, count)) in days.iter().enumerate() {
        if start < range.end && start + count > range.start {
            if place.is_none() {
                (place, before) = (Some(index), start);
            }
            end = index + 1;
        }
        start += count;
    }

    (&days[place.unwrap_or(0)..end], before)
}

/// Only the rows of these days, one day after the other.
fn in_days<M: Model>(rows: Builder<M>, at: &Expr, tz: &TimeZone, days: &[(civil::Date, u64)]) -> Builder<M> {
    let starts: Vec<Timestamp> = days.iter().filter_map(|(day, _)| start_of(*day, tz)).collect();
    let until = days
        .first()
        .and_then(|(day, _)| day.tomorrow().ok())
        .and_then(|day| start_of(day, tz));

    let mut query = rows
        .filter(until.map(|until| at.clone().lt(until)))
        .filter(starts.last().map(|start| at.clone().ge(*start)));
    for start in starts.iter().rev().skip(1).rev() {
        query = query.order_by(db::expr(at.clone().ge(*start)).desc());
    }
    query
}

/// The key of the day group a row belongs to.
pub fn day_of(at: Timestamp, tz: &TimeZone) -> String {
    at.to_zoned_datetime(tz.clone()).date().to_string()
}

fn start_of(day: civil::Date, tz: &TimeZone) -> Option<Timestamp> {
    day.to_zoned_datetime(tz.clone()).ok().map(|start| start.timestamp())
}

/// A day as the browser writes it, and nothing else that happens to parse as one.
fn day(text: &str) -> Option<civil::Date> {
    let day = text.parse::<civil::Date>().ok()?;
    (day.to_string() == text).then_some(day)
}

/// What orders text without regard to case, on SQLite as on MariaDB: SQLite puts every capital
/// before the small letters. Its `lower` knows only ASCII, so other alphabets still sort that way.
pub fn alphabetical(column: &'static str) -> [Expr; 2] {
    [
        db::raw!(AssertSqlSafe(format!("lower({column})"))).into(),
        db::col(column),
    ]
}

/// SQLite's `like` ignores case only in ASCII, so other letters are tried the ways names are
/// written: as typed, all lower, capitalised and all upper.
fn casings(word: &str) -> Vec<String> {
    let mut casings = vec![word.to_owned()];
    if !word.is_ascii() {
        let lower = word.to_lowercase();
        let mut letters = lower.chars();
        let capitalised = letters
            .next()
            .map(|first| first.to_uppercase().chain(letters).collect::<String>())
            .unwrap_or_default();
        casings.extend([capitalised, word.to_uppercase(), lower]);
        casings.sort();
        casings.dedup();
    }
    casings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_names_the_days_it_touches() {
        let day = |day| civil::date(2026, 12, day);
        let days = [(day(24), 3), (day(22), 4), (day(20), 5)];

        assert_eq!(window(&days, 0..3), (&days[..1], 0));
        assert_eq!(window(&days, 2..4), (&days[..2], 0));
        assert_eq!(window(&days, 3..7), (&days[1..2], 3));
        assert_eq!(window(&days, 10..20), (&days[2..], 7));
        assert_eq!(window(&[], 0..25), (&[][..], 0));
    }

    #[test]
    fn a_day_is_written_one_way() {
        assert_eq!(day("2026-12-24"), Some(civil::date(2026, 12, 24)));
        assert_eq!(day("20261224"), None);
        assert_eq!(day("2026-02-30"), None);
        assert_eq!(day(""), None);
    }

    #[test]
    fn other_alphabets_are_searched_in_every_usual_case() {
        assert_eq!(casings("wiki"), ["wiki"]);
        let casings = casings("сТатус");
        for word in ["статус", "Статус", "СТАТУС", "сТатус"] {
            assert!(casings.iter().any(|casing| casing == word), "{word}");
        }
    }

    #[test]
    fn a_list_reads_only_its_own_parameters() {
        let asked = ListQuery::parse("deployments.q=wiki+blog&hub.deployments.q=other&q=none");

        assert_eq!(asked.get("deployments", "q"), Some("wiki blog"));
        assert_eq!(asked.get("backups", "q"), None);
    }
}
