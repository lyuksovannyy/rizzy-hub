use laravel::model::model;
use laravel::time::Timestamp;

use crate::support::notifications::Kind;

/// Something the health watch sees going wrong, from the first bad look until it is over. The
/// scheduler is a new process every minute, so what it noticed before has to be stored.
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
    /// Set once somebody was told, so nobody is told twice.
    pub alerted_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
