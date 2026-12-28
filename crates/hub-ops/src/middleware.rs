//! What a proxy does with a request before it passes it on: typed option sets, each turned into
//! one Traefik middleware. Traefik text is never taken from a person: a file Traefik can't read
//! freezes its whole configuration, sign-ins included.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::proxy::is_valid_hostname;

/// One rule with its options. The order of the variants is the order they act in.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Middleware {
    IpAllow {
        /// Addresses and networks, IPv4 or IPv6.
        sources: Vec<String>,
    },
    RateLimit {
        /// Requests per `period`.
        average: u32,
        burst: u32,
        /// In seconds.
        period: u32,
    },
    BasicAuth {
        users: Vec<Login>,
    },
    Redirect {
        to: RedirectTo,
        /// A hostname or a path, as `to` says.
        target: String,
        permanent: bool,
    },
    StripPrefix {
        paths: Vec<String>,
    },
    RequestHeaders {
        headers: Vec<Header>,
    },
    ResponseHeaders {
        headers: Vec<Header>,
    },
    SecurityHeaders,
    Compress,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Login {
    pub name: String,
    /// bcrypt; the password itself is kept nowhere.
    pub hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedirectTo {
    /// Every address of the name goes to the same path on another one.
    Host,
    /// The bare name goes to a path of its own.
    Path,
}

/// An empty value takes the header away.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub name: String,
    pub value: String,
}

/// Why an option can't be used, and which one, as a form names it: `users.0.name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flaw {
    pub field: String,
    pub reason: String,
}

const MOST_SOURCES: usize = 50;
const MOST_LOGINS: usize = 20;
const MOST_PATHS: usize = 10;
const MOST_HEADERS: usize = 20;
const LONGEST_VALUE: usize = 2000;

/// They decide how the connection itself is read, so changing one breaks the site.
const CONNECTION_HEADERS: [&str; 6] = [
    "connection",
    "content-length",
    "keep-alive",
    "te",
    "transfer-encoding",
    "upgrade",
];

/// What the app behind the proxy takes for the truth about who is asking.
const IDENTITY_HEADERS: [&str; 5] = ["authorization", "cookie", "forwarded", "host", "x-real-ip"];
const IDENTITY_PREFIXES: [&str; 2] = ["x-forwarded-", "x-authentik-"];

