//! What an image registry says about an image without downloading it: the digest a tag points at,
//! whether it knows a digest, and which tags there are. Anonymous only, https only.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_ops::Engine;
use laravel::cache;
use laravel::http::client::{Client, StreamedResponse, reqwest::redirect::Policy};
use laravel::stream::TryStreamExt;
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;
use url::Url;

const TIMEOUT: Duration = Duration::from_secs(10);
/// How long somebody who adds a database waits for the newest release.
const VERSIONS_TIMEOUT: Duration = Duration::from_secs(5);
const LARGEST_ANSWER: usize = 4 * 1024 * 1024;
const TAGS_PER_PAGE: u32 = 1000;
const MOST_PAGES: usize = 50;
const DOCKER_HUB: &str = "registry-1.docker.io";
const INDEXES: [&str; 2] = [
    "application/vnd.oci.image.index.v1+json",
    "application/vnd.docker.distribution.manifest.list.v2+json",
];
const ACCEPTED: &str = "application/vnd.oci.image.index.v1+json, \
    application/vnd.docker.distribution.manifest.list.v2+json, \
    application/vnd.oci.image.manifest.v1+json, \
    application/vnd.docker.distribution.manifest.v2+json";

/// An image's name, taken apart the way the engines do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// The host that answers for it: `registry-1.docker.io` for Docker Hub.
    pub registry: String,
    pub repository: String,
    pub tag: Option<String>,
    pub digest: Option<String>,
}

impl Reference {
    /// `None` for a name no registry could answer for, so nothing odd ever reaches an address.
    pub fn parse(image: &str) -> Option<Self> {
        let (name, digest) = match image.split_once('@') {
            Some((name, digest)) => (name, Some(digest)),
            None => (image, None),
        };
        // A colon before the last slash belongs to the registry's port.
        let (name, tag) = match name.rsplit_once(':') {
            Some((name, tag)) if !tag.contains('/') => (name, Some(tag)),
            _ => (name, None),
        };
        let (registry, path) = match name.split_once('/') {
            Some((host, path)) if host.contains(['.', ':']) || host == "localhost" => (host, path),
            _ => ("docker.io", name),
        };
        let on_docker_hub = matches!(registry, "docker.io" | "index.docker.io" | DOCKER_HUB);
        let reference = Self {
            registry: if on_docker_hub { DOCKER_HUB } else { registry }.to_owned(),
            repository: if on_docker_hub && !path.contains('/') {
                format!("library/{path}")
            } else {
                path.to_owned()
            },
            tag: tag.map(str::to_owned),
            digest: digest.map(str::to_owned),
        };

        let sound = is_host(&reference.registry)
            && reference.repository.split('/').all(is_path_part)
            && reference.tag.as_deref().is_none_or(is_tag)
            && reference.digest.as_deref().is_none_or(is_digest);
        sound.then_some(reference)
    }

    /// The registry as people write it.
    pub fn host(&self) -> &str {
        if self.registry == DOCKER_HUB {
            "docker.io"
        } else {
            &self.registry
        }
    }

    /// The image as people write it, without its registry and tag.
    pub fn name(&self) -> &str {
        match self.repository.strip_prefix("library/") {
            Some(name) if self.registry == DOCKER_HUB => name,
            _ => &self.repository,
        }
    }

    fn manifest(&self, of: &str) -> String {
        format!("https://{}/v2/{}/manifests/{of}", self.registry, self.repository)
    }
}

fn is_host(host: &str) -> bool {
    let (name, port) = host.split_once(':').unwrap_or((host, "443"));

    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        && port.parse::<u16>().is_ok()
}

