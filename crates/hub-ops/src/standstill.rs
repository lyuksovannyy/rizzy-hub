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
    /// The containers it is about, by ID; every one of the stack when empty.
    ids: Vec<String>,
    /// How many looks in a row have to find them at rest.
    quiet: u32,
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
            ids: Vec::new(),
            quiet: 2,
            looks: 0,
            before: Vec::new(),
            all: Vec::new(),
        }
    }

    /// Only the containers with these IDs, and not the whole stack.
    pub fn among(mut self, ids: Vec<String>) -> Self {
        self.ids = ids;
        self
    }

    /// One look is enough: their restart policy is `no` by now, so what rests stays that way.
    pub fn at_a_glance(mut self) -> Self {
        self.quiet = 1;
        self
    }

    /// The containers to stop before asking again; none once all are at rest. A paused one stays as
    /// it is: nothing wakes it, and Podman can't stop it.
    pub async fn moving(&mut self) -> Result<Vec<String>, String> {
        loop {
            if self.looks > 0 {
                tokio::time::sleep(PAUSE).await;
            }
            let mut found = self
                .containers
                .stack_containers(self.stack)
                .await
                .map_err(|e| e.to_string())?;
            if !self.ids.is_empty() {
                found.retain(|container| self.ids.contains(&container.id));
            }
            let moving = still_moving(&found, (self.looks > 0).then_some(&self.before));
            self.looks += 1;
            self.before = found.iter().map(start).collect();
            self.all = found.into_iter().map(|container| container.name).collect();

            if moving.is_empty() && self.looks >= self.quiet {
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
