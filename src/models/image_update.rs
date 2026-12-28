use laravel::model::model;
use laravel::time::Timestamp;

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
    pub checked_at: Option<Timestamp>,
    /// Written before the image runs for the first time and cleared once it is good, so one that
    /// took the hub down with it is known as well.
    pub failed_digest: Option<String>,
    pub failed_version: Option<String>,
    /// The last time the hub tried by itself.
    pub tried_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl ImageUpdate {
    pub fn is_available(&self) -> bool {
        self.state == "available"
    }

    /// Whether what was found is what did not work.
    pub fn is_held_back(&self) -> bool {
        match (&self.found_version, &self.found_digest) {
            (Some(version), _) => self.failed_version.as_ref() == Some(version),
            (None, Some(digest)) => self.failed_digest.as_ref() == Some(digest),
            (None, None) => false,
        }
    }
}
