//! Two home networks that can't reach each other, a machine with a proxy and a DNS server in each,
//! and WireGuard between the machines: what a device gets that only points at the DNS server of its
//! own network. The real Traefik and CoreDNS, from the files `proxy.sh` writes.
//!
//! Needs rootless Podman, the kernel's WireGuard and, once, the internet for the images:
//! `cargo test -p hub-ops --test local_names_podman -- --ignored --nocapture`. Each machine is a
//! container with addresses of its own, so nothing here touches this machine's network. Everything
//! is called `rizzy-probe-local-names-…` and removed again; `RIZZY_TEST_KEEP=1` leaves it.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use hub_ops::proxy::{Certificate, DNS_IMAGE, Dns, IMAGE, Protocol, Proxy, Relay, Route, SCRIPT, Scope, SignIn};

const PROBE: &str = "rizzy-probe-local-names";
const TOOLS: &str = "localhost/rizzy-probe-local-names-tools";
const TOOLS_FILE: &str =
    "FROM docker.io/library/alpine:3\nRUN apk add --no-cache bind-tools curl openssl socat wireguard-tools-wg\n";

/// The hub's machine at home and one in a cabin, with nothing but WireGuard between them.
const HOME: Machine = Machine {
    name: "home",
    lan: Ipv4Addr::new(192, 168, 151, 5),
    wan: Ipv4Addr::new(10, 99, 7, 5),
    wireguard: Ipv4Addr::new(10, 213, 7, 2),
};
const CABIN: Machine = Machine {
    name: "cabin",
    lan: Ipv4Addr::new(192, 168, 152, 5),
    wan: Ipv4Addr::new(10, 99, 7, 6),
    wireguard: Ipv4Addr::new(10, 213, 7, 3),
};

struct Machine {
    name: &'static str,
    lan: Ipv4Addr,
    wan: Ipv4Addr,
    wireguard: Ipv4Addr,
}

fn run(program: &str, args: &[&str], input: &str) -> (bool, String) {
    use std::io::Write;

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("{program}: {error}"));
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr);

    (output.status.success(), text)
}

fn podman(args: &[&str]) -> String {
    let (ok, output) = run("podman", args, "");
    assert!(ok, "podman {args:?}: {output}");
    output.trim().to_owned()
}

fn name(of: &str) -> String {
    format!("{PROBE}-{of}")
}

/// Runs a shell script in one of the containers and answers with what it printed, however it ended.
fn sh(container: &str, script: &str) -> String {
    run(
        "podman",
        &["exec", "--interactive", &name(container), "sh", "-c", script],
        "",
    )
    .1
    .trim()
    .to_owned()
}

struct Lab(PathBuf);