impl Middleware {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::IpAllow { .. } => "ip_allow",
            Self::RateLimit { .. } => "rate_limit",
            Self::BasicAuth { .. } => "basic_auth",
            Self::Redirect { .. } => "redirect",
            Self::StripPrefix { .. } => "strip_prefix",
            Self::RequestHeaders { .. } => "request_headers",
            Self::ResponseHeaders { .. } => "response_headers",
            Self::SecurityHeaders => "security-headers",
            Self::Compress => "compress",
        }
    }

    /// Whether it decides who gets in. Without it the site must stay closed.
    pub fn is_access(&self) -> bool {
        is_access(self.kind())
    }

    /// Whether what it holds may not stand in a process's arguments. A header for the app is often
    /// a key.
    pub(crate) fn is_secret(&self) -> bool {
        matches!(self, Self::BasicAuth { .. } | Self::RequestHeaders { .. })
    }

    /// Its place in the chain. The sign-in stands at `SIGN_IN_RANK`.
    pub(crate) fn rank(&self) -> u8 {
        match self {
            Self::IpAllow { .. } => 0,
            Self::RateLimit { .. } => 1,
            Self::BasicAuth { .. } => 3,
            Self::Redirect { .. } => 4,
            Self::StripPrefix { .. } => 5,
            Self::RequestHeaders { .. } => 6,
            Self::ResponseHeaders { .. } => 7,
            Self::SecurityHeaders => 8,
            Self::Compress => 9,
        }
    }

    /// What Traefik calls it, for `http.middlewares`.
    pub fn traefik(&self) -> Value {
        match self {
            Self::IpAllow { sources } => json!({ "ipAllowList": { "sourceRange": sources } }),
            Self::RateLimit { average, burst, period } => json!({
                "rateLimit": { "average": average, "burst": burst, "period": format!("{period}s") }
            }),
            Self::BasicAuth { users } => {
                let users: Vec<String> = users
                    .iter()
                    .map(|user| format!("{}:{}", user.name, user.hash))
                    .collect();
                // The app never sees the password that is only for the proxy.
                json!({ "basicAuth": { "users": users, "removeHeader": true } })
            }
            Self::Redirect { to, target, permanent } => {
                let (regex, replacement) = match to {
                    RedirectTo::Host => ("^https?://[^/]+/(.*)", format!("https://{target}/${{1}}")),
                    RedirectTo::Path => (r"^(https?://[^/?]+)/?(\?.*)?$", format!("${{1}}{target}${{2}}")),
                };
                json!({
                    "redirectRegex": { "regex": regex, "replacement": replacement, "permanent": permanent }
                })
            }
            Self::StripPrefix { paths } => json!({ "stripPrefix": { "prefixes": paths } }),
            Self::RequestHeaders { headers } => json!({ "headers": { "customRequestHeaders": map_of(headers) } }),
            Self::ResponseHeaders { headers } => json!({ "headers": { "customResponseHeaders": map_of(headers) } }),
            Self::SecurityHeaders => json!({
                "headers": {
                    "contentTypeNosniff": true,
                    "customFrameOptionsValue": "SAMEORIGIN",
                    "referrerPolicy": "strict-origin-when-cross-origin",
                }
            }),
            Self::Compress => json!({ "compress": {} }),
        }
    }

    /// Whether Traefik would take it and it does what it says. Asked of what a person typed, and
    /// again of what was stored before it goes to a proxy.
    pub fn check(&self) -> Result<(), Flaw> {
        match self {
            Self::IpAllow { sources } => {
                count("sources", sources.len(), MOST_SOURCES, "address")?;
                match sources.iter().find(|source| !is_network(source)) {
                    Some(wrong) => flaw(
                        "sources",
                        format!("{wrong} is no address. Use one like 192.168.1.20 or a network like 192.168.1.0/24."),
                    ),
                    None => Ok(()),
                }
            }
            Self::RateLimit { average, burst, period } => {
                let within = |field: &str, value: u32, most: u32| match value {
                    1.. if value <= most => Ok(()),
                    _ => flaw(field, format!("Use a number from 1 to {most}.")),
                };
                within("average", *average, 1_000_000)?;
                within("burst", *burst, 1_000_000)?;
                within("period", *period, 86_400)
            }
            Self::BasicAuth { users } => {
                count("users", users.len(), MOST_LOGINS, "user")?;
                for (at, user) in users.iter().enumerate() {
                    let field = format!("users.{at}.name");
                    let allowed = |c: char| !c.is_control() && c != ':';
                    if user.name.is_empty() || user.name.chars().count() > 60 || !user.name.chars().all(allowed) {
                        return flaw(&field, "Use a name of up to 60 characters without a colon.");
                    }
                    is_plain(&field, &user.name)?;
                    if users[..at].iter().any(|other| other.name == user.name) {
                        return flaw(&field, format!("{} is in the list twice.", user.name));
                    }
                    if !is_bcrypt(&user.hash) {
                        return flaw(&format!("users.{at}.password"), "Type a password.");
                    }
                }
                Ok(())
            }
            Self::Redirect { to, target, .. } => match to {
                RedirectTo::Host if !is_valid_hostname(target) => {
                    flaw("target", "Use a full hostname such as web.example.com.")
                }
                RedirectTo::Path if !is_path(target) => flaw("target", PATH_HELP),
                _ => Ok(()),
            },
            Self::StripPrefix { paths } => {
                count("paths", paths.len(), MOST_PATHS, "path")?;
                match paths.iter().any(|path| !is_path(path)) {
                    true => flaw("paths", PATH_HELP),
                    false => Ok(()),
                }
            }
            Self::RequestHeaders { headers } => check_headers(headers, |name| {
                if IDENTITY_HEADERS.contains(&name) || IDENTITY_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) {
                    Some("tells the app who is asking, so only the proxy sets it")
                } else {
                    None
                }
            }),
            Self::ResponseHeaders { headers } => check_headers(headers, |_| None),
            Self::SecurityHeaders | Self::Compress => Ok(()),
        }
    }
}

/// `Middleware::is_access` of a kind whose options can't be read any more.
pub fn is_access(kind: &str) -> bool {
    ["ip_allow", "basic_auth"].contains(&kind)
}

/// Between the rate limit, which spares Authentik a flood, and everything that changes the request.
pub(crate) const SIGN_IN_RANK: u8 = 2;

const PATH_HELP: &str = "A path starts with / and holds letters, digits and . _ ~ -, such as /admin.";

fn flaw(field: &str, reason: impl Into<String>) -> Result<(), Flaw> {
    Err(Flaw {
        field: field.to_owned(),
        reason: reason.into(),
    })
}

