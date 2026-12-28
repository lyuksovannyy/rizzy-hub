//! Whether the S3 destinations take backups: a small object written and deleted, by hand with
//! Test, and by itself once a night before the first backups. One that fails is asked again
//! every hour, and the health watch tells of it.

use std::time::Duration;

use laravel::db::Condition;
use laravel::model::update;
use laravel::task;
use laravel::time::{Timestamp, ToSpan};

use crate::config::hub::Hub;
use crate::models::{HealthProblem, S3Destination};
use crate::support::notifications::Kind;
use crate::support::s3::S3Error;
use crate::support::{health_watch, nightly, operations};

/// The hour, in the hub's time zone, from which the destinations are asked.
const HOUR: i64 = 2;
/// An hour, less what the check before it took.
const AGAIN_MINUTES: i64 = 55;
/// A storage that takes a connection and says nothing would hold up everything behind it.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// Why a destination takes no backups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// It answered, and said no.
    pub answered: bool,
    pub why: String,
}

/// Asks the destination and notes the answer on its row. None when it was edited or removed
/// meanwhile, so the answer is about another one.
pub async fn check(destination: &S3Destination) -> laravel::Result<Option<Result<(), Refusal>>> {
    let answer = match destination.client() {
        Ok(bucket) => match task::timeout(ANSWER_WITHIN, bucket.check()).await {
            Ok(answer) => answer.map_err(refusal),
            Err(_) => Err(Refusal {
                answered: false,
                why: format!("No answer within {} seconds.", ANSWER_WITHIN.as_secs()),
            }),
        },
        Err(error) => Err(refusal(error)),
    };

    let as_asked: Condition =
        S3Destination::id.eq(destination.id) & S3Destination::updated_at.eq(destination.updated_at);
    // `updated_at` stays: a later one than the recovery key's says that the restore sheet is outdated.
    let noted = update!(S3Destination::query().filter(as_asked) {
        status: if answer.is_ok() { "ok" } else { "failed" },
        status_detail: answer.as_ref().err().map(|refusal| refusal.why.clone()),
        checked_at: laravel::now(),
        updated_at: destination.updated_at,
    })
    .await?;

    Ok((noted > 0).then_some(answer))
}

fn refusal(error: S3Error) -> Refusal {
    Refusal {
        answered: matches!(error, S3Error::Refused { .. }),
        why: without_address(&error.to_string()),
    }
}

/// The client names the signed address before the cause. The page has the address already, and the
/// signature is nobody's business.
fn without_address(error: &str) -> String {
    let split = error
        .split_once("error sending request for url (")
        .and_then(|(start, rest)| Some((start, rest.split_once("): ")?.1)));

    operations::one_line(&match split {
        Some((start, cause)) => format!("{start}{cause}"),
        None => error.to_owned(),
    })
}

/// Checks the destinations whose turn it is. For the scheduler.
pub async fn check_due(hub: &Hub) -> laravel::Result<()> {
    let tz = hub.timezone();
    let troubled = HealthProblem::query()
        .filter(HealthProblem::kind.eq(Kind::Backups))
        .pluck(HealthProblem::subject)
        .await?;

    for destination in S3Destination::by_priority().await? {
        let now = laravel::now();
        let in_trouble = destination.status == "failed" || troubled.contains(&health_watch::storage(&destination));
        let window = nightly::window(HOUR, &now, &tz).filter(|window| window.contains(&now.timestamp()));
        let before = |moment: Timestamp| destination.checked_at.is_none_or(|checked| checked < moment);
        let is_due = match window {
            _ if in_trouble => before(now.timestamp() - AGAIN_MINUTES.minutes()),
            Some(window) => before(window.start),
            None => false,
        };
        if !is_due {
            continue;
        }

        if let Some(answer) = check(&destination).await? {
            health_watch::judge_storage(&destination, &answer).await?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_leaves_the_signed_address_out() {
        let sending =
            "could not reach the endpoint: error sending request for url (http://s3.lan/a?X-Amz-Signature=1f)";
        assert_eq!(
            without_address(&format!("{sending}: connection refused")),
            "could not reach the endpoint: connection refused"
        );
        assert!(!without_address(sending).contains("Signature"));
        assert_eq!(without_address("Upload was refused"), "Upload was refused");
    }
}
