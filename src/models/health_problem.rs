use laravel::model::model;
use laravel::time::Timestamp;

use crate::support::notifications::Kind;

/// Something the health watch sees going wrong, from the first bad look until it is over, and for
/// a while after: what comes back within the hour is no new problem. The scheduler is a new
/// process every minute, so what it noticed before has to be stored.
#[model]
pub struct HealthProblem {
    pub id: u64,
    pub kind: Kind,
    /// What it is about, among the problems of its kind: a container's name, say.
    pub subject: String,
    /// The machine it is on; none is the hub's own.
    pub server_id: Option<u64>,
    #[default]
    pub bad_samples: i64,
    /// Good looks in a row since the last bad one.
    #[default]
    pub good_samples: i64,
    /// Set once somebody was told, so nobody is told twice.
    pub alerted_at: Option<Timestamp>,
    /// Set while it is over but not yet forgotten.
    pub ended_at: Option<Timestamp>,
    /// It came back soon after it was over.
    #[default]
    pub relapsed: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
