//! The hub as an OpenID Connect relying party: discovery, the authorization code flow with PKCE,
//! and ID token checks. The framework's social login takes its clients from the environment at
//! boot, sends no nonce and doesn't check signatures, so providers added at runtime use this.

use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::db;
use laravel::http::client::reqwest::dns::{Addrs, Name, Resolve, Resolving};
use laravel::http::client::{self, PendingRequest, reqwest::redirect::Policy};
use laravel::stream::TryStreamExt;
use ring::signature::{self, RsaPublicKeyComponents, UnparsedPublicKey};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::{Host, Url};

const TIMEOUT: Duration = Duration::from_secs(10);
const LARGEST: usize = 512 * 1024;
/// How far the provider's clock may be off, in seconds.
const LEEWAY: i64 = 60;
const WELL_KNOWN: &str = "/.well-known/openid-configuration";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Use an https:// address without a query or a password in it. Plain http only works on this machine.")]
    Address,
    #[error("The provider's {0} isn't an https:// address, or it points at the hub's own machine.")]
    Endpoint(&'static str),
    #[error("{0}")]
    OffLimits(OffLimits),
    #[error("Couldn't reach {url}: {source}")]
    Unreachable { url: String, source: client::Error },
    #[error("{0} took too long to answer.")]
    Slow(String),
    #[error("It didn't answer just now. Try again in a few seconds.")]
    Resting,
    #[error("The stored client secret can't be decrypted, because APP_KEY has changed. Enter it again.")]
    Secret,
    #[error("{url} answered {status}. The hub doesn't follow redirects here.")]
    Status { url: String, status: u16 },
    #[error("{0} didn't answer with the JSON an OpenID Connect provider sends.")]
    Unreadable(String),
    #[error("The provider calls itself {0}. Use that as the issuer.")]
    IssuerChanged(String),
    #[error("The provider refused the code: {0}.")]
    Exchange(String),
    #[error(
        "The provider signs ID tokens with {0}, which the hub doesn't accept. Pick an RSA, EC or Ed25519 signing key there."
    )]
    Algorithm(String),
    #[error("{0} lists no signing key the hub can use. Pick an RSA, EC or Ed25519 signing key at the provider.")]
    NoKeys(String),
    #[error("The ID token isn't valid: {0}.")]
    Token(&'static str),
}

/// The parts of a provider's discovery document the hub uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, db::Json)]
pub struct Discovery {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub jwks_uri: String,
    #[serde(default)]
    pub token_endpoint_auth_methods_supported: Vec<String>,
    #[serde(default)]
    pub id_token_signing_alg_values_supported: Vec<String>,
    /// The provider names itself in the callback (RFC 9207), so an answer without it is refused.
    #[serde(default)]
    pub authorization_response_iss_parameter_supported: bool,
}

/// The hub's registration at a provider.
pub struct Registration<'a> {
    pub client_id: &'a str,
    pub client_secret: &'a str,
    /// See [`is_on_local_network`].
    pub on_local_network: bool,
}

/// One trip to the provider and back. It waits in the session, never in the URL.
#[derive(Clone, Serialize, Deserialize)]
pub struct Flow {
    pub state: String,
    nonce: String,
    verifier: String,
    redirect_uri: String,
}

/// Who the provider says signed in, once its ID token passed every check.
#[derive(Debug, PartialEq)]
pub struct Person {
    pub subject: String,
    pub email: Option<String>,
}

/// The one address providers send people back to, built from APP_URL and not from the request.
pub fn redirect_uri() -> String {
    format!(
        "{}/auth/sso/callback",
        laravel::config().app.url.as_str().trim_end_matches('/')
    )
}

/// Whether an issuer is on a local network now, or `None` when its name can't be looked up. Ask it
/// when an account saves the provider and keep the answer: whoever runs the issuer's DNS could
/// otherwise open the hub's networks to it later.
pub async fn is_on_local_network(issuer: &str) -> Option<bool> {
    Reach::of(Url::parse(issuer.trim()).ok()?, false)
        .issuer_is_local()
        .await
}