fn count(field: &str, found: usize, most: usize, noun: &str) -> Result<(), Flaw> {
    match found {
        0 => flaw(field, format!("Add at least one {noun}.")),
        _ if found > most => flaw(field, format!("At most {most} fit in one middleware.")),
        _ => Ok(()),
    }
}

fn is_network(source: &str) -> bool {
    let (address, bits) = match source.split_once('/') {
        Some((address, bits)) => (address, Some(bits)),
        None => (source, None),
    };
    let Ok(address) = address.parse::<IpAddr>() else {
        return false;
    };
    let most = if address.is_ipv4() { 32 } else { 128 };

    bits.is_none_or(|bits| {
        !bits.is_empty()
            && bits.chars().all(|c| c.is_ascii_digit())
            && bits.parse::<u8>().is_ok_and(|bits| bits <= most)
    })
}

fn is_bcrypt(hash: &str) -> bool {
    hash.len() == 60
        && hash.starts_with("$2")
        && hash
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '$' | '.' | '/'))
}

fn is_path(path: &str) -> bool {
    path.len() > 1
        && path.len() <= 200
        && path.starts_with('/')
        && !path.starts_with("//")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '~' | '-'))
}

/// Traefik runs its files through Go's templates first, where two braces begin a command.
fn is_plain(field: &str, text: &str) -> Result<(), Flaw> {
    if text.contains("{{") || text.contains("}}") {
        return flaw(
            field,
            "Two braces in a row mean something to the proxy. Leave them out.",
        );
    }

    Ok(())
}

fn check_headers(headers: &[Header], reserved: impl Fn(&str) -> Option<&'static str>) -> Result<(), Flaw> {
    count("headers", headers.len(), MOST_HEADERS, "header")?;
    // Many apps read X_Real_Ip and X-Real-Ip as one.
    let known_as = |header: &Header| header.name.to_ascii_lowercase().replace('_', "-");
    for (at, header) in headers.iter().enumerate() {
        let field = format!("headers.{at}.name");
        let is_token = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        if header.name.is_empty() || header.name.len() > 100 || !header.name.chars().all(is_token) {
            return flaw(&field, "Use letters, digits and dashes, such as X-Robots-Tag.");
        }
        let name = known_as(header);
        if CONNECTION_HEADERS.contains(&name.as_str()) {
            return flaw(&field, format!("{} belongs to the connection itself.", header.name));
        }
        if let Some(reason) = reserved(&name) {
            return flaw(&field, format!("{} {reason}.", header.name));
        }
        if headers[..at].iter().any(|other| known_as(other) == name) {
            return flaw(&field, format!("{} is in the list twice.", header.name));
        }
        let field = format!("headers.{at}.value");
        if header.value.len() > LONGEST_VALUE || header.value.chars().any(char::is_control) {
            return flaw(&field, format!("Use one line of up to {LONGEST_VALUE} characters."));
        }
        is_plain(&field, &header.value)?;
    }

    Ok(())
}

fn map_of(headers: &[Header]) -> Map<String, Value> {
    headers
        .iter()
        .map(|header| (header.name.clone(), json!(header.value)))
        .collect()
}

