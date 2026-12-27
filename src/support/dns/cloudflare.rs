//! Cloudflare API v4. The token needs Zone › Zone › Read and Zone › DNS › Edit.

use laravel::http::client::{self, PendingRequest, Response};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{DnsError, Record, RecordInput, Zone};

const BASE_URL: &str = "https://api.cloudflare.com/client/v4";
const ZONES_PER_PAGE: u32 = 50;
const RECORDS_PER_PAGE: u32 = 1000;

pub struct Api<'a> {
    token: &'a str,
}

#[derive(Deserialize)]
struct Envelope<T> {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    errors: Vec<ApiMessage>,
    result: Option<T>,
    result_info: Option<ResultInfo>,
}

#[derive(Deserialize)]
struct ApiMessage {
    code: i64,
    message: String,
}

#[derive(Deserialize)]
struct ResultInfo {
    #[serde(default)]
    total_pages: u32,
}

impl<'a> Api<'a> {
    pub fn new(token: &'a str) -> Self {
        Self { token }
    }

    pub async fn zones(&self) -> Result<Vec<Zone>, DnsError> {
        self.paged("/zones", ZONES_PER_PAGE).await
    }

    pub async fn zone(&self, zone_id: &str) -> Result<Zone, DnsError> {
        let response = self
            .client()
            .get("/zones/{zone}")
            .url_parameters([("zone", zone_id)])
            .await?;

        result(response)
    }

    pub async fn records(&self, zone_id: &str) -> Result<Vec<Record>, DnsError> {
        let path = format!("/zones/{}/dns_records", segment(zone_id)?);

        self.paged(&path, RECORDS_PER_PAGE).await
    }

    /// `Ok(None)` when Cloudflare says the record doesn't exist.
    pub async fn record(&self, zone_id: &str, record_id: &str) -> Result<Option<Record>, DnsError> {
        let response = self
            .client()
            .get("/zones/{zone}/dns_records/{record}")
            .url_parameters([("zone", zone_id), ("record", record_id)])
            .await?;

        if response.status() == 404 {
            return Ok(None);
        }

        result(response).map(Some)
    }

    pub async fn create(&self, zone_id: &str, input: &RecordInput) -> Result<Record, DnsError> {
        let response = self
            .client()
            .post("/zones/{zone}/dns_records")
            .url_parameters([("zone", zone_id)])
            .json(body(input))
            .await?;

        result(response)
    }

    /// Changes only what is sent, so a comment or tags kept at Cloudflare stay.
    pub async fn update(&self, zone_id: &str, record_id: &str, input: &RecordInput) -> Result<Record, DnsError> {
        let response = self
            .client()
            .patch("/zones/{zone}/dns_records/{record}")
            .url_parameters([("zone", zone_id), ("record", record_id)])
            .json(body(input))
            .await?;

        result(response)
    }

    pub async fn delete(&self, zone_id: &str, record_id: &str) -> Result<(), DnsError> {
        let response = self
            .client()
            .delete("/zones/{zone}/dns_records/{record}")
            .url_parameters([("zone", zone_id), ("record", record_id)])
            .await?;

        result::<Value>(response).map(|_| ())
    }

    async fn paged<T: DeserializeOwned>(&self, path: &str, per_page: u32) -> Result<Vec<T>, DnsError> {
        let mut items = Vec::new();
        let mut page = 1;

        loop {
            let response = self
                .client()
                .get(path)
                .query([("page", page), ("per_page", per_page)])
                .await?;
            let envelope = envelope::<Vec<T>>(response)?;
            let total_pages = envelope.result_info.map_or(1, |info| info.total_pages);

            items.extend(envelope.result.unwrap_or_default());

            if page >= total_pages {
                return Ok(items);
            }
            page += 1;
        }
    }

    fn client(&self) -> PendingRequest {
        client::base_url(BASE_URL).token(self.token).accept_json()
    }
}

fn body(input: &RecordInput) -> Value {
    let mut body = json!({
        "type": input.record_type,
        "name": input.name,
        "ttl": input.ttl,
    });

    if let Some(comment) = &input.comment {
        body["comment"] = json!(comment);
    }
    if input.is_proxiable() {
        body["proxied"] = json!(input.proxied);
    }
    match &input.srv {
        Some(srv) => body["data"] = json!(srv),
        None => body["content"] = json!(input.content),
    }
    if input.record_type == "MX" {
        body["priority"] = json!(input.priority.unwrap_or(10));
    }

    body
}

fn result<T: DeserializeOwned>(response: Response) -> Result<T, DnsError> {
    envelope(response)?
        .result
        .ok_or_else(|| DnsError::Api("Cloudflare returned no result.".into()))
}

fn envelope<T: DeserializeOwned>(response: Response) -> Result<Envelope<T>, DnsError> {
    let refused = matches!(response.status().as_u16(), 401 | 403);
    let Ok(envelope) = response.json::<Envelope<T>>() else {
        return Err(DnsError::Api(format!("Cloudflare answered {}.", response.status())));
    };

    if envelope.success {
        return Ok(envelope);
    }

    let message = envelope
        .errors
        .iter()
        .map(|error| format!("{} ({})", error.message, error.code))
        .collect::<Vec<_>>()
        .join("; ");

    let message = if message.is_empty() {
        format!("Cloudflare answered {}.", response.status())
    } else {
        message
    };

    Err(if refused {
        DnsError::Refused(message)
    } else {
        DnsError::Api(message)
    })
}

/// Cloudflare ids are 32 hex characters; refusing anything else keeps them out of the path...
fn segment(id: &str) -> Result<&str, DnsError> {
    if !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric()) {
        Ok(id)
    } else {
        Err(DnsError::Api("That isn't a Cloudflare id.".into()))
    }
}