impl Lab {
    fn clean_up() {
        let filter = format!("name={PROBE}");
        // Those in another one's network first...
        for service in ["traefik", "coredns", "device"] {
            for machine in [HOME.name, CABIN.name] {
                run(
                    "podman",
                    &["rm", "--force", "--time", "0", &name(&format!("{machine}-{service}"))],
                    "",
                );
            }
        }
        for id in podman(&["ps", "-aq", "--filter", &filter]).lines() {
            podman(&["rm", "--force", "--time", "0", id]);
        }
        for network in podman(&["network", "ls", "-q", "--filter", &filter]).lines() {
            podman(&["network", "rm", "--force", network]);
        }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        if std::env::var_os("RIZZY_TEST_KEEP").is_none() {
            Self::clean_up();
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// The machines, the wire between them and a device in each home that knows only its own network
/// and that network's DNS server.
fn lab() -> Lab {
    Lab::clean_up();
    let folder = std::env::temp_dir().join(format!("{PROBE}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let lab = Lab(folder);

    let (ok, output) = run("podman", &["build", "--tag", TOOLS, "-"], TOOLS_FILE);
    assert!(ok, "{output}");
    let network = |of: &str, subnet: &str| {
        podman(&[
            "network",
            "create",
            "--internal",
            "--disable-dns",
            "--subnet",
            subnet,
            &name(of),
        ]);
    };
    network("wan", "10.99.7.0/24");
    for machine in [&HOME, &CABIN] {
        let [a, b, c, _] = machine.lan.octets();
        network(&format!("{}-lan", machine.name), &format!("{a}.{b}.{c}.0/24"));
        podman(&[
            "run",
            "--detach",
            "--init",
            "--name",
            &name(machine.name),
            "--cap-add",
            "NET_ADMIN",
            "--network",
            &format!("{}:ip={}", name(&format!("{}-lan", machine.name)), machine.lan),
            "--network",
            &format!("{}:ip={}", name("wan"), machine.wan),
            TOOLS,
            "sleep",
            "infinity",
        ]);
        podman(&[
            "run",
            "--detach",
            "--init",
            "--name",
            &name(&format!("{}-device", machine.name)),
            "--network",
            &name(&format!("{}-lan", machine.name)),
            "--dns",
            &machine.lan.to_string(),
            "--dns-search",
            ".",
            TOOLS,
            "sleep",
            "infinity",
        ]);
    }

    let key = |machine: &Machine| sh(machine.name, "umask 077; wg genkey > /root/key; wg pubkey < /root/key");
    let keys = [key(&HOME), key(&CABIN)];
    for (own, peer, peer_key) in [(&HOME, &CABIN, &keys[1]), (&CABIN, &HOME, &keys[0])] {
        let output = sh(
            own.name,
            &format!(
                "set -e; ip link add wg0 type wireguard
                wg set wg0 listen-port 51820 private-key /root/key peer '{peer_key}' endpoint {}:51820 allowed-ips {}/32
                ip addr add {}/24 dev wg0; ip link set wg0 up",
                peer.wan, peer.wireguard, own.wireguard
            ),
        );
        assert_eq!(output, "", "WireGuard on {}", own.name);
    }

    lab
}

/// A certificate for `names` that its own authority signed, as the hub makes them.
fn certificate(names: &[&str]) -> Certificate {
    let alternatives: Vec<String> = names.iter().map(|name| format!("DNS:{name}")).collect();
    let output = sh(
        HOME.name,
        &format!(
            "cd /root && openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 \
            -subj /CN=probe -addext 'subjectAltName={}' -keyout tls.key -out tls.crt 2> /dev/null; cat tls.crt; echo ===; cat tls.key",
            alternatives.join(",")
        ),
    );
    let (cert, key) = output.split_once("===\n").expect("openssl made one");

    Certificate {
        cert_pem: cert.to_owned(),
        key_pem: key.to_owned(),
    }
}

/// Writes what the hub sends to a server with the hub's own script and starts what the units would.
fn install(lab: &Lab, machine: &Machine, proxy: &Proxy) {
    let home = lab.0.join(machine.name);
    let stand_ins = lab.0.join("bin");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&stand_ins).unwrap();
    std::fs::write(stand_ins.join("systemctl"), "#!/bin/sh\nexit 0\n").unwrap();
    run("chmod", &["+x", &stand_ins.join("systemctl").to_string_lossy()], "");

    let environment = [
        format!("HOME={}", home.display()),
        format!(
            "PATH={}:{}",
            stand_ins.display(),
            std::env::var("PATH").unwrap_or_default()
        ),
    ];
    let arguments = proxy.script_arguments();
    let mut args: Vec<&str> = environment.iter().map(String::as_str).collect();
    args.extend(["sh", "-s", "--"]);
    args.extend(arguments.iter().map(String::as_str));
    let (ok, output) = run("env", &args, SCRIPT);
    assert!(ok, "{output}");

    let files = home.join(".local/share/rizzy-hub");
    std::fs::write(files.join("proxy/dynamic/certs.yml"), proxy.certificates_config()).unwrap();
    let files = files.display();
    let start = |service: &str, volumes: &[String], image: &str, command: &[&str]| {
        let own = name(&format!("{}-{service}", machine.name));
        run("podman", &["rm", "--force", "--time", "0", &own], "");
        let network = format!("container:{}", name(machine.name));
        let mut args = vec!["run", "--detach", "--name", &own, "--network", &network, "--user", "0"];
        for volume in volumes {
            args.extend(["--volume", volume]);
        }
        args.push(image);
        args.extend(command);
        podman(&args);
    };
    start(
        "traefik",
        &[
            format!("{files}/proxy/traefik.yml:/etc/traefik/traefik.yml:ro"),
            format!("{files}/proxy/dynamic:/etc/traefik/dynamic:ro"),
            format!("{files}/proxy/acme:/etc/traefik/acme"),
        ],
        IMAGE,
        &[],
    );
    start(
        "coredns",
        &[
            format!("{files}/dns/Corefile:/etc/coredns/Corefile:ro"),
            format!("{files}/dns/zone:/etc/coredns/zone:ro"),
        ],
        DNS_IMAGE,
        &["-conf", "/etc/coredns/Corefile"],
    );
}

/// What runs on a machine's WireGuard address: a web page, an outpost that sends everybody to sign
/// in, and something that isn't HTTP.
fn serve(machine: &Machine) {
    let address = machine.wireguard;
    let http = |port: u16, head: &str, body: &str| {
        let length = body.len();
        format!(
            "cat > /root/{port}.sh <<'E'
#!/bin/sh
while read -r line && [ \"${{#line}}\" -gt 1 ]; do :; done
printf 'HTTP/1.1 {head}\\r\\nContent-Length: {length}\\r\\nConnection: close\\r\\n\\r\\n{body}'
E
chmod +x /root/{port}.sh
socat TCP-LISTEN:{port},bind={address},fork,reuseaddr EXEC:/root/{port}.sh > /dev/null 2>&1 &\n"
        )
    };
    let script = http(8080, "200 OK", "the films themselves")
        + &http(9000, "302 Found\\r\\nLocation: http://auth.lan/sign-in", "")
        + &format!(
            "socat TCP-LISTEN:2600,bind={address},fork,reuseaddr SYSTEM:'echo the game itself' > /dev/null 2>&1 &\n"
        )
        + &format!("socat UDP-LISTEN:2601,bind={address},fork,reuseaddr SYSTEM:'echo the voices' > /dev/null 2>&1 &\n");
    sh(machine.name, &script);
}

fn route(id: u64, hostname: &str, protocol: Protocol, port: u16, public_port: u16) -> Route {
    Route {
        id,
        hostname: hostname.into(),
        protocol,
        scope: if hostname.ends_with(".internal") {
            Scope::Internal
        } else {
            Scope::Lan
        },
        upstream: HOME.wireguard.into(),
        port,
        public_port,
        hub_certificate: false,
        upstream_https: false,
        sign_in: None,
        middlewares: vec![],
        closed: false,
    }
}

fn proxy_of(machine: &Machine) -> Proxy {
    Proxy {
        wg_address: Some(machine.wireguard),
        lan_address: Some(machine.lan),
        ..Proxy::default()
    }
}

/// Everything here is served by the proxy at home.
const NAMES: [&str; 4] = ["films.lan", "photos.home", "play.lan", "talk.lan"];

fn proxy_at_home() -> Proxy {
    let mut photos = route(2, "photos.home", Protocol::Http, 8080, 443);
    photos.sign_in = Some(SignIn::Outpost(SocketAddrV4::new(HOME.wireguard, 9000)));
    let local = |address: Ipv4Addr| NAMES.map(|name| (address, name.to_owned())).to_vec();
    let mut wireguard = local(HOME.wireguard);
    wireguard.push((HOME.wireguard, "films.internal".into()));

    Proxy {
        routes: vec![
            route(1, "films.lan", Protocol::Http, 8080, 443),
            photos,
            route(3, "films.internal", Protocol::Http, 8080, 443),
            route(4, "play.lan", Protocol::Tcp, 2600, 25565),
            route(5, "talk.lan", Protocol::Udp, 2601, 9987),
        ],
        certificates: vec![certificate(&["films.lan", "photos.home", "films.internal"])],
        dns: Some(Dns {
            wireguard,
            lan: local(HOME.lan),
            upstreams: vec![],
        }),
        relayed_by: [CABIN.wireguard].into(),
        ..proxy_of(&HOME)
    }
}

/// It serves nothing itself: it passes on what the one at home serves.
fn proxy_in_the_cabin(at_home: &Proxy) -> Proxy {
    Proxy {
        dns: Some(Dns {
            wireguard: at_home.dns.clone().unwrap().wireguard,
            lan: NAMES.map(|name| (CABIN.lan, name.to_owned())).to_vec(),
            upstreams: vec![],
        }),
        relays: at_home
            .routes
            .iter()
            .filter(|route| route.scope == Scope::Lan)
            .map(|route| Relay {
                id: route.id,
                hostname: route.hostname.clone(),
                protocol: route.protocol,
                public_port: route.public_port,
                to: HOME.wireguard,
            })
            .collect(),
        ..proxy_of(&CABIN)
    }
}

fn trust(device: &str, certificate: &Certificate) {
    sh(
        device,
        &format!("cat > /root/ca.crt <<'E'\n{}\nE", certificate.cert_pem),
    );
}

/// Asks until the answer holds `wanted`: Traefik and CoreDNS take a moment to start.
async fn until(container: &str, script: &str, wanted: &str) {
    let mut last = String::new();
    for _ in 0..40 {
        last = sh(container, script);
        if last.contains(wanted) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    for service in ["traefik", "coredns"] {
        for machine in [HOME.name, CABIN.name] {
            let logs = run(
                "podman",
                &["logs", "--tail", "15", &name(&format!("{machine}-{service}"))],
                "",
            );
            println!("--- {machine} {service}\n{}", logs.1);
        }
    }
    panic!("{container}: {script}\nwanted: {wanted}\ngot: {last}");
}

const FILMS: &str = "curl -sS --max-time 5 --cacert /root/ca.crt https://films.lan/ 2>&1";
const PHOTOS: &str = "curl -sSi --max-time 5 --cacert /root/ca.crt https://photos.home/ 2>&1";
const PLAY: &str = "socat -u -T5 TCP:play.lan:25565,connect-timeout=5 - 2>&1";
const TALK: &str = "echo hello | socat -t2 -T3 - UDP:talk.lan:9987 2>&1";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs rootless Podman and the kernel's WireGuard"]
async fn local_names_lead_somewhere_on_both_networks() {
    let lab = lab();
    let at_home = proxy_at_home();
    let certificate = at_home.certificates[0].clone();
    serve(&HOME);
    install(&lab, &HOME, &at_home);
    install(&lab, &CABIN, &proxy_in_the_cabin(&at_home));
    for device in ["home-device", "cabin-device", CABIN.name] {
        trust(device, &certificate);
    }

    // At home the names lead to the address of the home network.
    until("home-device", "dig +short films.lan", "192.168.151.5").await;
    until("home-device", FILMS, "the films themselves").await;
    until("home-device", PLAY, "the game itself").await;
    until("home-device", TALK, "the voices").await;
    let photos = sh("home-device", PHOTOS);
    assert!(
        photos.starts_with("HTTP/2 302") && !photos.contains("films"),
        "{photos}"
    );

    // A machine in WireGuard gets the WireGuard address from either server, and all of it works.
    for asked in [HOME.wireguard, CABIN.wireguard] {
        until(CABIN.name, &format!("dig +short @{asked} films.lan"), "10.213.7.2").await;
        until(CABIN.name, &format!("dig +short @{asked} films.internal"), "10.213.7.2").await;
    }
    sh(
        CABIN.name,
        &format!("echo nameserver {} > /etc/resolv.conf", CABIN.wireguard),
    );
    for (ask, wanted) in [
        (FILMS, "the films themselves"),
        (PLAY, "the game itself"),
        (TALK, "the voices"),
        (PHOTOS, "/sign-in"),
    ] {
        until(CABIN.name, ask, wanted).await;
    }

    // Nobody at home hears of a WireGuard-only name, or gets through to it by knowing the address.
    let internal = sh("home-device", "dig films.internal");
    assert!(internal.contains("status: REFUSED"), "{internal}");
    let page = "curl -sSk --max-time 5 --resolve films.internal:443:192.168.151.5 https://films.internal/";
    assert_eq!(sh("home-device", page), "404 page not found");

    // The other home is out of reach from the cabin...
    let direct = sh("cabin-device", "curl -sS --max-time 3 -k https://192.168.151.5/ 2>&1");
    assert!(direct.starts_with("curl:"), "{direct}");

    // ...so the cabin's own server is what its names lead to, and it passes them on: the
    // certificate is the one from home, and so is whoever asks for the sign-in.
    until("cabin-device", "dig +short films.lan", "192.168.152.5").await;
    for (ask, wanted) in [
        (FILMS, "the films themselves"),
        (PLAY, "the game itself"),
        (TALK, "the voices"),
        (PHOTOS, "/sign-in"),
    ] {
        until("cabin-device", ask, wanted).await;
    }
    let photos = sh("cabin-device", PHOTOS);
    assert!(
        photos.starts_with("HTTP/2 302") && !photos.contains("films"),
        "{photos}"
    );

    // A device there is not taken for a machine inside WireGuard: a WireGuard-only name stays
    // shut, by its own name and behind one that is passed on.
    let internal = sh("cabin-device", "dig films.internal");
    assert!(internal.contains("status: REFUSED"), "{internal}");
    for page in [
        "curl -sSk --max-time 5 --resolve films.internal:443:192.168.152.5 https://films.internal/",
        "curl -sSk --max-time 5 -H 'Host: films.internal' https://films.lan/",
    ] {
        assert_eq!(sh("cabin-device", page), "404 page not found", "{page}");
    }
    let from_wireguard = "curl -sSk --max-time 5 -H 'Host: films.internal' https://films.lan/";
    assert_eq!(sh(CABIN.name, from_wireguard), "the films themselves");
}
