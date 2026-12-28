use laravel::model::model;
use laravel::time::Timestamp;

/// A middleware in front of a name: one that a person made, or one that is built in. Exactly one of
/// the two is set; only `support::middlewares` writes these.
#[model]
pub struct DomainMiddleware {
    pub id: u64,
    pub service_domain_id: u64,
    pub middleware_id: Option<u64>,
    pub builtin: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