fn is_path_part(part: &str) -> bool {
    part.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && part
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

fn is_tag(tag: &str) -> bool {
    (1..=128).contains(&tag.len())
        && !tag.starts_with(['.', '-'])
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn is_digest(digest: &str) -> bool {
    digest
        .strip_prefix("sha256:")
        .is_some_and(|hash| hash.len() == 64 && hash.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')))
}

/// What a tag points at now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagDigest {
    pub digest: String,
    /// The digests of the single platforms, when the tag points at an index of several and the
    /// digest itself was not among the known ones.
    pub platforms: Vec<String>,
}

impl TagDigest {
    /// Whether one of `digests`, those an image has on a machine, is what the tag points at.
    /// An engine may keep the index's digest or its own platform's.
    pub fn is_among(&self, digests: &[String]) -> bool {
        digests
            .iter()
            .any(|digest| *digest == self.digest || self.platforms.contains(digest))
    }
}

type Answers<T> = Mutex<HashMap<String, Arc<OnceCell<Result<T, String>>>>>;

/// One run of questions. It remembers every answer, failures too, so ten services on one image
/// ask once and a registry that is away is waited for once.
pub struct Registry {
    http: Client,
    tokens: Mutex<HashMap<String, String>>,
    /// Registries that asked to be left alone.
    limited: Mutex<HashSet<String>>,
    manifests: Answers<Option<Manifest>>,
    platforms: Answers<Vec<String>>,
    tags: Answers<Vec<String>>,
}

#[derive(Debug, Clone)]
struct Manifest {
    digest: String,
    is_index: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verb {
    Head,
    Get,
}

struct Answer {
    status: u16,
    digest: Option<String>,
    content_type: String,
    next: Option<String>,
    body: Vec<u8>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    pub fn new() -> Self {
        Self {
            http: Client::new()
                .timeout(TIMEOUT)
                .connect_timeout(TIMEOUT)
                .configure_transport(|transport| transport.redirect(Policy::none()).https_only(true)),
            tokens: Mutex::default(),
            limited: Mutex::default(),
            manifests: Mutex::default(),
            platforms: Mutex::default(),
            tags: Mutex::default(),
        }
    }

    /// The digest the image's tag points at now. `known` are the digests the machine has: only
    /// when the answer is none of them is the index read for its platforms, because Docker Hub
    /// counts that as a download.
    pub async fn digest_of(&self, image: &Reference, known: &[String]) -> Result<TagDigest, String> {
        let of = image.digest.as_deref().or(image.tag.as_deref()).unwrap_or("latest");
        let manifest = self
            .manifest(image, of)
            .await?
            .ok_or_else(|| format!("{} has no {}:{of}", image.host(), image.name()))?;
        let platforms = if manifest.is_index && !known.contains(&manifest.digest) {
            self.platforms(image, &manifest.digest).await?
        } else {
            Vec::new()
        };

        Ok(TagDigest {
            digest: manifest.digest,
            platforms,
        })
    }

    /// Whether the registry has this digest under the image's name, whatever its tags say.
    pub async fn knows(&self, image: &Reference, digest: &str) -> Result<bool, String> {
        if !is_digest(digest) {
            return Ok(false);
        }

        Ok(self.manifest(image, digest).await?.is_some())
    }

    /// Every tag of the image. A list that doesn't come to its end is an error: an old version
    /// would pass for the newest.
    pub async fn tags(&self, image: &Reference) -> Result<Vec<String>, String> {
        let key = format!("{}/{}", image.registry, image.repository);

        once(&self.tags, key, self.read_tags(image)).await
    }

    async fn read_tags(&self, image: &Reference) -> Result<Vec<String>, String> {
        #[derive(Deserialize)]
        struct Page {
            tags: Option<Vec<String>>,
        }

        let first = format!(
            "https://{}/v2/{}/tags/list?n={TAGS_PER_PAGE}",
            image.registry, image.repository
        );
        let mut page = Url::parse(&first).map_err(|_| unreadable(image))?;
        let mut tags = Vec::new();

        for _ in 0..MOST_PAGES {
            let answer = self.ask(image, Verb::Get, page.as_str()).await?;
            if answer.status == 404 {
                return Err(format!("{} has no {}", image.host(), image.name()));
            }
            let listed: Page = serde_json::from_slice(&answer.body).map_err(|_| unreadable(image))?;
            tags.extend(listed.tags.unwrap_or_default());

            let Some(next) = answer.next else {
                return Ok(tags);
            };
            let next = page.join(&next).map_err(|_| unreadable(image))?;
            if next.origin() != page.origin() {
                return Err(unreadable(image));
            }
            page = next;
        }

        Err(format!(
            "{} has too many tags of {} to read",
            image.host(),
            image.name()
        ))
    }

    /// `None` when the registry has no such tag or digest.
    async fn manifest(&self, image: &Reference, of: &str) -> Result<Option<Manifest>, String> {
        let url = image.manifest(of);

        once(&self.manifests, url.clone(), async {
            let head = self.ask(image, Verb::Head, &url).await?;
            if head.status == 404 {
                return Ok(None);
            }
            if let Some(digest) = head.digest {
                return Ok(Some(Manifest {
                    digest,
                    is_index: INDEXES.contains(&head.content_type.as_str()),
                }));
            }

            // Registries may leave the digest out: it is the hash of the manifest itself.
            let read = self.ask(image, Verb::Get, &url).await?;
            if read.status == 404 {
                return Ok(None);
            }
            Ok(Some(Manifest {
                digest: format!("sha256:{}", hex::encode(Sha256::digest(&read.body))),
                is_index: INDEXES.contains(&read.content_type.as_str()),
            }))
        })
        .await
    }

    async fn platforms(&self, image: &Reference, digest: &str) -> Result<Vec<String>, String> {
        let url = image.manifest(digest);

        once(&self.platforms, url.clone(), async {
            let answer = self.ask(image, Verb::Get, &url).await?;
            let index: Value = serde_json::from_slice(&answer.body).map_err(|_| unreadable(image))?;
            let manifests = index["manifests"].as_array().ok_or_else(|| unreadable(image))?;

            Ok(manifests
                .iter()
                .filter_map(|manifest| manifest["digest"].as_str())
                .map(str::to_owned)
                .collect())
        })
        .await
    }

    /// Sends one question, with an anonymous token when the registry asks for one. Answers with
    /// a success or a 404; everything else is an error in words.
    async fn ask(&self, image: &Reference, verb: Verb, url: &str) -> Result<Answer, String> {
        if self.limited.lock().unwrap().contains(&image.registry) {
            return Err(too_many(image));
        }

        let scope = format!("{}/{}", image.registry, image.repository);
        let token = self.tokens.lock().unwrap().get(&scope).cloned();
        let mut response = self.send(image, verb, url, token.as_deref()).await?;
        if response.status() == 401 {
            let challenge = response.header("www-authenticate").unwrap_or_default().to_owned();
            let token = self.token(image, &challenge).await?;
            self.tokens.lock().unwrap().insert(scope, token.clone());
            response = self.send(image, verb, url, Some(&token)).await?;
        }

        match response.status().as_u16() {
            200..=299 | 404 => {}
            401 | 403 => return Err(wants_login(image)),
            429 => return Err(self.leave_alone(image)),
            status => return Err(format!("{} answered {status} for {}", image.host(), image.name())),
        }

        let header = |name: &str| response.header(name).unwrap_or_default().to_owned();
        let content_type = header("content-type");
        Ok(Answer {
            status: response.status().as_u16(),
            digest: Some(header("docker-content-digest")).filter(|digest| is_digest(digest)),
            content_type: content_type.split(';').next().unwrap_or_default().trim().to_owned(),
            next: next_page(&header("link")),
            body: match verb {
                Verb::Head => Vec::new(),
                Verb::Get => read(image, response).await?,
            },
        })
    }

    async fn send(
        &self,
        image: &Reference,
        verb: Verb,
        url: &str,
        token: Option<&str>,
    ) -> Result<StreamedResponse, String> {
        let mut request = match verb {
            Verb::Head => self.http.head(url),
            Verb::Get => self.http.get(url),
        }
        .accept(ACCEPTED);
        if let Some(token) = token {
            request = request.token(token);
        }

        request.stream().await.map_err(|_| no_answer(image))
    }

    /// An anonymous token from the service the registry names in its refusal.
    async fn token(&self, image: &Reference, challenge: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Granted {
            token: Option<String>,
            access_token: Option<String>,
        }

        let asked = bearer(challenge).ok_or_else(|| wants_login(image))?;
        let mut service = asked
            .get("realm")
            .and_then(|realm| Url::parse(realm).ok())
            .filter(|realm| realm.scheme() == "https")
            .ok_or_else(|| wants_login(image))?;
        let scope = format!("repository:{}:pull", image.repository);
        if let Some(name) = asked.get("service") {
            service.query_pairs_mut().append_pair("service", name);
        }
        service.query_pairs_mut().append_pair("scope", &scope);

        let response = self
            .http
            .get(service.as_str())
            .stream()
            .await
            .map_err(|_| no_answer(image))?;
        match response.status().as_u16() {
            200..=299 => {}
            429 => return Err(self.leave_alone(image)),
            400..=499 => return Err(wants_login(image)),
            _ => return Err(no_answer(image)),
        }
        let granted: Granted = serde_json::from_slice(&read(image, response).await?).map_err(|_| unreadable(image))?;

        granted.token.or(granted.access_token).ok_or_else(|| wants_login(image))
    }

    fn leave_alone(&self, image: &Reference) -> String {
        self.limited.lock().unwrap().insert(image.registry.clone());

        too_many(image)
    }
}

/// Runs the question unless somebody asked it already, also when they still wait for the answer.
async fn once<T: Clone>(
    answers: &Answers<T>,
    key: String,
    question: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let answer = Arc::clone(answers.lock().unwrap().entry(key).or_default());

    answer.get_or_init(|| question).await.clone()
}

async fn read(image: &Reference, response: StreamedResponse) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    let mut chunks = response.chunks();
    while let Some(chunk) = chunks.try_next().await.map_err(|_| no_answer(image))? {
        if body.len() + chunk.len() > LARGEST_ANSWER {
            return Err(unreadable(image));
        }
        body.extend_from_slice(&chunk);
    }

    Ok(body)
}

/// The parts of a header between its commas. One inside quotes, or in an address between `<` and `>`,
/// belongs to its part.
fn listed(header: &str) -> impl Iterator<Item = &str> {
    let (mut quoted, mut in_address) = (false, false);

    header.split(move |c: char| {
        match c {
            '"' => quoted = !quoted,
            '<' if !quoted => in_address = true,
            '>' if !quoted => in_address = false,
            _ => {}
        }
        c == ',' && !quoted && !in_address
    })
}

/// The parameters of `Bearer realm="…",service="…"`.
fn bearer(challenge: &str) -> Option<HashMap<String, String>> {
    let (scheme, rest) = challenge.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }

    Some(
        listed(rest)
            .filter_map(|parameter| parameter.split_once('='))
            .map(|(name, value)| {
                (
                    name.trim().to_ascii_lowercase(),
                    value.trim().trim_matches('"').to_owned(),
                )
            })
            .collect(),
    )
}

/// The target of `<…>; rel="next"`, wherever it stands among the links.
fn next_page(links: &str) -> Option<String> {
    listed(links).find_map(|link| {
        let (target, parameters) = link.trim().strip_prefix('<')?.split_once('>')?;
        let is_next = parameters
            .split(';')
            .filter_map(|parameter| parameter.split_once('='))
            .filter(|(name, _)| name.trim().eq_ignore_ascii_case("rel"))
            .flat_map(|(_, relations)| relations.trim().trim_matches('"').split_whitespace())
            .any(|relation| relation.eq_ignore_ascii_case("next"));

        is_next.then(|| target.to_owned())
    })
}

fn wants_login(image: &Reference) -> String {
    format!("{} wants a login for {}", image.host(), image.name())
}

fn no_answer(image: &Reference) -> String {
    format!("{} did not answer", image.host())
}

fn too_many(image: &Reference) -> String {
    format!("{} was asked too often and wants the hub to wait", image.host())
}

fn unreadable(image: &Reference) -> String {
    format!(
        "{} gave an answer about {} the hub can't read",
        image.host(),
        image.name()
    )
}

/// The versions of an engine to choose from when it is added to a Compose file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Versions {
    pub latest: String,
    pub choices: Vec<VersionChoice>,
    /// False when the registry could not be asked, so this is the version the hub came with.
    pub from_registry: bool,
}

