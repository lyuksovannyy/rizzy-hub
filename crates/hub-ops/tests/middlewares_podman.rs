//! Every middleware as the real Traefik acts on it, from the files the hub writes.
//!
//! Needs rootless Podman and, once, the internet for the images:
//! `cargo test -p hub-ops --test middlewares_podman -- --ignored --nocapture`. Everything runs in a
//! container without a network, is called `rizzy-probe-middlewares-…` and is removed again.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use hub_ops::proxy::{
    Certificate, Header, IMAGE, Login, Middleware, Protocol, Proxy, RedirectTo, Route, Scope, SignIn,
};

const MACHINE: &str = "rizzy-probe-middlewares-machine";
const TRAEFIK: &str = "rizzy-probe-middlewares-traefik";
const TOOLS: &str = "localhost/rizzy-probe-middlewares-tools";
const TOOLS_FILE: &str = "FROM docker.io/library/alpine:3\nRUN apk add --no-cache curl openssl socat\n";

/// bcrypt of "correct-horse", as the hub makes it.
const HASH: &str = "$2b$08$abcdefghijklmnopqrstuupNPsOJj2V9zMv30ICIuV27FmVJLrvdu";

fn run(args: &[&str], input: &str) -> (bool, String) {
    use std::io::Write;

    let mut child = Command::new("podman")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("podman");
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr);

    (output.status.success(), text)
}

fn podman(args: &[&str]) {
    let (ok, output) = run(args, "");
    assert!(ok, "podman {args:?}: {output}");
}

fn sh(script: &str) -> String {
    run(&["exec", MACHINE, "sh", "-c", script], "").1
}

struct Lab(PathBuf);

