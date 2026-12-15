//! The coding agents T3 Code drives, as the hub installs them inside every instance. The
//! choice lives in each instance's `T3_HARNESSES`; before a deploy the hub turns it into what
//! the container's start command reads: npm packages, installer scripts, and the T3 Code
//! provider instances to switch on (and the other known ones to switch off).

use std::collections::BTreeMap;

use serde_json::{Value, json};

pub enum Install {
    /// Global npm packages.
    Npm(&'static [&'static str]),
    /// A vendor script piped to bash, run when `binary` isn't on the PATH yet.
    Script { binary: &'static str, url: &'static str },
    /// T3 Code installs it itself from its Providers page.
    ByT3,
}

pub struct Harness {
    pub key: &'static str,
    pub name: &'static str,
    /// T3 Code's provider instance id for it.
    pub instance: &'static str,
    /// T3 Code's driver kind.
    pub driver: &'static str,
    pub install: Install,
    /// A binary path for T3 Code when the driver's default command isn't it.
    pub binary_path: Option<&'static str>,
}

pub const ALL: &[Harness] = &[
    Harness {
        key: "claude",
        name: "Claude Code",
        instance: "claudeAgent",
        driver: "claudeAgent",
        install: Install::Npm(&["@anthropic-ai/claude-code"]),
        binary_path: None,
    },
    Harness {
        key: "codex",
        name: "Codex",
        instance: "codex",
        driver: "codex",
        install: Install::Npm(&["@openai/codex"]),
        binary_path: None,
    },
    Harness {
        key: "opencode",
        name: "OpenCode",
        instance: "opencode",
        driver: "opencode",
        install: Install::Npm(&["opencode-ai"]),
        binary_path: None,
    },
    Harness {
        key: "pi",
        name: "Pi",
        instance: "pi",
        driver: "pi",
        install: Install::Npm(&["@earendil-works/pi-coding-agent"]),
        binary_path: None,
    },
    // A Pi fork that runs on Bun; T3 Code drives it through its Pi driver.
    Harness {
        key: "oh-my-pi",
        name: "Oh My Pi",
        instance: "oh-my-pi",
        driver: "pi",
        install: Install::Npm(&["bun", "@oh-my-pi/pi-coding-agent"]),
        binary_path: Some("omp"),
    },
    Harness {
        key: "kiro",
        name: "Kiro",
        instance: "kiro",
        driver: "kiro",
        install: Install::Script {
            binary: "kiro-cli",
            url: "https://cli.kiro.dev/install",
        },
        binary_path: None,
    },
    Harness {
        key: "antigravity",
        name: "Antigravity",
        instance: "antigravity",
        driver: "antigravity",
        install: Install::ByT3,
        binary_path: None,
    },
];

pub const VARIABLE: &str = "T3_HARNESSES";

/// What an instance gets when nothing was chosen, as before the choice existed.
pub const DEFAULT: &[&str] = &["claude", "codex"];

pub fn find(key: &str) -> Option<&'static Harness> {
    ALL.iter().find(|harness| harness.key == key)
}

/// The known keys in `value`, in the catalog's order, each once.
pub fn parse(value: &str) -> Vec<&'static str> {
    let wanted: Vec<&str> = value.split([' ', ',']).filter(|key| !key.is_empty()).collect();
    ALL.iter()
        .filter(|harness| wanted.contains(&harness.key))
        .map(|harness| harness.key)
        .collect()
}

/// The variables the start command reads, for the harnesses `chosen`.
pub fn variables(chosen: &[&str]) -> BTreeMap<&'static str, String> {
    let selected = |harness: &Harness| chosen.contains(&harness.key);

    let npm: Vec<&str> = ALL
        .iter()
        .filter(|h| selected(h))
        .flat_map(|harness| match harness.install {
            Install::Npm(packages) => packages,
            _ => &[],
        })
        .copied()
        .collect();
    let scripts: Vec<String> = ALL
        .iter()
        .filter(|h| selected(h))
        .filter_map(|harness| match harness.install {
            Install::Script { binary, url } => Some(format!("{binary}={url}")),
            _ => None,
        })
        .collect();

    let mut providers = serde_json::Map::new();
    for harness in ALL {
        let mut instance = json!({ "driver": harness.driver, "enabled": selected(harness) });
        if selected(harness) {
            if harness.instance != harness.driver {
                instance["displayName"] = json!(harness.name);
            }
            if let Some(binary) = harness.binary_path {
                instance["config"] = json!({ "binaryPath": binary });
            }
        }
        providers.insert(harness.instance.to_owned(), instance);
    }

    BTreeMap::from([
        (VARIABLE, chosen.join(" ")),
        ("T3_NPM", npm.join(" ")),
        ("T3_SCRIPTS", scripts.join(" ")),
        ("T3_PROVIDERS", hex::encode(Value::Object(providers).to_string())),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oh_my_pi_runs_as_a_pi_instance_of_its_own() {
        let vars = variables(&parse("pi oh-my-pi"));
        let providers: Value = serde_json::from_slice(&hex::decode(&vars["T3_PROVIDERS"]).unwrap()).unwrap();

        assert_eq!(
            vars["T3_NPM"],
            "@earendil-works/pi-coding-agent bun @oh-my-pi/pi-coding-agent"
        );
        assert_eq!(providers["oh-my-pi"]["driver"], "pi");
        assert_eq!(providers["oh-my-pi"]["config"]["binaryPath"], "omp");
        assert_eq!(providers["pi"]["enabled"], true);
        assert_eq!(
            providers["claudeAgent"]["enabled"], false,
            "unchosen ones are switched off"
        );
    }

    #[test]
    fn unknown_keys_are_dropped_and_order_follows_the_catalog() {
        assert_eq!(parse("codex,rm -rf,claude codex"), vec!["claude", "codex"]);
        assert_eq!(
            variables(&parse("kiro"))["T3_SCRIPTS"],
            "kiro-cli=https://cli.kiro.dev/install"
        );
    }
}