/// Reads the provider's discovery document. `issuer` may miss or have a trailing slash too many;
/// the answer holds the provider's own spelling.
pub async fn discover(issuer: &str, on_local_network: bool) -> Result<Discovery, Error> {
    let issuer = issuer.trim();
    let base = issuer.strip_suffix(WELL_KNOWN).unwrap_or(issuer).trim_end_matches('/');
    let address = Url::parse(base).ok().filter(|url| {
        is_safe(url)
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none()
    });
    let Some(address) = address else {
        return Err(Error::Address);
    };

    let reach = Reach::of(address.clone(), on_local_network);
    let discovery: Discovery = fetch(&format!("{base}{WELL_KNOWN}"), &reach).await?;
    if discovery.issuer.trim_end_matches('/') != base {
        return Err(Error::IssuerChanged(discovery.issuer));
    }
    for (name, endpoint) in [
        ("authorization endpoint", &discovery.authorization_endpoint),
        ("token endpoint", &discovery.token_endpoint),
        ("key set address", &discovery.jwks_uri),
    ] {
        // A provider elsewhere must not aim the hub's requests at what listens on its own machine.
        let fits = |url: Url| is_safe(&url) && (is_loopback(&address) || !is_loopback(&url));
        if !Url::parse(endpoint).is_ok_and(fits) {
            return Err(Error::Endpoint(name));
        }
    }

    Ok(discovery)
}

/// Asks again for both documents a sign-in needs, and answers how many of the provider's keys the
/// hub could check a token with. The client ID and secret only come into play when someone signs in.
pub async fn probe(issuer: &str, on_local_network: bool) -> Result<usize, Error> {
    let discovery = discover(issuer, on_local_network).await?;
    if discovery.issuer != issuer {
        return Err(Error::IssuerChanged(discovery.issuer));
    }
    let signs_with = &discovery.id_token_signing_alg_values_supported;
    if !signs_with.is_empty() && signs_with.iter().all(|name| Algorithm::named(name).is_none()) {
        return Err(Error::Algorithm(signs_with.join(", ")));
    }

    discovery.check_endpoints(on_local_network).await?;
    let keys: KeySet = fetch(&discovery.jwks_uri, &discovery.reach(on_local_network)?).await?;
    let usable = keys
        .keys
        .iter()
        .filter_map(|key| Key::deserialize(key).ok())
        .filter(Key::is_usable)
        .count();
    if usable == 0 {
        return Err(Error::NoKeys(discovery.jwks_uri));
    }

    Ok(usable)
}

impl Discovery {
    /// Refuses endpoints the hub would never connect to. Without this a provider could be saved,
    /// and pass its test, while every sign-in fails.
    pub async fn check_endpoints(&self, on_local_network: bool) -> Result<(), Error> {
        let reach = self.reach(on_local_network)?;
        for endpoint in [&self.token_endpoint, &self.jwks_uri] {
            reach.look_up_and_check(endpoint).await.map_err(Error::OffLimits)?;
        }

        Ok(())
    }

    fn reach(&self, on_local_network: bool) -> Result<Reach, Error> {
        let issuer = Url::parse(&self.issuer).map_err(|_| Error::Address)?;

        Ok(Reach::of(issuer, on_local_network))
    }
}

impl Flow {
    pub fn start() -> Self {
        Self {
            state: laravel::str::random(40),
            nonce: laravel::str::random(40),
            verifier: laravel::str::random(64),
            redirect_uri: redirect_uri(),
        }
    }

    /// Where to send the browser.
    pub fn authorize_url(&self, discovery: &Discovery, client_id: &str, scopes: &str) -> Result<String, Error> {
        let mut url =
            Url::parse(&discovery.authorization_endpoint).map_err(|_| Error::Endpoint("authorization endpoint"))?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("scope", scopes)
            .append_pair("state", &self.state)
            .append_pair("nonce", &self.nonce)
            .append_pair(
                "code_challenge",
                &URL_SAFE_NO_PAD.encode(Sha256::digest(&self.verifier)),
            )
            .append_pair("code_challenge_method", "S256");

        Ok(url.into())
    }

    /// Trades the callback's code for an ID token and checks it.
    pub async fn finish(
        &self,
        discovery: &Discovery,
        registration: &Registration<'_>,
        code: &str,
    ) -> Result<Person, Error> {
        let token = self.exchange(discovery, registration, code).await?;
        let reach = discovery.reach(registration.on_local_network)?;
        let keys: KeySet = fetch(&discovery.jwks_uri, &reach).await?;

        let claims = verified_claims(&token, &keys)?;
        claims.check(
            &discovery.issuer,
            registration.client_id,
            &self.nonce,
            laravel::now().timestamp().as_second(),
        )
    }

