//! A registry at `registry.test` that holds what a test puts there.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use laravel::http::client::{self, HttpFake, Request};
use serde_json::json;

#[derive(Default)]
struct Stock {
    /// Digests by `image:tag`.
    tags: BTreeMap<String, String>,
    /// Digests a tag had once, which a registry still knows.
    known: BTreeSet<String>,
    away: bool,
}

pub struct Shelf {
    stock: Arc<Mutex<Stock>>,
    pub http: HttpFake,
}

impl Shelf {
    pub fn new() -> Self {
        let stock = Arc::new(Mutex::new(Stock::default()));
        let held = stock.clone();
        let http = client::fake().with("registry.test/*", move |request: &Request| {
            let stock = held.lock().unwrap();
            if stock.away {
                return client::response().status(503);
            }
            let url = request.url();
            let path = url.split_once("/v2/").map_or("", |(_, path)| path);
            if let Some((image, _)) = path.split_once("/tags/list") {
                let beginning = format!("{image}:");
                let tags: Vec<&str> = stock
                    .tags
                    .keys()
                    .filter_map(|tag| tag.strip_prefix(&beginning))
                    .collect();
                return client::response().json(json!({ "tags": tags }));
            }
            let (image, of) = path.split_once("/manifests/").unwrap_or_default();
            let digest = match stock.known.contains(of) {
                true => Some(of.to_owned()),
                false => stock.tags.get(&format!("{image}:{of}")).cloned(),
            };
            match digest {
                Some(digest) => client::response()
                    .header("docker-content-digest", &digest)
                    .header("content-type", "application/vnd.oci.image.manifest.v1+json"),
                None => client::response().status(404),
            }
        });

        Self { stock, http }
    }

    /// Points `image:tag` at the image with this ID.
    pub fn publish(&self, tag: &str, id: &str) {
        let digest = format!("sha256:{id}");
        let mut stock = self.stock.lock().unwrap();
        stock.known.insert(digest.clone());
        stock.tags.insert(tag.to_owned(), digest);
    }

    pub fn is_away(&self, away: bool) {
        self.stock.lock().unwrap().away = away;
    }

    pub fn questions(&self) -> usize {
        self.http.sent().len()
    }
}
