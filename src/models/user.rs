use laravel::auth::{Authenticatable, RememberToken};
use laravel::db::Json;
use laravel::hash::PasswordHash;
use laravel::model::{Faker, HasMany, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Bookmark, HomeWidget, Panel, Passkey};

#[model(route_key = "uuid", hooks)]
#[derive(Authenticatable)]
pub struct User {
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub totp_secret: Option<String>,
    pub search_url: Option<String>,
    #[default]
    pub home_widgets: Json<Vec<HomeWidget>>,
    pub home_note: Option<String>,
    /// The `id` of the newest notification this account has seen.
    #[serde(skip)]
    pub notifications_read: Option<u64>,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub bookmarks: HasMany<Bookmark>,
    #[has_many]
    pub panels: HasMany<Panel>,
    #[has_many]
    pub passkeys: HasMany<Passkey>,
}

impl User {
    pub const DEFAULT_SEARCH_URL: &str = "https://duckduckgo.com/?q={query}";

    /// The startpage layout, or the default one until the user arranges their own.
    pub fn widgets(&self) -> Vec<HomeWidget> {
        if self.home_widgets.0.is_empty() {
            HomeWidget::defaults()
        } else {
            self.home_widgets
                .0
                .iter()
                .cloned()
                .map(HomeWidget::normalized)
                .collect()
        }
    }

    pub fn search_template(&self) -> &str {
        self.search_url.as_deref().unwrap_or(Self::DEFAULT_SEARCH_URL)
    }

    pub fn has_totp(&self) -> bool {
        self.totp_secret.is_some()
    }
}

crate::models::public_id!(User);

#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            name: fake.name(),
            email: fake.unique().email(),
            email_verified_at: laravel::now(),
            password: "password",
        })
    }
}