    async fn exchange(
        &self,
        discovery: &Discovery,
        registration: &Registration<'_>,
        code: &str,
    ) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct Tokens {
            id_token: String,
        }

        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("code_verifier", self.verifier.as_str()),
        ];
        let request = client::post(&discovery.token_endpoint);

        // Basic is what a provider that lists nothing supports, and it takes form-encoded values
        // (RFC 6749, 2.3.1).
        let methods = &discovery.token_endpoint_auth_methods_supported;
        let lists = |name: &str| methods.iter().any(|method| method == name);
        let request = if lists("client_secret_post") && !lists("client_secret_basic") {
            form.push(("client_id", registration.client_id));
            form.push(("client_secret", registration.client_secret));
            request
        } else {
            request.basic_auth(encoded(registration.client_id), encoded(registration.client_secret))
        };

        let reach = discovery.reach(registration.on_local_network)?;
        let (status, body) = send(request.form(form), &discovery.token_endpoint, &reach).await?;
        if !(200..300).contains(&status) {
            let reason = serde_json::from_slice::<Value>(&body)
                .ok()
                .and_then(|answer| answer.get("error")?.as_str().map(str::to_owned));
            return Err(Error::Exchange(reason.unwrap_or_else(|| format!("HTTP {status}"))));
        }
        let tokens: Tokens =
            serde_json::from_slice(&body).map_err(|_| Error::Exchange("the answer has no ID token".to_owned()))?;

        Ok(tokens.id_token)
    }
}

/// Https, or plain http that never leaves this machine.
fn is_safe(url: &Url) -> bool {
    url.has_host() && (url.scheme() == "https" || (url.scheme() == "http" && is_loopback(url)))
}

fn is_loopback(url: &Url) -> bool {
    let ip = match url.host() {
        Some(Host::Domain(name)) => return is_localhost(name),
        Some(Host::Ipv4(ip)) => IpAddr::V4(ip),
        Some(Host::Ipv6(ip)) => IpAddr::V6(ip).to_canonical(),
        None => return false,
    };

    is_this_machine(ip)
}

/// The IP address a URL names outright, if it isn't a host name.
fn written_ip(url: &Url) -> Option<IpAddr> {
    match url.host()? {
        Host::Ipv4(ip) => Some(ip.into()),
        Host::Ipv6(ip) => Some(ip.into()),
        Host::Domain(_) => None,
    }
}

fn is_localhost(name: &str) -> bool {
    let name = name.trim_end_matches('.');

    name == "localhost" || name.ends_with(".localhost")
}

fn is_this_machine(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();

    // Linux connects 0.0.0.0 to this machine too.
    ip.is_loopback() || ip.is_unspecified()
}

/// Where clouds hand a machine its own credentials.
fn is_link_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}

/// An address that isn't on the public internet: a LAN, or a VPN such as the hub's WireGuard network.
fn is_local_network(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            ip.is_private()
                || matches!(
                    (a, b, c),
                    (0 | 240.., ..) | (100, 64..=127, _) | (192, 0, 0) | (198, 18 | 19, _)
                )
        }
        // Everything public is in 2000::/3. 2002::/16 wraps an IPv4 address, which may be a local one.
        IpAddr::V6(ip) => ip.segments()[0] & 0xe000 != 0x2000 || ip.segments()[0] == 0x2002,
    }
}

type Lookup = fn(String) -> Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>>;

/// Where the hub's requests to one provider may end. Its documents name hosts, and DNS decides
/// where those lead, so this looks at the addresses the hub is about to connect to:
/// - the hub's own machine only when the issuer is written as a loopback address or `localhost`;
/// - a local network only when the issuer was on one when it was saved, which keeps a provider at
///   home working;
/// - link-local addresses as little as the hub's own machine, because clouds keep secrets there;
/// - the public internet always.
#[derive(Clone)]
struct Reach {
    issuer: Url,
    on_local_network: bool,
    lookup: Lookup,
}

#[derive(Debug, thiserror::Error)]
pub enum OffLimits {
    #[error("{0} leads to the hub's own machine or to a local network this issuer isn't on.")]
    Elsewhere(String),
    #[error("{0} is on a local network now, but wasn't when this provider was saved. If you moved it, save it again.")]
    Moved(String),
}

