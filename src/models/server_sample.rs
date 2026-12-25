use hub_ops::host::{ContainerSample, Sample, Usage};
use laravel::db::{Builder, Json};
use laravel::model::{create, model};
use laravel::time::{Timestamp, ToSpan};

/// How a machine was doing at one moment, taken every few minutes and kept for a week. The latest
/// figures are on the `Server` too. No `server_id` is the hub's own machine.
#[model]
pub struct ServerSample {
    #[serde(skip)]
    pub id: u64,
    #[serde(skip)]
    pub server_id: Option<u64>,
    pub reachable: bool,
    pub cpu_percent: Option<i64>,
    pub memory_used_bytes: Option<i64>,
    pub memory_total_bytes: Option<i64>,
    pub disk_used_bytes: Option<i64>,
    pub disk_total_bytes: Option<i64>,
    /// Its containers, kept on the machine's latest answer only: the next one is compared with it.
    #[serde(skip)]
    pub containers: Option<Json<Vec<ContainerSample>>>,
    pub created_at: Timestamp,
}

impl ServerSample {
    const KEPT_DAYS: i64 = 7;

    /// A machine's samples of the last hours, oldest first, for a chart.
    pub async fn recent(server_id: Option<u64>, hours: i64) -> laravel::Result<Vec<Self>> {
        let since = laravel::now().timestamp() - hours.hours();

        Self::of(server_id)
            .filter(Self::created_at.ge(since))
            .order_by(Self::id.asc())
            .get()
            .await
    }

    /// The containers a machine had when it last told.
    pub async fn last_containers(server_id: Option<u64>) -> laravel::Result<Vec<ContainerSample>> {
        let last = Self::of(server_id)
            .filter(!Self::containers.is_null())
            .order_by(Self::id.desc())
            .first()
            .await?;

        Ok(last
            .and_then(|sample| sample.containers)
            .map(|containers| containers.0)
            .unwrap_or_default())
    }

    /// Every machine's latest look at its containers: `keep` leaves them on one row each.
    pub async fn latest_with_containers() -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(!Self::containers.is_null())
            .order_by(Self::id.asc())
            .get()
            .await
    }

    /// Keeps a sample, or that there was none because the machine could not be reached.
    pub async fn keep(server_id: Option<u64>, sample: Option<&Sample>, at: Timestamp) -> laravel::Result<()> {
        let containers = sample.and_then(|sample| sample.containers.clone().ok());
        if containers.is_some() {
            Self::of(server_id)
                .filter(!Self::containers.is_null())
                .update()
                .containers(None::<Json<Vec<ContainerSample>>>)
                .await?;
        }
        let memory = sample.and_then(|sample| sample.memory);
        let disk = sample.and_then(|sample| sample.disk);

        create!(ServerSample {
            server_id,
            reachable: sample.is_some(),
            cpu_percent: sample.and_then(|sample| sample.cpu_percent),
            memory_used_bytes: memory.map(|usage: Usage| usage.used_bytes),
            memory_total_bytes: memory.map(|usage: Usage| usage.total_bytes),
            disk_used_bytes: disk.map(|usage: Usage| usage.used_bytes),
            disk_total_bytes: disk.map(|usage: Usage| usage.total_bytes),
            containers: containers.map(Json),
            created_at: at,
        })
        .await?;

        Ok(())
    }

    pub async fn prune() -> laravel::Result<()> {
        let expired = laravel::now().timestamp() - (Self::KEPT_DAYS * 24).hours();
        Self::query().filter(Self::created_at.lt(expired)).delete().await?;

        Ok(())
    }

    fn of(server_id: Option<u64>) -> Builder<Self> {
        match server_id {
            Some(id) => Self::query().filter(Self::server_id.eq(id)),
            None => Self::query().filter(Self::server_id.is_null()),
        }
    }
}