/// Without what may be a secret.
impl std::fmt::Debug for Middleware {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Middleware({})", self.kind())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(of: &[(&str, &str)]) -> Vec<Header> {
        of.iter()
            .map(|(name, value)| Header {
                name: (*name).into(),
                value: (*value).into(),
            })
            .collect()
    }

    fn flawed(middleware: &Middleware) -> String {
        middleware.check().expect_err("a flaw").field
    }

    #[test]
    fn each_kind_becomes_one_traefik_middleware() {
        let hash = format!("$2b$08${}", "a".repeat(53));
        let redirect = |to, target: &str| Middleware::Redirect {
            to,
            target: target.into(),
            permanent: true,
        };
        for (middleware, expected) in [
            (
                Middleware::IpAllow {
                    sources: vec!["192.168.1.0/24".into(), "fd00::5".into()],
                },
                json!({ "ipAllowList": { "sourceRange": ["192.168.1.0/24", "fd00::5"] } }),
            ),
            (
                Middleware::RateLimit {
                    average: 100,
                    burst: 50,
                    period: 60,
                },
                json!({ "rateLimit": { "average": 100, "burst": 50, "period": "60s" } }),
            ),
            (
                Middleware::BasicAuth {
                    users: vec![Login {
                        name: "egor".into(),
                        hash: hash.clone(),
                    }],
                },
                json!({ "basicAuth": { "users": [format!("egor:{hash}")], "removeHeader": true } }),
            ),
            (
                redirect(RedirectTo::Host, "new.example.com"),
                json!({ "redirectRegex": {
                    "regex": "^https?://[^/]+/(.*)", "replacement": "https://new.example.com/${1}", "permanent": true,
                } }),
            ),
            (
                redirect(RedirectTo::Path, "/admin/"),
                json!({ "redirectRegex": {
                    "regex": r"^(https?://[^/?]+)/?(\?.*)?$", "replacement": "${1}/admin/${2}", "permanent": true,
                } }),
            ),
            (
                Middleware::StripPrefix {
                    paths: vec!["/api".into()],
                },
                json!({ "stripPrefix": { "prefixes": ["/api"] } }),
            ),
            (
                Middleware::RequestHeaders {
                    headers: headers(&[("X-Api-Key", "k")]),
                },
                json!({ "headers": { "customRequestHeaders": { "X-Api-Key": "k" } } }),
            ),
            (
                Middleware::ResponseHeaders {
                    headers: headers(&[("Server", "")]),
                },
                json!({ "headers": { "customResponseHeaders": { "Server": "" } } }),
            ),
            (
                Middleware::SecurityHeaders,
                json!({ "headers": {
                    "contentTypeNosniff": true,
                    "customFrameOptionsValue": "SAMEORIGIN",
                    "referrerPolicy": "strict-origin-when-cross-origin",
                } }),
            ),
            (Middleware::Compress, json!({ "compress": {} })),
        ] {
            assert_eq!(middleware.check(), Ok(()), "{middleware:?}");
            assert_eq!(middleware.traefik(), expected);
            let stored = serde_json::to_string(&middleware).unwrap();
            assert!(serde_json::from_str::<Middleware>(&stored).unwrap() == middleware);
        }
    }

    #[test]
    fn what_the_app_believes_about_a_visitor_is_not_for_setting() {
        for name in [
            "Host",
            "authorization",
            "Cookie",
            "Connection",
            "Upgrade",
            "X-Forwarded-For",
            "X_Forwarded_Proto",
            "X-Real-Ip",
            "X-authentik-username",
            "x_authentik_groups",
        ] {
            let middleware = Middleware::RequestHeaders {
                headers: headers(&[("X-Fine", "1"), (name, "1")]),
            };
            assert_eq!(flawed(&middleware), "headers.1.name", "{name}");
        }
        assert_eq!(
            flawed(&Middleware::ResponseHeaders {
                headers: headers(&[("Transfer-Encoding", "chunked")]),
            }),
            "headers.0.name"
        );
    }

    #[test]
    fn what_could_break_the_proxys_files_is_refused() {
        for (value, field) in [
            ("{{ env `HOME` }}", "headers.0.value"),
            ("two\nlines", "headers.0.value"),
        ] {
            let of = headers(&[("X-A", value)]);
            assert_eq!(flawed(&Middleware::ResponseHeaders { headers: of }), field);
        }
        let twice = headers(&[("X-A", "1"), ("x-a", "2")]);
        assert_eq!(
            flawed(&Middleware::ResponseHeaders { headers: twice }),
            "headers.1.name"
        );

        for source in [
            "example.com",
            "10.0.0.0/33",
            "10.0.0.0/",
            "10.0.0/8",
            "fd00::/129",
            "10.0.0.1/+8",
        ] {
            let sources = vec!["10.0.0.1".into(), source.into()];
            assert_eq!(flawed(&Middleware::IpAllow { sources }), "sources", "{source}");
        }
        for path in ["admin", "/", "//evil.example", "/a b", "/$1"] {
            let paths = vec![path.into()];
            assert_eq!(flawed(&Middleware::StripPrefix { paths }), "paths", "{path}");
        }
        let login = |name: &str, hash: &str| Middleware::BasicAuth {
            users: vec![Login {
                name: name.into(),
                hash: hash.into(),
            }],
        };
        assert_eq!(flawed(&login("a:b", "")), "users.0.name");
        assert_eq!(flawed(&login("egor", "plain")), "users.0.password");
    }

    #[test]
    fn an_empty_access_rule_is_no_rule() {
        assert_eq!(flawed(&Middleware::IpAllow { sources: vec![] }), "sources");
        assert_eq!(flawed(&Middleware::BasicAuth { users: vec![] }), "users");
    }
}