impl Reach {
    fn of(issuer: Url, on_local_network: bool) -> Self {
        Self {
            issuer,
            on_local_network,
            lookup: |host| {
                Box::pin(async move {
                    let search = tokio::task::spawn_blocking(move || {
                        Ok((host.as_str(), 0)
                            .to_socket_addrs()?
                            .map(|address| address.ip())
                            .collect())
                    });
                    tokio::time::timeout(TIMEOUT, search).await??
                })
            },
        }
    }

    /// The addresses among `found` that a request to `host` may connect to.
    fn admit(&self, host: &str, mut found: Vec<IpAddr>) -> Result<Vec<IpAddr>, OffLimits> {
        let mut moved = false;
        // Plain http is allowed to these names because it stays on this machine.
        if is_localhost(host) {
            found.retain(|ip| is_this_machine(*ip));
        }
        if !is_loopback(&self.issuer) {
            found.retain(|ip| !is_this_machine(*ip) && !is_link_local(*ip));
            if !self.on_local_network {
                moved = !found.is_empty() && self.issuer.host_str() == Some(host);
                found.retain(|ip| !is_local_network(*ip));
            }
        }
        if found.is_empty() {
            let why = if moved { OffLimits::Moved } else { OffLimits::Elsewhere };
            return Err(why(host.to_owned()));
        }

        Ok(found)
    }

    async fn issuer_is_local(&self) -> Option<bool> {
        let found = match written_ip(&self.issuer) {
            Some(ip) => vec![ip],
            None => (self.lookup)(self.issuer.host_str()?.to_owned()).await.ok()?,
        };

        Some(
            found
                .into_iter()
                .any(|ip| is_local_network(ip) && !is_this_machine(ip) && !is_link_local(ip)),
        )
    }

    /// Checks an address written into the URL itself, which a request never looks up.
    fn check(&self, url: &str) -> Result<(), OffLimits> {
        match Url::parse(url).ok().as_ref().and_then(written_ip) {
            Some(ip) => self.admit(&ip.to_string(), vec![ip]).map(drop),
            None => Ok(()),
        }
    }

    /// Checks a URL ahead of any request to it. A name that can't be looked up now passes: that
    /// says nothing about where it leads.
    async fn look_up_and_check(&self, url: &str) -> Result<(), OffLimits> {
        self.check(url)?;
        let Ok(url) = Url::parse(url) else { return Ok(()) };
        let Some(Host::Domain(name)) = url.host() else {
            return Ok(());
        };

        match (self.lookup)(name.to_owned()).await {
            Ok(found) => self.admit(name, found).map(drop),
            Err(_) => Ok(()),
        }
    }
}

impl Resolve for Reach {
    fn resolve(&self, name: Name) -> Resolving {
        let reach = self.clone();

        Box::pin(async move {
            let found = (reach.lookup)(name.as_str().to_owned()).await?;
            let admitted = reach.admit(name.as_str(), found)?;

            Ok(Box::new(admitted.into_iter().map(|ip| SocketAddr::new(ip, 0))) as Addrs)
        })
    }
}

