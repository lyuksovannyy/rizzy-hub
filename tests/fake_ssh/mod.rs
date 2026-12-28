//! A stand-in for `ssh` that keeps what each server was told. It is found through PATH, so a
//! test file that uses it runs nothing else over SSH.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

/// `<host>.routes` is the last proxy configuration a server took, `<host>.took` has every one, `<host>.commands` every other
/// command it ran, `<host>.inspect` what its engine knows about any container but a deploy's new ones, and `<host>.ps` the
/// containers it lists besides the new ones of a deploy, whose names are in `<host>.made`.
/// `<host>.listens` has the sockets of its programs. A server with
/// `<host>.fails` refuses every command that contains a line of it, one with
/// `<host>.down` can't be reached, and one with `<host>.refuses` takes no proxy configuration. While `<host>.stall` exists, the first proxy push waits right
/// before writing its routes, and says so with `<host>.stalled`. `<host>.hasty` lists the containers
/// that went less than two seconds after new routes, which Traefik may not serve by then. The volumes of one with
/// `<host>.kept-old` hold what a restore could not delete.
const SSH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
for command; do case "$command" in podman@*) host=${command#podman@} ;; esac; done
[ -e "$dir/$host.down" ] && { echo "ssh: connect to host $host port 22: No route to host" >&2; exit 255; }
input=$(cat)
[ -e "$dir/$host.fails" ] && printf '%s' "$command" | grep -qFf "$dir/$host.fails" && { echo "refused by the test" >&2; exit 125; }
case "$input" in *"ss -Hlntup"*) cat "$dir/$host.listens" 2> /dev/null; exit 0 ;; esac
case "$command" in
    *traefik:v*) ;;
    *) printf '%s\n' "$command" >> "$dir/$host.commands"
        case "$command" in
            *"'podman' 'create'"*"'--name' 'next."*)
                name=${command#*"'--name' '"}
                echo "${name%%\'*}" >> "$dir/$host.made" ;;
            *"'rename' 'next."* | *"'rm' '--force' '--volumes' 'next."*)
                name=next.${command#*"'next."}
                sed -i "/^${name%%\'*}\$/d" "$dir/$host.made" 2> /dev/null ;;
        esac
        case "$command" in
            *"'inspect' '--type' 'container' 'next."*)
                # What a deploy has just made, under its name for an ID.
                printf '['
                separator=
                for word in ${command#*"'container' "}; do
                    word=${word#\'}
                    word=${word%\'}
                    case "$word" in next.*) ;; *) continue ;; esac
                    printf '%s{"Id":"%s","Name":"%s"}' "$separator" "$word" "$word"
                    separator=,
                done
                echo ']' ;;
            *"'podman' 'version'"*) echo 5.4.2 ;;
            *"'volume' 'inspect'"*)
                name=${command%\'*}
                printf '[{"Name":"%s","Driver":"local","Labels":{}}]\n' "${name##*\'}" ;;
            *"echo holds"*) [ ! -e "$dir/$host.kept-old" ] || echo holds ;;
            *"df --output"*) echo 1000000000000 ;;
            *"'inspect'"*) cat "$dir/$host.inspect" 2> /dev/null ;;
            *"'podman' 'rm'"*|*"'podman' 'stop'"*)
                [ -n "$(find "$dir/$host.routes" -newermt '2 seconds ago' 2> /dev/null)" ] && printf '%s\n' "$command" >> "$dir/$host.hasty" ;;
            *"'podman' 'ps'"*)
                listed=$(cat "$dir/$host.ps" 2> /dev/null || echo '[]')
                stack=${command#*"label=rizzy.stack="}
                stack=${stack%%\'*}
                for name in $(cat "$dir/$host.made" 2> /dev/null); do
                    case "$name" in "next.$stack-"*) ;; *) continue ;; esac
                    [ "$listed" = '[]' ] && listed='[' || listed="${listed%]},"
                    listed="$listed{\"Id\":\"$name\",\"Names\":[\"$name\"],\"Image\":\"i\",\"State\":\"running\"}]"
                done
                echo "$listed" ;;
        esac
        exit 0 ;;
