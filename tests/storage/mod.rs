//! An S3 destination that keeps what it is given, in memory.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use app::models::S3Destination;
use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::model::create;

type Objects = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// The bucket of the destination `garage`. Everything else on the network is out of reach.
#[derive(Clone, Default)]
pub struct Storage {
    objects: Objects,
    is_down: Arc<AtomicBool>,
}

impl Storage {
    pub async fn new() -> laravel::Result<(Self, client::HttpFake)> {
        let storage = Self::default();
        create!(S3Destination {
            name: "garage",
            endpoint: "http://10.213.7.2:3900",
            region: "garage",
            bucket: "backups",
            access_key: "GK123",
            secret_key: "secret",
            path_style: true,
        })
        .await?;
        let (objects, is_down) = (storage.objects.clone(), storage.is_down.clone());
        let http = client::fake().with("10.213.7.2:3900/*", move |request: &Request| {
            if is_down.load(Ordering::Relaxed) {
                return client::response().status(503);
            }
            let url = url::Url::parse(request.url()).unwrap();
            let key = url.path().trim_start_matches("/backups/").to_owned();
            let mut objects = objects.lock().unwrap();
            let method = request.method();
            if *method == Method::PUT {
                objects.insert(key, request.body().to_vec());
                return client::response();
            }
            if *method == Method::DELETE {
                objects.remove(&key);
                return client::response();
            }
            match objects.get(&key) {
                Some(bytes) if *method == Method::HEAD => {
                    client::response().header("content-length", &bytes.len().to_string())
                }
                Some(bytes) => client::response().body(bytes.clone()),
                None => client::response().status(404),
            }
        });

        Ok((storage, http))
    }

    /// Refuses everything from now on, or takes it again.
    pub fn is_down(&self, is_down: bool) {
        self.is_down.store(is_down, Ordering::Relaxed);
    }

    pub fn put(&self, key: &str, bytes: &[u8]) {
        self.objects.lock().unwrap().insert(key.to_owned(), bytes.to_vec());
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.objects.lock().unwrap().get(key).cloned()
    }

    pub fn keys(&self) -> Vec<String> {
        self.objects.lock().unwrap().keys().cloned().collect()
    }
}