impl Drop for Lab {
    fn drop(&mut self) {
        for name in [TRAEFIK, MACHINE] {
            run(&["rm", "--force", "--time", "0", name], "");
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An app on 8080 that answers with the request it got, and an outpost on 9000 that sends everybody
/// to sign in.
const SERVERS: &str = r#"
cat > /root/app.sh <<'E'
#!/bin/sh
head=
while read -r line && [ "${#line}" -gt 1 ]; do head="$head$line
"; done
body="the app itself
$head$(head -c 3000 /dev/zero | tr '\0' x)"
printf 'HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nServer: nobody\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s' "${#body}" "$body"
E
cat > /root/outpost.sh <<'E'
#!/bin/sh
while read -r line && [ "${#line}" -gt 1 ]; do :; done
printf 'HTTP/1.1 302 Found\r\nLocation: https://auth.example.com/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n'
E
chmod +x /root/*.sh
socat TCP-LISTEN:8080,fork,reuseaddr EXEC:/root/app.sh > /dev/null 2>&1 &
socat TCP-LISTEN:9000,fork,reuseaddr EXEC:/root/outpost.sh > /dev/null 2>&1 &
"#;

fn route(id: u64, hostname: &str, middlewares: Vec<Middleware>) -> Route {
    Route {
        id,
        hostname: format!("{hostname}.example.com"),
        protocol: Protocol::Http,
        scope: Scope::Public,
        upstream: Ipv4Addr::LOCALHOST.into(),
        port: 8080,
        public_port: 443,
        hub_certificate: true,
        upstream_https: false,
        sign_in: None,
        middlewares: middlewares
            .into_iter()
            .enumerate()
            .map(|(at, middleware)| (format!("{id}{at}"), middleware))
            .collect(),
        closed: false,
    }
}

fn header(name: &str, value: &str) -> Vec<Header> {
    vec![Header {
        name: name.into(),
        value: value.into(),
    }]
}

fn allow(source: &str) -> Middleware {
    Middleware::IpAllow {
        sources: vec![source.into()],
    }
}

fn login() -> Middleware {
    Middleware::BasicAuth {
        users: vec![Login {
            name: "egor".into(),
            hash: HASH.into(),
        }],
    }
}

fn redirect(to: RedirectTo, target: &str) -> Middleware {
    Middleware::Redirect {
        to,
        target: target.into(),
        permanent: false,
    }
}

fn routes() -> Vec<Route> {
    let mut lost = route(9, "lost", vec![]);
    lost.closed = true;
    let outpost = Some(SignIn::Outpost(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 9000)));
    let mut guarded = route(10, "guarded", vec![Middleware::Compress, allow("127.0.0.0/8")]);
    guarded.sign_in = outpost;
    let mut shut = route(11, "shut", vec![allow("10.9.9.9")]);
    shut.sign_in = outpost;

    vec![
        route(1, "allowed", vec![allow("127.0.0.0/8")]),
        route(2, "refused", vec![allow("10.9.9.0/24")]),
        route(3, "password", vec![login()]),
        route(
            4,
            "limited",
            vec![Middleware::RateLimit {
                average: 1,
                burst: 2,
                period: 60,
            }],
        ),
        route(5, "moved", vec![redirect(RedirectTo::Host, "new.example.com")]),
        route(6, "front", vec![redirect(RedirectTo::Path, "/admin/")]),
        route(
            7,
            "stripped",
            vec![
                Middleware::StripPrefix {
                    paths: vec!["/api".into()],
                },
                Middleware::RequestHeaders {
                    headers: header("X-Api-Key", "for the app"),
                },
            ],
        ),
        route(
            8,
            "dressed",
            vec![
                Middleware::SecurityHeaders,
                Middleware::ResponseHeaders {
                    headers: [header("Server", ""), header("X-Frame-Options", "DENY")].concat(),
                },
                Middleware::Compress,
            ],
        ),
        lost,
        guarded,
        shut,
    ]
}

fn install(lab: &Lab, proxy: &Proxy) {
    let dynamic = lab.0.join("dynamic");
    std::fs::create_dir_all(&dynamic).unwrap();
    std::fs::create_dir_all(lab.0.join("acme")).unwrap();
    for (file, text) in [
        ("traefik.yml", proxy.static_config()),
        ("dynamic/certs.yml", proxy.certificates_config()),
        ("dynamic/secrets.yml", proxy.secrets_config()),
        ("dynamic/routes.yml", proxy.dynamic_config()),
    ] {
        std::fs::write(lab.0.join(file), text).unwrap();
    }
    let folder = lab.0.display();
    podman(&[
        "run",
        "--detach",
        "--name",
        TRAEFIK,
        "--network",
        &format!("container:{MACHINE}"),
        "--volume",
        &format!("{folder}/traefik.yml:/etc/traefik/traefik.yml:ro"),
        "--volume",
        &format!("{folder}/dynamic:/etc/traefik/dynamic:ro"),
        "--volume",
        &format!("{folder}/acme:/etc/traefik/acme"),
        IMAGE,
    ]);
}

/// The head and the body of what a browser on the machine gets.
fn get(hostname: &str, path: &str, more: &str) -> String {
    sh(&format!(
        "curl -sSik --max-time 5 --resolve '*:443:127.0.0.1' {more} 'https://{hostname}.example.com{path}' 2>&1"
    ))
}

async fn until_served() {
    for _ in 0..40 {
        if get("allowed", "/", "").contains("the app itself") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("{}\n{}", get("allowed", "/", ""), run(&["logs", TRAEFIK], "").1);
}

#[tokio::test]
#[ignore = "needs rootless Podman"]
async fn traefik_does_what_each_middleware_says() {
    let folder = std::env::temp_dir().join(format!("rizzy-probe-middlewares-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let lab = Lab(folder);
    for name in [TRAEFIK, MACHINE] {
        run(&["rm", "--force", "--time", "0", name], "");
    }
    let (ok, output) = run(&["build", "--tag", TOOLS, "-"], TOOLS_FILE);
    assert!(ok, "{output}");
    podman(&[
        "run",
        "--detach",
        "--init",
        "--name",
        MACHINE,
        "--network",
        "none",
        TOOLS,
        "sleep",
        "infinity",
    ]);
    sh(SERVERS);
    let pem = sh(
        "cd /root && openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 \
        -subj /CN=probe -addext 'subjectAltName=DNS:*.example.com' -keyout tls.key -out tls.crt 2> /dev/null
        cat tls.crt; echo ===; cat tls.key",
    );
    let (cert_pem, key_pem) = pem.split_once("===\n").expect("openssl made one");
    let proxy = Proxy {
        routes: routes(),
        certificates: vec![Certificate {
            cert_pem: cert_pem.into(),
            key_pem: key_pem.into(),
        }],
        ..Proxy::default()
    };
    assert!(!proxy.script_arguments().concat().contains(HASH));
    install(&lab, &proxy);
    until_served().await;

    let is = |answer: &str, status: &str| {
        assert!(
            answer.starts_with(&format!("HTTP/2 {status}")),
            "wanted {status}: {answer}"
        );
        assert_eq!(answer.contains("the app itself"), status == "200", "{answer}");
    };
    is(&get("refused", "/", ""), "403");

    is(&get("password", "/", ""), "401");
    is(&get("password", "/", "--user egor:wrong"), "401");
    let answer = get("password", "/", "--user egor:correct-horse");
    is(&answer, "200");
    assert!(!answer.contains("Authorization"), "{answer}");

    let statuses: Vec<bool> = (0..6)
        .map(|_| get("limited", "/", "").starts_with("HTTP/2 429"))
        .collect();
    assert!(!statuses[0] && statuses[5], "{statuses:?}");

    let answer = get("moved", "/a/b?c=1", "");
    is(&answer, "302");
    assert!(answer.contains("location: https://new.example.com/a/b?c=1"), "{answer}");
    let answer = get("front", "/?c=1", "");
    is(&answer, "302");
    assert!(
        answer.contains("location: https://front.example.com/admin/?c=1"),
        "{answer}"
    );
    is(&get("front", "/admin/", ""), "200");

    let answer = get("stripped", "/api/v1", "-H 'X-Api-Key: mine'");
    is(&answer, "200");
    assert!(answer.contains("GET /v1 HTTP/1.1"), "{answer}");
    assert!(
        answer.contains("X-Api-Key: for the app") && !answer.contains("mine"),
        "{answer}"
    );

    let answer = get("dressed", "/", "");
    is(&answer, "200");
    assert!(answer.contains("x-content-type-options: nosniff"), "{answer}");
    assert!(!answer.contains("server: nobody"), "{answer}");
    assert!(
        answer.contains("x-frame-options: DENY"),
        "a person's own header wins: {answer}"
    );
    let packed = get("dressed", "/", "--compressed");
    assert!(packed.contains("content-encoding: "), "{packed}");

    is(&get("lost", "/", ""), "503");
    is(&get("guarded", "/", ""), "302");
    is(&get("guarded", "/outpost.goauthentik.io/start", ""), "302");
    is(&get("shut", "/", ""), "403");
    is(&get("shut", "/outpost.goauthentik.io/start", ""), "403");

    let logs = run(&["logs", TRAEFIK], "").1;
    assert!(!logs.contains(" ERR "), "{logs}");
}
