use laravel::db::Json;
use laravel::model::model;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// How the image of a Compose service stands against its registry, for one that asked for newer
/// images with `rizzy.update`. `support::image_updates` writes these.
#[model]
pub struct ImageUpdate {
    pub id: u64,
    pub service_id: u64,
    pub compose_service: String,
    /// As the Compose file that runs names it.
    pub image: String,
    /// `current`, `available` or `unknown`.
    pub state: String,
    pub found_digest: Option<String>,
    /// A newer patch version.
    pub found_version: Option<String>,
    /// Why nobody can tell, or why the hub doesn't install what it found by itself.
    pub detail: Option<String>,
    /// The places whose data an update deletes: they are volumes without a name, which go with
    /// their container.
    pub loses: Option<String>,
    pub checked_at: Option<Timestamp>,
    /// All the digests of the image. Written before it runs for the first time and cleared once it is
    /// good, so one that took the hub down with it is known as well.
    pub failed_digests: Option<Json<Vec<String>>>,
    pub failed_version: Option<String>,
    pub rolled_back: Option<Json<RolledBack>>,
    /// The last time the hub tried by itself.
    pub tried_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// The images somebody went back from, until one of them runs again. The hub installs none of them by
/// itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolledBack {
    pub digests: Vec<String>,
    pub versions: Vec<String>,
}

impl RolledBack {
    pub fn is_empty(&self) -> bool {
        self.digests.is_empty() && self.versions.is_empty()
    }

    pub fn add(&mut self, digests: impl IntoIterator<Item = String>, version: Option<String>) {
        for digest in digests {
            if !self.digests.contains(&digest) {
                self.digests.push(digest);
            }
        }
        if let Some(version) = version
            && !self.versions.contains(&version)
        {
            self.versions.push(version);
        }
    }

    /// Forgets the image that runs.
    pub fn forgive(&mut self, digests: &[String], version: Option<&str>) {
        self.digests.retain(|digest| !digests.contains(digest));
        self.versions.retain(|rejected| Some(rejected.as_str()) != version);
    }
}

impl ImageUpdate {
    pub fn is_available(&self) -> bool {
        self.state == "available"
    }

    fn has_failed(&self, digest: &String) -> bool {
        self.failed_digests
            .as_ref()
            .is_some_and(|failed| failed.0.contains(digest))
    }

    /// Whether one of these digests is of an image that did not work, or that somebody went back from.
    pub fn holds_back(&self, digests: &[String]) -> bool {
        let is_rejected = |back: &RolledBack| digests.iter().any(|digest| back.digests.contains(digest));

        digests.iter().any(|digest| self.has_failed(digest))
            || self.rolled_back.as_ref().is_some_and(|back| is_rejected(&back.0))
    }

    /// Whether what was found is what did not work, or what somebody went back from.
    pub fn is_held_back(&self) -> bool {
        let (version, digest) = (self.found_version.as_ref(), self.found_digest.as_ref());
        let has_failed = match version {
            Some(_) => self.failed_version.as_ref() == version,
            None => digest.is_some_and(|digest| self.has_failed(digest)),
        };
        let is_rejected = |back: &RolledBack| {
            version.is_some_and(|version| back.versions.contains(version))
                || digest.is_some_and(|digest| back.digests.contains(digest))
        };

        has_failed || self.rolled_back.as_ref().is_some_and(|back| is_rejected(&back.0))
    }
}