impl Versions {
    /// For whoever gets the built-in version without having asked for it.
    pub fn fallback_note(&self) -> Option<String> {
        (!self.from_registry).then(|| format!("The registry didn't answer, so {} was used.", self.latest))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionChoice {
    pub version: String,
    pub long_term: bool,
}

/// How many release lines are offered.
const LINES: usize = 5;
/// MariaDB's lines with long-term support: https://mariadb.org/about/#maintenance-policy
const LONG_TERM: [&[u64]; 4] = [&[10, 11], &[11, 4], &[11, 8], &[12, 3]];

/// The newest release of an engine and of its last lines, remembered for a day.
pub async fn versions(engine: Engine) -> Versions {
    let key = format!("engine-versions:{}", engine.key());
    if let Ok(Some(known)) = cache::get::<Versions>(&key).await {
        return known;
    }

    let image = Reference::parse(engine.repository()).expect("the hub's own image names are sound");
    let registry = Registry::new();
    let found = match tokio::time::timeout(VERSIONS_TIMEOUT, registry.tags(&image)).await {
        Ok(Ok(tags)) => newest(engine, &tags).ok_or_else(|| "it lists no release".to_owned()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(no_answer(&image)),
    };

    match found {
        Ok(versions) => {
            if let Err(error) = cache::put(&key, &versions, 1.day()).await {
                tracing::warn!(%error, "Couldn't keep the versions of a database engine");
            }
            versions
        }
        Err(error) => {
            tracing::warn!(engine = engine.key(), %error, "Offering the built-in version of a database engine");
            built_in(engine)
        }
    }
}

fn built_in(engine: Engine) -> Versions {
    let version = engine.default_version();

    Versions {
        latest: version.to_owned(),
        choices: vec![VersionChoice {
            version: version.to_owned(),
            long_term: numbers(version).is_some_and(|parts| is_long_term(engine, line_of(engine, &parts))),
        }],
        from_registry: false,
    }
}

/// The newest release of each of the last lines, and of MariaDB's older ones that are still
/// maintained: its short-term lines come so often that they would push those out.
fn newest(engine: Engine, tags: &[String]) -> Option<Versions> {
    let mut releases: Vec<Vec<u64>> = tags
        .iter()
        .filter_map(|tag| numbers(tag))
        .filter(|parts| (2..=3).contains(&parts.len()))
        .collect();
    // `8.4.0` comes before `8.4`, which moves on with the next patch.
    releases.sort_unstable_by(|a, b| b.cmp(a));
    releases.dedup_by(|a, b| line_of(engine, a) == line_of(engine, b));

    let choices: Vec<VersionChoice> = releases
        .iter()
        .enumerate()
        .map(|(at, parts)| (at, parts, is_long_term(engine, line_of(engine, parts))))
        .filter(|(at, _, long_term)| *at < LINES || *long_term)
        .map(|(_, parts, long_term)| VersionChoice {
            version: parts.iter().map(u64::to_string).collect::<Vec<_>>().join("."),
            long_term,
        })
        .collect();

    Some(Versions {
        latest: choices.first()?.version.clone(),
        choices,
        from_registry: true,
    })
}

/// `18.1` as numbers; `None` for anything else, such as `18.1-alpine` or `latest`.
fn numbers(tag: &str) -> Option<Vec<u64>> {
    tag.split('.')
        .map(|part| {
            let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| part.parse().ok()).flatten()
        })
        .collect()
}

fn line_of(engine: Engine, version: &[u64]) -> &[u64] {
    let parts = if engine == Engine::MariaDb { 2 } else { 1 };

    &version[..parts.min(version.len())]
}

fn is_long_term(engine: Engine, line: &[u64]) -> bool {
    engine == Engine::MariaDb && LONG_TERM.contains(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(image: &str) -> (String, String, Option<String>, Option<String>) {
        let image = Reference::parse(image).unwrap();

        (image.registry, image.repository, image.tag, image.digest)
    }

    #[test]
    fn references_are_taken_apart_like_the_engines_do() {
        let digest = format!("sha256:{}", "a".repeat(64));
        let hub =
            |repository: &str, tag: Option<&str>| (DOCKER_HUB.into(), repository.into(), tag.map(str::to_owned), None);

        assert_eq!(parsed("postgres"), hub("library/postgres", None));
        assert_eq!(parsed("docker.io/postgres:18.1"), hub("library/postgres", Some("18.1")));
        assert_eq!(parsed("me/app:1"), hub("me/app", Some("1")));
        assert_eq!(
            parsed(&format!("ghcr.io/me/app/web:v2@{digest}")),
            ("ghcr.io".into(), "me/app/web".into(), Some("v2".into()), Some(digest))
        );
        assert_eq!(
            parsed("registry.home:5000/app"),
            ("registry.home:5000".into(), "app".into(), None, None)
        );
    }

    #[test]
    fn names_no_registry_could_have_are_refused() {
        for image in [
            "",
            "App",
            "ghcr.io/",
            "ghcr.io/../x",
            "me/app:",
            "me/app:a b",
            "me/app@sha256:short",
            "me//app",
            "a.b:port/app",
            "me/app?x=1",
        ] {
            assert_eq!(Reference::parse(image), None, "{image}");
        }
    }

    #[test]
    fn a_challenge_keeps_the_commas_in_its_values() {
        let asked = bearer(r#"Bearer realm="https://a.test/token",service="a.test",scope="repository:x:pull,push""#);
        let asked = asked.unwrap();

        assert_eq!(asked["realm"], "https://a.test/token");
        assert_eq!(asked["service"], "a.test");
        assert_eq!(asked["scope"], "repository:x:pull,push");
        assert!(bearer(r#"Basic realm="a""#).is_none());
        assert!(bearer("").is_none());
    }

    #[test]
    fn the_next_page_is_the_link_that_says_so() {
        let prev = r#"</v2/x/tags/list?last=a,b>; rel="prev""#;
        let next = r#"</v2/x/tags/list?last=y,z>; title="a, b"; rel="next""#;
        let expected = Some("/v2/x/tags/list?last=y,z".to_owned());

        assert_eq!(next_page(next), expected);
        assert_eq!(next_page(&format!("{prev}, {next}")), expected);
        assert_eq!(next_page(&format!("{next}, {prev}")), expected);
        assert_eq!(next_page("<b>; rel=next").as_deref(), Some("b"));
        assert_eq!(next_page(prev), None);
        assert_eq!(next_page(""), None);
    }

    fn offered(engine: Engine, tags: &[&str]) -> (String, Vec<(String, bool)>) {
        let tags: Vec<String> = tags.iter().map(|tag| (*tag).to_owned()).collect();
        let versions = newest(engine, &tags).unwrap();
        let choices = versions.choices.into_iter().map(|c| (c.version, c.long_term));

        (versions.latest, choices.collect())
    }

    #[test]
    fn the_newest_release_of_each_line_is_offered() {
        let (latest, choices) = offered(
            Engine::Postgres,
            &[
                "latest",
                "9.6.24",
                "13.2",
                "14.9",
                "14.10",
                "15.1",
                "16.0",
                "17.7",
                "18",
                "18.1",
                "18.1-alpine",
                "19beta1",
                "20-rc1",
                "18.0",
            ],
        );

        assert_eq!(latest, "18.1");
        let versions: Vec<&str> = choices.iter().map(|(version, _)| version.as_str()).collect();
        assert_eq!(versions, ["18.1", "17.7", "16.0", "15.1", "14.10"]);
        assert!(choices.iter().all(|(_, long_term)| !long_term));
    }

    #[test]
    fn a_release_is_pinned_in_full() {
        let (latest, choices) = offered(Engine::Redis, &["8", "8.4", "8.4.0", "8.10", "8.10.1", "7.4.2", "7.4"]);

        assert_eq!(latest, "8.10.1");
        assert_eq!(choices[1].0, "7.4.2");
    }

    #[test]
    fn mariadbs_long_term_lines_are_marked_and_stay_on_offer() {
        let (latest, choices) = offered(
            Engine::MariaDb,
            &[
                "13.1.2", "13.0.2", "12.3.4", "12.2.2", "12.1.2", "12.0.2", "11.8.10", "11.8.9", "11.7.2", "11.4.14",
                "10.11.20", "10.6.27", "10.5.29",
            ],
        );

        assert_eq!(latest, "13.1.2");
        let expected = [
            ("13.1.2", false),
            ("13.0.2", false),
            ("12.3.4", true),
            ("12.2.2", false),
            ("12.1.2", false),
            ("11.8.10", true),
            ("11.4.14", true),
            ("10.11.20", true),
        ];
        assert_eq!(
            choices,
            expected.map(|(version, long_term)| (version.to_owned(), long_term))
        );
    }

    #[test]
    fn without_a_release_there_is_nothing_to_offer() {
        assert_eq!(
            newest(Engine::Valkey, &["latest".to_owned(), "9-alpine".to_owned()]),
            None
        );
        assert!(built_in(Engine::MariaDb).choices[0].long_term);
        assert!(!built_in(Engine::Postgres).choices[0].long_term);
    }
}