fn encoded(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

async fn fetch<T: DeserializeOwned>(url: &str, reach: &Reach) -> Result<T, Error> {
    let (status, body) = send(client::get(url), url, reach).await?;
    if !(200..300).contains(&status) {
        return Err(Error::Status {
            url: url.to_owned(),
            status,
        });
    }

    serde_json::from_slice(&body).map_err(|_| Error::Unreadable(url.to_owned()))
}

/// The client's own timeout starts over with every chunk, so this one bounds the whole answer.
async fn send(request: PendingRequest, url: &str, reach: &Reach) -> Result<(u16, Vec<u8>), Error> {
    tokio::time::timeout(TIMEOUT, receive(request, url, reach))
        .await
        .unwrap_or_else(|_| Err(Error::Slow(url.to_owned())))
}

/// Redirects aren't followed, so the client secret only ever goes to the listed address, and the
/// answer is read only up to the size limit. No proxy either: it would look names up by itself,
/// where [`Reach`] has no say.
async fn receive(request: PendingRequest, url: &str, reach: &Reach) -> Result<(u16, Vec<u8>), Error> {
    reach.check(url).map_err(Error::OffLimits)?;
    let resolver = Arc::new(reach.clone());
    let unreachable = |source| Error::Unreachable {
        url: url.to_owned(),
        source,
    };

    let response = request
        .accept_json()
        .timeout(TIMEOUT)
        .configure_transport(move |transport| {
            transport
                .redirect(Policy::none())
                .no_proxy()
                .dns_resolver(Arc::clone(&resolver))
        })
        .stream()
        .await
        .map_err(unreachable)?;
    let status = response.status().as_u16();

    let mut body = Vec::new();
    let mut chunks = response.chunks();
    while let Some(chunk) = chunks.try_next().await.map_err(unreachable)? {
        if body.len() + chunk.len() > LARGEST {
            return Err(Error::Unreadable(url.to_owned()));
        }
        body.extend_from_slice(&chunk);
    }

    Ok((status, body))
}

/// Keys stay raw until one is needed: a provider may publish kinds the hub doesn't know.
#[derive(Deserialize)]
struct KeySet {
    #[serde(default)]
    keys: Vec<Value>,
}

#[derive(Deserialize)]
struct Key {
    kty: String,
    kid: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    alg: Option<String>,
    crv: Option<String>,
    n: Option<String>,
    e: Option<String>,
    x: Option<String>,
    y: Option<String>,
}

impl Key {
    /// Whether it signs, and with a kind of key the hub can check.
    fn is_usable(&self) -> bool {
        let known = match (self.kty.as_str(), self.crv.as_deref()) {
            ("RSA", _) => self.n.is_some() && self.e.is_some(),
            ("EC", Some("P-256" | "P-384")) => self.x.is_some() && self.y.is_some(),
            ("OKP", Some("Ed25519")) => self.x.is_some(),
            _ => false,
        };

        known
            && self.usage.as_deref().is_none_or(|usage| usage == "sig")
            && self.alg.as_deref().is_none_or(|alg| Algorithm::named(alg).is_some())
    }
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: Option<String>,
    crit: Option<Value>,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    aud: Audience,
    azp: Option<String>,
    exp: f64,
    iat: f64,
    nbf: Option<f64>,
    nonce: Option<String>,
    email: Option<Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

/// The token's claims, readable only once a key of the provider signed them.
fn verified_claims(token: &str, keys: &KeySet) -> Result<Claims, Error> {
    const MALFORMED: Error = Error::Token("it is malformed");

    let (signed, signature) = token.rsplit_once('.').ok_or(MALFORMED)?;
    let (header, payload) = signed.split_once('.').ok_or(MALFORMED)?;
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| MALFORMED)?;
    let header: Header = part(header).ok_or(MALFORMED)?;

    let Some(algorithm) = Algorithm::named(&header.alg) else {
        return Err(Error::Algorithm(header.alg));
    };
    if header.crit.is_some() {
        return Err(Error::Token("it needs an extension the hub doesn't know"));
    }

    let signed_by_provider = keys
        .keys
        .iter()
        .filter_map(|key| Key::deserialize(key).ok())
        .filter(|key| header.kid.is_none() || key.kid == header.kid)
        .filter(|key| key.usage.as_deref().is_none_or(|usage| usage == "sig"))
        .filter(|key| key.alg.as_deref().is_none_or(|alg| alg == header.alg))
        .any(|key| algorithm.verifies(&key, signed.as_bytes(), &signature));
    if !signed_by_provider {
        return Err(Error::Token("none of the provider's keys signed it"));
    }

    part(payload).ok_or(MALFORMED)
}

fn part<T: DeserializeOwned>(encoded: &str) -> Option<T> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()
}

impl Claims {
    fn check(self, issuer: &str, client_id: &str, nonce: &str, now: i64) -> Result<Person, Error> {
        if self.iss != issuer {
            return Err(Error::Token("another issuer made it"));
        }
        let (for_the_hub, shared) = match &self.aud {
            Audience::One(audience) => (audience == client_id, false),
            Audience::Many(audiences) => (audiences.iter().any(|a| a == client_id), audiences.len() > 1),
        };
        let party_matches = match &self.azp {
            Some(party) => party == client_id,
            None => !shared,
        };
        if !for_the_hub || !party_matches {
            return Err(Error::Token("it was made for another application"));
        }
        if self.exp as i64 + LEEWAY <= now {
            return Err(Error::Token("it has expired"));
        }
        if self.iat.max(self.nbf.unwrap_or_default()) as i64 > now + LEEWAY {
            return Err(Error::Token("it is from the future; check both machines' clocks"));
        }
        if self.nonce.as_deref() != Some(nonce) {
            return Err(Error::Token("it belongs to another sign-in"));
        }
        if self.sub.is_empty() || self.sub.chars().count() > 255 {
            return Err(Error::Token("it names nobody"));
        }

        let email = self.email.as_ref().and_then(Value::as_str);
        Ok(Person {
            subject: self.sub,
            email: email.map(|email| email.chars().take(255).collect()),
        })
    }
}

