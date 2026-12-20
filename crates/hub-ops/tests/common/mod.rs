use hub_ops::{Containers, Runtime, Target};

/// The local engine the ignored tests run against: Podman, or Docker with
/// `RIZZY_TEST_RUNTIME=docker`.
pub fn engine() -> Containers {
    let runtime = std::env::var("RIZZY_TEST_RUNTIME")
        .ok()
        .and_then(|name| Runtime::parse(&name))
        .unwrap_or_default();

    Containers::new(Target::Local, runtime)
}