esac
[ -e "$dir/$host.refuses" ] && { echo "the proxy refuses it" >&2; exit 1; }
if [ -e "$dir/$host.stall" ] && [ ! -e "$dir/$host.stalled" ]; then
    : > "$dir/$host.stalled"
    while [ -e "$dir/$host.stall" ]; do sleep 0.05; done
fi
mkdir -p "$dir/$host.took"
printf '%s' "$command" > "$dir/$host.took/$(date +%s%N)"
printf '%s' "$command" > "$dir/$host.routes"
"#;

static DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("rizzy-fake-ssh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ssh"), SSH).unwrap();
    std::fs::set_permissions(dir.join("ssh"), PermissionsExt::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: every test of a file comes through this before it does anything else.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", dir.display())) };
    dir
});

/// One server as the stand-in plays it. Tests share the folder, so each uses hosts of its own.
#[derive(Clone)]
pub struct FakeServer {
    pub host: String,
}

impl FakeServer {
    pub fn new(host: &str) -> Self {
        LazyLock::force(&DIR);
        Self { host: host.to_owned() }
    }

    fn file(&self, kind: &str) -> PathBuf {
        DIR.join(format!("{}.{kind}", self.host))
    }

    fn read(&self, kind: &str) -> String {
        std::fs::read_to_string(self.file(kind)).unwrap_or_default()
    }

    /// What its proxy serves: the last routes it took, empty before the first.
    pub fn routes(&self) -> String {
        self.read("routes")
    }

    /// Every configuration its proxy ever took, in order.
    pub fn took(&self) -> Vec<String> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.file("took"))
            .into_iter()
            .flatten()
            .map(|file| file.unwrap().path())
            .collect();
        files.sort();

        files
            .iter()
            .map(|file| std::fs::read_to_string(file).unwrap())
            .collect()
    }

    /// Lists a container as running from now on, and no other.
    pub fn runs(&self, name: &str, image: &str) {
        let listed = format!(r#"[{{ "Id": "1", "Names": ["{name}"], "Image": "{image}", "State": "running" }}]"#);
        std::fs::write(self.file("ps"), listed).unwrap();
    }

    /// The sockets programs of others have open, as `ss -Hlntup` prints them.
    pub fn listens(&self, sockets: &str) {
        std::fs::write(self.file("listens"), sockets).unwrap();
    }

    pub fn commands(&self) -> String {
        self.read("commands")
    }

    pub fn hasty(&self) -> String {
        self.read("hasty")
    }

    /// Refuses every command that contains this from now on.
    pub fn fails_at(&self, part: &str) {
        std::fs::write(self.file("fails"), part).unwrap();
    }

    pub fn keeps_old_files(&self) {
        std::fs::write(self.file("kept-old"), "").unwrap();
    }

    pub fn goes_down(&self) {
        std::fs::write(self.file("down"), "").unwrap();
    }

    pub fn comes_back(&self) {
        std::fs::remove_file(self.file("down")).unwrap();
    }

    /// Everything on it works but its proxy, until `takes_routes`.
    pub fn refuses_routes(&self) {
        std::fs::write(self.file("refuses"), "").unwrap();
    }

    pub fn takes_routes(&self) {
        std::fs::remove_file(self.file("refuses")).unwrap();
    }

    pub fn has_container(&self, inspected: &serde_json::Value) {
        std::fs::write(self.file("inspect"), serde_json::json!([inspected]).to_string()).unwrap();
    }

    pub fn stall(&self) {
        std::fs::write(self.file("stall"), "").unwrap();
    }

    pub fn go_on(&self) {
        let _ = std::fs::remove_file(self.file("stall"));
    }

    pub async fn stalled(&self) {
        for _ in 0..200 {
            if self.file("stalled").exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{} never stalled", self.host);
    }
}