/// Public-key signatures only. `none` and the HMAC family are left out: with those, anyone who
/// holds a public key or the client secret could make a token.
#[derive(Clone, Copy)]
enum Algorithm {
    Rsa(&'static signature::RsaParameters),
    Ec {
        curve: &'static str,
        coordinate: usize,
        algorithm: &'static signature::EcdsaVerificationAlgorithm,
    },
    Ed25519,
}

impl Algorithm {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "RS256" => Self::Rsa(&signature::RSA_PKCS1_2048_8192_SHA256),
            "RS384" => Self::Rsa(&signature::RSA_PKCS1_2048_8192_SHA384),
            "RS512" => Self::Rsa(&signature::RSA_PKCS1_2048_8192_SHA512),
            "PS256" => Self::Rsa(&signature::RSA_PSS_2048_8192_SHA256),
            "PS384" => Self::Rsa(&signature::RSA_PSS_2048_8192_SHA384),
            "PS512" => Self::Rsa(&signature::RSA_PSS_2048_8192_SHA512),
            "ES256" => Self::Ec {
                curve: "P-256",
                coordinate: 32,
                algorithm: &signature::ECDSA_P256_SHA256_FIXED,
            },
            "ES384" => Self::Ec {
                curve: "P-384",
                coordinate: 48,
                algorithm: &signature::ECDSA_P384_SHA384_FIXED,
            },
            "EdDSA" => Self::Ed25519,
            _ => return None,
        })
    }

    fn verifies(self, key: &Key, message: &[u8], signature: &[u8]) -> bool {
        let bytes = |value: &Option<String>| {
            value
                .as_deref()
                .and_then(|value| URL_SAFE_NO_PAD.decode(value).ok())
                .unwrap_or_default()
        };

        match self {
            Self::Rsa(parameters) if key.kty == "RSA" => {
                let (n, e) = (bytes(&key.n), bytes(&key.e));
                // Some providers pad the modulus with a zero byte, which ring refuses...
                let n = &n[n.iter().take_while(|byte| **byte == 0).count()..];

                RsaPublicKeyComponents { n, e: &e }
                    .verify(parameters, message, signature)
                    .is_ok()
            }
            Self::Ec {
                curve,
                coordinate,
                algorithm,
            } if key.kty == "EC" && key.crv.as_deref() == Some(curve) => {
                let (x, y) = (bytes(&key.x), bytes(&key.y));
                let point = [&[4], x.as_slice(), y.as_slice()].concat();

                x.len() == coordinate
                    && y.len() == coordinate
                    && UnparsedPublicKey::new(algorithm, point)
                        .verify(message, signature)
                        .is_ok()
            }
            Self::Ed25519 if key.kty == "OKP" && key.crv.as_deref() == Some("Ed25519") => {
                UnparsedPublicKey::new(&signature::ED25519, bytes(&key.x))
                    .verify(message, signature)
                    .is_ok()
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::net::TcpListener;

    use super::{IpAddr, Reach, Url, fetch};

    /// Stands in for DNS: anyone can point a public name anywhere.
    fn reach(issuer: &str, on_local_network: bool) -> Reach {
        Reach {
            issuer: Url::parse(issuer).unwrap(),
            on_local_network,
            lookup: |host| {
                let found: &[&str] = match host.as_str() {
                    "public.test" => &["203.0.113.7", "2a00:1450::7"],
                    "loopback.test" => &["127.0.0.1", "::1", "::ffff:127.0.0.1", "0.0.0.0"],
                    "lan.test" => &["192.168.0.5", "fd00::5"],
                    "vpn.test" => &["10.88.0.2"],
                    "metadata.test" => &["169.254.169.254"],
                    "mixed.test" => &["203.0.113.7", "127.0.0.1", "10.0.0.1"],
                    "localhost" => &["127.0.0.1"],
                    "faraway.localhost" => &["203.0.113.7"],
                    _ => return Box::pin(async { Err(std::io::Error::other("no such name")) }),
                };
                let found = found.iter().map(|ip| ip.parse().unwrap()).collect();
                Box::pin(async move { Ok(found) })
            },
        }
    }

    /// What a request may connect to when the provider was saved with its names leading where they
    /// lead now.
    async fn admitted(issuer: &str, host: &str) -> Vec<String> {
        let on_local_network = reach(issuer, false).issuer_is_local().await.unwrap();
        let reach = reach(issuer, on_local_network);
        let found = (reach.lookup)(host.to_owned()).await.unwrap();
        let admitted = reach.admit(host, found).unwrap_or_default();

        admitted.iter().map(IpAddr::to_string).collect()
    }

    #[tokio::test]
    async fn a_public_issuer_reaches_public_addresses_only() {
        for host in ["loopback.test", "lan.test", "vpn.test", "metadata.test"] {
            assert!(admitted("https://public.test", host).await.is_empty(), "{host}");
        }
        assert_eq!(admitted("https://public.test", "public.test").await.len(), 2);
        assert_eq!(admitted("https://public.test", "mixed.test").await, ["203.0.113.7"]);

        for url in [
            "https://10.0.0.1/t",
            "https://127.0.0.1/t",
            "https://[fd00::1]/t",
            "https://[::ffff:10.0.0.1]/t",
        ] {
            assert!(reach("https://public.test", false).check(url).is_err(), "{url}");
        }
        assert!(
            reach("https://public.test", false)
                .check("https://203.0.113.7/t")
                .is_ok()
        );
        assert_eq!(reach("https://unknown.test", false).issuer_is_local().await, None);
    }

    /// Whoever runs the issuer's DNS may point it at a local network after it was saved.
    #[tokio::test]
    async fn an_issuer_that_moves_to_a_local_network_opens_nothing_there() {
        let moved = reach("https://lan.test", false);

        for url in ["https://vpn.test/t", "https://lan.test/t", "https://10.0.0.1/t"] {
            assert!(moved.look_up_and_check(url).await.is_err(), "{url}");
        }
        let why = moved.look_up_and_check("https://lan.test/t").await.unwrap_err();
        assert!(why.to_string().contains("save it again"), "{why}");
        assert!(moved.look_up_and_check("https://public.test/t").await.is_ok());
        assert!(moved.look_up_and_check("https://unknown.test/t").await.is_ok());
    }

    #[tokio::test]
    async fn an_issuer_on_a_local_network_reaches_those_but_not_the_hubs_own_machine() {
        for issuer in [
            "https://lan.test",
            "https://vpn.test",
            "https://192.168.0.5",
            "https://[fd00::5]",
        ] {
            assert_eq!(admitted(issuer, "lan.test").await.len(), 2, "{issuer}");
            assert_eq!(admitted(issuer, "vpn.test").await.len(), 1, "{issuer}");
            assert_eq!(admitted(issuer, "public.test").await.len(), 2, "{issuer}");
            assert!(admitted(issuer, "loopback.test").await.is_empty(), "{issuer}");
            assert!(reach(issuer, true).check("https://10.0.0.1/t").is_ok(), "{issuer}");
        }
        for host in ["metadata.test", "loopback.test"] {
            assert!(admitted("https://lan.test", host).await.is_empty(), "{host}");
            assert!(!admitted("http://localhost", host).await.is_empty(), "{host}");
        }
        assert!(
            admitted("http://faraway.localhost", "faraway.localhost")
                .await
                .is_empty()
        );
        // A name that leads to this machine doesn't make the issuer one of its own.
        assert!(admitted("https://loopback.test", "loopback.test").await.is_empty());
        assert!(admitted("https://loopback.test", "lan.test").await.is_empty());
    }

    /// Over real sockets, because only a real request looks names up.
    #[laravel::test(app = crate::testing::create)]
    async fn a_name_that_leads_to_the_hubs_own_machine_is_never_connected_to() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let url = format!("https://loopback.test:{port}/keys");
        let error = fetch::<serde_json::Value>(&url, &reach("https://public.test", false))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("the hub's own machine"), "{error}");
        let call = tokio::time::timeout(Duration::from_millis(300), listener.accept()).await;
        assert!(call.is_err(), "the hub connected");

        let url = format!("http://localhost:{port}/keys");
        let reach = reach(&url, false);
        tokio::select! {
            call = listener.accept() => drop(call.unwrap()),
            answer = fetch::<serde_json::Value>(&url, &reach) => panic!("{answer:?}"),
        }
    }
}
