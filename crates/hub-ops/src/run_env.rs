//! Hands a container's environment to `podman run` or `docker run` without putting it in the
//! arguments, which every user of the machine can read in the process list. Both engines take
//! an `--env-file`, and reading that from stdin leaves no file behind when a run is cut off.
//!
//! In such a file a value is taken as it is, quotes included, up to the end of the line. A
//! value of several lines can't be written there, so it goes through the environment of the
//! engine's own process, which only the same user can read.

/// Longer lines than this may be cut off: both engines read them with a 64 KiB limit.
const MAX_LINE: usize = 32 * 1024;

/// One `run` command with everything secret taken out of its arguments.
pub(crate) struct Run {
    pub args: Vec<String>,
    /// The `--env-file` the engine reads from stdin.
    pub file: String,
    /// Variables for the environment of the engine's process.
    pub exports: Vec<(String, String)>,
}

/// `args` starts with `run`.
pub(crate) fn prepare(args: &[String], env: &[(String, String)]) -> Run {
    let mut run = Run {
        args: vec!["run".into(), "--env-file".into(), "/dev/stdin".into()],
        file: String::new(),
        exports: Vec::new(),
    };

    for (at, (key, value)) in env.iter().enumerate() {
        // Only the last value of a variable counts, whichever way each would go.
        if env[at + 1..].iter().any(|(later, _)| later == key) {
            continue;
        }
        if fits_a_file(key, value) {
            run.file.push_str(&format!("{key}={value}\n"));
        } else if can_be_exported(key) {
            run.args.extend(["--env".into(), key.clone()]);
            run.exports.push((key.clone(), value.clone()));
        } else {
            run.args.extend(["--env".into(), format!("{key}={value}")]);
        }
    }
    run.args.extend(args.iter().skip(1).cloned());

    run
}

fn fits_a_file(key: &str, value: &str) -> bool {
    !key.is_empty()
        && !key.starts_with('#')
        && !key.contains(|c: char| c.is_whitespace() || c == '=')
        && !value.contains(['\n', '\r', '\0'])
        && key.len() + value.len() < MAX_LINE
}

/// Names a shell can export and neither the shell nor the engine looks at itself: a container's
/// `HOME` or `DOCKER_HOST` must not change what the engine does.
fn can_be_exported(key: &str) -> bool {
    const NAMES: [&str; 17] = [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "TMPDIR",
        "PWD",
        "OLDPWD",
        "IFS",
        "ENV",
        "LANG",
        "TERM",
        "UID",
        "EUID",
        "PPID",
        "SHELLOPTS",
        "NOTIFY_SOCKET",
    ];
    const PREFIXES: [&str; 17] = [
        "rizzy_",
        "BASH",
        "LD_",
        "LC_",
        "DOCKER_",
        "CONTAINER",
        "PODMAN_",
        "BUILDAH_",
        "STORAGE_",
        "REGISTRY_",
        "XDG_",
        "DBUS_",
        "SSH_",
        "SSL_",
        "LISTEN_",
        "GO",
        "PS",
    ];
    let mut chars = key.chars();

    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !NAMES.contains(&key)
        && !PREFIXES.iter().any(|prefix| key.starts_with(prefix))
        && !key.to_ascii_lowercase().ends_with("_proxy")
}

/// Runs an engine on a server, reached over SSH. The arguments are the engine and what `Run`
/// has for it; stdin is what `remote_input` makes. sshd may hand over a socket, which can't be
/// opened as /dev/stdin, so `cat` turns it into a pipe.
pub(crate) const REMOTE_SCRIPT: &str = r#"while IFS= read -r rizzy_line && [ -n "$rizzy_line" ]; do
    rizzy_value=$(printf '%bx' "${rizzy_line#*=}")
    export "${rizzy_line%%=*}=${rizzy_value%x}"
done
cat | "$@""#;

/// The exported variables, one escaped line each, an empty line, then the file.
pub(crate) fn remote_input(run: &Run) -> String {
    let exports: String = run
        .exports
        .iter()
        .map(|(key, value)| {
            let value = value.replace('\\', r"\\").replace('\n', r"\n").replace('\r', r"\r");
            format!("{key}={value}\n")
        })
        .collect();

    format!("{exports}\n{}", run.file)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use super::*;

    fn pairs(env: &[(&str, &str)]) -> Vec<(String, String)> {
        env.iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn secrets_stay_out_of_the_arguments() {
        let env = pairs(&[
            ("PASSWORD", "old"),
            ("PASSWORD", " \"quoted\" $x \\n #1 "),
            ("discovery.type", "single-node"),
            ("KEY_PEM", "-----BEGIN\nabc\n"),
            ("PATH", "/bin\n/sbin"),
        ]);
        let run = prepare(&["run".into(), "--detach".into(), "nginx".into()], &env);

        assert_eq!(
            run.file,
            "PASSWORD= \"quoted\" $x \\n #1 \ndiscovery.type=single-node\n"
        );
        assert_eq!(run.exports, pairs(&[("KEY_PEM", "-----BEGIN\nabc\n")]));
        assert_eq!(
            run.args,
            [
                "run",
                "--env-file",
                "/dev/stdin",
                "--env",
                "KEY_PEM",
                "--env",
                "PATH=/bin\n/sbin",
                "--detach",
                "nginx"
            ]
        );
    }

    #[test]
    fn a_containers_variables_never_steer_the_engine() {
        for key in [
            "PATH",
            "DOCKER_HOST",
            "CONTAINERS_CONF",
            "https_proxy",
            "LD_PRELOAD",
            "a.b",
            "1A",
            "",
        ] {
            assert!(!can_be_exported(key), "{key}");
        }
        assert!(can_be_exported("TLS_KEY") && can_be_exported("_x1"));
    }

    #[test]
    fn a_server_gets_every_value_as_it_is() {
        let tricky = "line 1\n\n$(id) `id` \"it's\" \\n \\\\ %s\ttab\r\n\n";
        let run = prepare(
            &["run".into()],
            &pairs(&[("A_KEY", tricky), ("B_KEY", "x\ny"), ("PLAIN", "p")]),
        );

        let mut shell = Command::new("sh")
            .args([
                "-c",
                REMOTE_SCRIPT,
                "sh",
                "sh",
                "-c",
                r#"printf '%s|%s|' "$A_KEY" "$B_KEY"; cat /dev/stdin"#,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        shell
            .stdin
            .take()
            .unwrap()
            .write_all(remote_input(&run).as_bytes())
            .unwrap();
        let output = shell.wait_with_output().unwrap();

        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{tricky}|x\ny|PLAIN=p\n")
        );
    }
}
