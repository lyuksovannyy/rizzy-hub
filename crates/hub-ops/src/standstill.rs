//! Bringing every container of a stack to rest, before its volumes are copied or replaced.
//!
//! One that can't stay up is down for moments between two tries, and a stop that falls into one of
//! those changes nothing. So whoever stops them looks again until nothing has started since.

use std::time::Duration;

use crate::{Container, Containers};

/// Looks before a container that keeps starting is given up.
const LOOKS: u32 = 10;
/// Longer than Podman takes to start a container again.
const PAUSE: Duration = Duration::from_millis(500);

/// Tells one start of a container from another.
type Start = (String, i64, String);

pub struct Standstill<'a> {
    containers: &'a Containers,
    stack: &'a str,
    looks: u32,
    before: Vec<Start>,
    /// Every container of the stack.
    pub all: Vec<String>,
}

impl<'a> Standstill<'a> {
    pub fn of(containers: &'a Containers, stack: &'a str) -> Self {
        Self {
            containers,
            stack,
            looks: 0,
            before: Vec::new(),
            all: Vec::new(),
        }
    }

    /// The containers to stop before asking again; none once all are at rest. A paused one stays as
    /// it is: nothing wakes it, and Podman can't stop it.
    pub async fn moving(&mut self) -> Result<Vec<String>, String> {
        loop {
            if self.looks > 0 {
                tokio::time::sleep(PAUSE).await;
            }
            let found = self
                .containers
                .stack_containers(self.stack)
                .await
                .map_err(|e| e.to_string())?;
            let moving = still_moving(&found, (self.looks > 0).then_some(&self.before));
            self.looks += 1;
            self.before = found.iter().map(start).collect();
            self.all = found.into_iter().map(|container| container.name).collect();

            if moving.is_empty() && self.looks > 1 {
                return Ok(moving);
            }
            if self.looks > LOOKS {
                return Err(format!(
                    "{} keeps starting again and could not be stopped",
                    moving.join(" and ")
                ));
            }
            if !moving.is_empty() {
                return Ok(moving);
            }
        }
    }
}

fn start(container: &Container) -> Start {
    (container.id.clone(), container.restarts, container.started_at.clone())
}

/// Those that are up, or were started since `before`.
fn still_moving(found: &[Container], before: Option<&Vec<Start>>) -> Vec<String> {
    found
        .iter()
        .filter(|container| container.is_up() || before.is_some_and(|before| !before.contains(&start(container))))
        .map(|container| container.name.clone())
        .collect()
}
