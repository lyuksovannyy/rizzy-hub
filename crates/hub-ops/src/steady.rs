//! Whether the containers a deploy started stay up. The engine calls a start a success as soon as
//! the process exists, also when it exits at once and the restart policy starts it over and over.

use std::collections::BTreeMap;
use std::time::Duration;

use tokio::time::Instant;

use crate::compose::Condition;
use crate::rollout::{TRIAL, TRIAL_RESTARTS, is_to_stay};
use crate::{Container, Containers, Health, Result, Stack};

const POLL: Duration = Duration::from_secs(1);
/// Lists that may fail in a row before nothing can be said.
const LIST_ATTEMPTS: u32 = 5;
/// A container that was started again may do the same soon, so it has to run this much longer.
const AFTER_A_RESTART: u32 = 3;
/// How long all of them get, in times what one has to run: an app may exit a few times until its
/// database answers.
const PATIENCE: u32 = 12;

/// A container that didn't stay up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fallen {
    pub service: String,
    pub container: String,
    /// "exited with code 2 and was started again 8 times"
    pub reason: String,
}

/// A container that was good once and was started again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Returned {
    pub service: String,
    pub container: String,
    /// Its restart policy.
    pub restart: String,
    /// It is down when it ends with code 0, whatever its policy says.
    pub stays: bool,
}

impl Returned {
    fn watched(&self, alone: bool) -> Watched {
        let ends_for_good = self.restart == "no" || self.restart.starts_with("on-failure");

        Watched {
            service: self.service.clone(),
            container: self.container.clone(),
            may_finish: ends_for_good && !self.stays,
            ends_for_good,
            has_ports: false,
            tries: (self.restart == "no").then_some(0),
            alone,
            first_look: None,
            run: None,
            last_exit: None,
        }
    }
}

/// One service whose container is watched.
struct Watched {
    service: String,
    container: String,
    /// It may also exit with code 0, and won't be started again after that.
    may_finish: bool,
    /// Nothing starts it again after a good end.
    ends_for_good: bool,
    has_ports: bool,
    /// How often a failure, and nothing else, is followed by another start; `None` when there is
    /// no end to it.
    tries: Option<i64>,
    /// Nothing else started with it that it could still be waiting for, so a few crashes tell.
    alone: bool,
    first_look: Option<Instant>,
    run: Option<Run>,
    last_exit: Option<i64>,
}

/// One start of a container, for as long as nothing started it again.
struct Run {
    started: (i64, String),
    since: Instant,
    is_first: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Steady,
    Waiting,
    Fallen(String),
}

/// Those of `containers`, by service, that nothing else has vouched for: one with a check of its
/// own was waited for until it was healthy, and one that others wait for until it finished.
fn watched(stack: &Stack, containers: &BTreeMap<String, String>) -> Vec<Watched> {
    let finishes = |name: &str| {
        stack
            .services
            .iter()
            .flat_map(|service| &service.depends_on)
            .any(|dependency| {
                dependency.service == name && dependency.condition == Condition::ServiceCompletedSuccessfully
            })
    };

    stack
        .services
        .iter()
        .filter(|service| !matches!(service.health, Some(Health::Check(_))) && !finishes(&service.name))
        .filter_map(|service| {
            let container = containers.get(&service.name)?;
            let is_trial = container.starts_with(TRIAL);
            Some(Watched {
                service: service.name.clone(),
                container: container.clone(),
                may_finish: !is_to_stay(stack, service),
                ends_for_good: service.restart == "no" || service.restart.starts_with("on-failure"),
                has_ports: !service.ports.is_empty(),
                tries: match service.restart.as_str() {
                    "no" => Some(0),
                    _ if is_trial => Some(TRIAL_RESTARTS),
                    _ => None,
                },
                alone: containers.len() == 1,
                first_look: None,
                run: None,
                last_exit: None,
            })
        })
        .collect()
}

impl Watched {
    /// `None` is a container the engine doesn't list, though it lists the others: somebody took it
    /// away.
    fn look(&mut self, container: Option<&Container>, needs: Duration, now: Instant) -> Verdict {
        let Some(container) = container else {
            return Verdict::Fallen(self.reason(None));
        };
        let first_look = *self.first_look.get_or_insert(now);
        if container.is_running() {
            let started = (container.restarts, container.started_at.clone());
            if self.run.as_ref().is_none_or(|run| run.started != started) {
                self.run = Some(Run {
                    is_first: self.run.is_none() && self.last_exit.is_none() && container.restarts == 0,
                    started,
                    since: now,
                });
            }
            let held = self.run.as_ref().is_some_and(|run| {
                let needs = if run.is_first { needs } else { needs * AFTER_A_RESTART };
                now.duration_since(run.since) >= needs
            });
            return if held { Verdict::Steady } else { Verdict::Waiting };
        }
        // Docker's word between two starts is `restarting`.
        if matches!(container.state.as_str(), "exited" | "restarting") {
            self.last_exit = Some(container.exit_code);
        }
        // The old one may be down for it, so nobody is made to wait for a hopeless one.
        let is_hopeless = self.alone
            && container.restarts >= TRIAL_RESTARTS
            && now.duration_since(first_look) >= needs * AFTER_A_RESTART;
        if is_hopeless && matches!(container.state.as_str(), "exited" | "restarting") {
            return Verdict::Fallen(self.reason(Some(container)));
        }
        if container.state != "exited" {
            return Verdict::Waiting;
        }

        match container.exit_code {
            0 if self.may_finish => Verdict::Steady,
            0 if self.ends_for_good => Verdict::Fallen(
                "ended by itself with code 0, but it publishes a port, so it should keep running".into(),
            ),
            // The real one would be started again, so it isn't meant to end.
            0 if self.tries.is_some() => Verdict::Fallen(self.good_end()),
            _ if self.tries.is_some_and(|tries| container.restarts >= tries) => {
                Verdict::Fallen(self.reason(Some(container)))
            }
            _ => Verdict::Waiting,
        }
    }

    /// Why a trial that ended with code 0 did not pass, which reads like a success, and the way
    /// out of that.
    fn good_end(&self) -> String {
        let way_out = match self.has_ports {
            // With a port it may not end under any policy.
            true => "Press Stop and then Deploy to start it without a trial",
            false => {
                "If it is meant to end once, set restart: on-failure, or press Stop and then Deploy, which skips the \
                 trial"
            }
        };

        format!(
            "ended by itself with code 0 on its trial, and its restart policy says it should keep running. {way_out}"
        )
    }

    fn reason(&self, container: Option<&Container>) -> String {
        let exit = self.last_exit.map(|code| format!("exited with code {code}"));
        let again = container
            .map(|container| container.restarts)
            .filter(|&times| times > 0)
            .map(|times| {
                format!(
                    "was started again {times} {}",
                    if times == 1 { "time" } else { "times" }
                )
            });
        let reason: Vec<String> = [exit, again].into_iter().flatten().collect();

        match (reason.is_empty(), container) {
            (true, Some(container)) => format!("is still {}", container.state),
            (true, None) => "is gone".into(),
            (false, _) => reason.join(" and "),
        }
    }
}

impl Containers {
    /// Watches `started`, the container by service of what a deploy of `stack` started, until each
    /// ran for `needs` without being started again, and answers with the first that doesn't get
    /// there. An error says that the engine didn't answer, and nothing about the containers.
    pub async fn stay_up(
        &self,
        stack: &Stack,
        started: &BTreeMap<String, String>,
        needs: Duration,
    ) -> Result<Option<Fallen>> {
        let mut fallen = self.watch(&stack.name, watched(stack, started), needs, true).await?;

        Ok(fallen.pop())
    }

    /// `stay_up` for containers of `stack` that ran before and run again. Answers with every one that
    /// doesn't get there.
    pub async fn stay_back(&self, stack: &str, returned: &[Returned], needs: Duration) -> Result<Vec<Fallen>> {
        let alone = returned.len() == 1;
        let watched = returned.iter().map(|one| one.watched(alone)).collect();

        self.watch(stack, watched, needs, false).await
    }

    /// Watches until each is steady or has fallen, or until the `first` has fallen.
    async fn watch(&self, stack: &str, mut left: Vec<Watched>, needs: Duration, first: bool) -> Result<Vec<Fallen>> {
        let deadline = Instant::now() + needs * PATIENCE;
        let mut failures = 0;
        let mut fallen = Vec::new();

        while !left.is_empty() {
            match self.stack_containers(stack).await {
                Ok(containers) => {
                    failures = 0;
                    let now = Instant::now();
                    let mut waiting = Vec::new();
                    for mut service in left {
                        let container = containers.iter().find(|c| c.name == service.container);
                        let reason = match service.look(container, needs, now) {
                            Verdict::Steady => continue,
                            Verdict::Waiting if now < deadline => {
                                waiting.push(service);
                                continue;
                            }
                            Verdict::Waiting => service.reason(container),
                            Verdict::Fallen(reason) => reason,
                        };
                        fallen.push(Fallen {
                            container: service.container,
                            service: service.service,
                            reason,
                        });
                        if first {
                            return Ok(fallen);
                        }
                    }
                    left = waiting;
                    if left.is_empty() {
                        break;
                    }
                }
                Err(error) => {
                    failures += 1;
                    if failures >= LIST_ATTEMPTS {
                        return Err(error);
                    }
                }
            }
            tokio::time::sleep(POLL).await;
        }

        Ok(fallen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEEDS: Duration = Duration::from_secs(5);

    fn stack(yaml: &str) -> Stack {
        Stack::parse("s", yaml, &BTreeMap::new()).unwrap()
    }

    fn named(container: &str, restart: &str) -> Watched {
        let stack = stack(&format!("services: {{web: {{image: x, restart: '{restart}'}}}}"));
        watched(&stack, &BTreeMap::from([("web".to_owned(), container.to_owned())])).remove(0)
    }

    fn one(restart: &str) -> Watched {
        named("next.s-web", restart)
    }

    fn container(state: &str, exit_code: i64, restarts: i64) -> Container {
        Container {
            id: "1".into(),
            name: "s-web".into(),
            image: "x".into(),
            image_id: String::new(),
            state: state.into(),
            status: String::new(),
            labels: BTreeMap::new(),
            ports: Vec::new(),
            exit_code,
            restarts,
            started_at: restarts.to_string(),
        }
    }

    #[test]
    fn only_what_nothing_else_vouched_for_is_watched() {
        let stack = stack(
            "services:\n  db: {image: x, healthcheck: {test: [CMD, 'true']}}\n  seed: {image: x, restart: 'no'}\n  web:\n    image: x\n    depends_on:\n      seed: {condition: service_completed_successfully}\n",
        );

        let started = |services: &[&str]| -> BTreeMap<String, String> {
            services
                .iter()
                .map(|name| ((*name).to_owned(), format!("next.s-{name}")))
                .collect()
        };
        let watched = |services: &[&str]| -> Vec<String> {
            let watched = super::watched(&stack, &started(services));
            watched.into_iter().map(|w| w.container).collect()
        };
        assert_eq!(watched(&["db", "seed", "web"]), ["next.s-web"]);
        assert!(watched(&["db"]).is_empty(), "one that was left alone is not watched");
    }

    #[test]
    fn a_container_has_to_run_for_a_while() {
        let (mut web, start) = (one("unless-stopped"), Instant::now());
        let up = container("running", 0, 0);

        assert_eq!(web.look(Some(&up), NEEDS, start), Verdict::Waiting);
        assert_eq!(web.look(Some(&up), NEEDS, start + NEEDS), Verdict::Steady);
        assert_eq!(
            one("always").look(None, NEEDS, start),
            Verdict::Fallen("is gone".into())
        );
    }

    #[test]
    fn one_that_was_started_again_has_to_run_longer() {
        let (mut web, start) = (one("unless-stopped"), Instant::now());

        assert_eq!(
            web.look(Some(&container("running", 0, 0)), NEEDS, start),
            Verdict::Waiting
        );
        // Each start counts from its own beginning...
        let again = container("running", 0, 1);
        assert_eq!(web.look(Some(&again), NEEDS, start + NEEDS), Verdict::Waiting);
        assert_eq!(web.look(Some(&again), NEEDS, start + NEEDS * 3), Verdict::Waiting);
        assert_eq!(web.look(Some(&again), NEEDS, start + NEEDS * 4), Verdict::Steady);
    }

    #[test]
    fn a_crash_loop_says_how_it_ends() {
        let (mut web, start) = (one("unless-stopped"), Instant::now());
        let down = container("exited", 2, 8);

        assert_eq!(web.look(Some(&down), NEEDS, start), Verdict::Waiting);
        assert_eq!(
            web.reason(Some(&down)),
            "exited with code 2 and was started again 8 times"
        );
        assert_eq!(
            web.look(Some(&container("restarting", 1, 9)), NEEDS, start),
            Verdict::Waiting
        );
        // It may just run when the time is up...
        assert_eq!(
            web.reason(Some(&container("running", 0, 1))),
            "exited with code 1 and was started again 1 time"
        );
    }

    #[test]
    fn a_crash_loop_of_the_only_new_one_is_given_up_early() {
        let start = Instant::now();
        for state in ["exited", "restarting"] {
            let mut web = one("unless-stopped");
            let down = |restarts| container(state, 1, restarts);
            assert_eq!(web.look(Some(&down(5)), NEEDS, start), Verdict::Waiting);
            assert_eq!(web.look(Some(&down(4)), NEEDS, start + NEEDS * 3), Verdict::Waiting);
            assert_eq!(
                web.look(Some(&down(9)), NEEDS, start + NEEDS * 3),
                Verdict::Fallen("exited with code 1 and was started again 9 times".into())
            );
        }

        // A database that starts beside it may take longer to answer.
        let stack = stack("services: {web: {image: x, restart: always}, db: {image: x}}");
        let both = ["web", "db"].map(|name| (name.to_owned(), format!("next.s-{name}")));
        let mut web = watched(&stack, &BTreeMap::from(both)).remove(0);
        let down = container("exited", 1, 9);
        assert_eq!(web.look(Some(&down), NEEDS, start), Verdict::Waiting);
        assert_eq!(web.look(Some(&down), NEEDS, start + NEEDS * 11), Verdict::Waiting);
    }

    #[test]
    fn a_trial_ends_with_its_last_try() {
        let (trial, start) = (|| named("try.s-web", "always"), Instant::now());

        assert_eq!(
            trial().look(Some(&container("exited", 1, 4)), NEEDS, start),
            Verdict::Waiting
        );
        assert_eq!(
            trial().look(Some(&container("exited", 1, 5)), NEEDS, start),
            Verdict::Fallen("exited with code 1 and was started again 5 times".into())
        );
        // Nothing starts a trial again after a good end, which is no way for a service to run.
        assert_eq!(
            trial().look(Some(&container("exited", 0, 0)), NEEDS, start),
            Verdict::Fallen(
                "ended by itself with code 0 on its trial, and its restart policy says it should keep running. If it is \
                 meant to end once, set restart: on-failure, or press Stop and then Deploy, which skips the trial"
                    .into()
            )
        );
        assert_eq!(
            named("try.s-web", "on-failure").look(Some(&container("exited", 0, 0)), NEEDS, start),
            Verdict::Steady
        );
    }

    #[test]
    fn a_service_with_a_port_is_not_done_with_code_0() {
        for (restart, stays) in [("on-failure", true), ("on-failure:3", true), ("no", false)] {
            let stack = stack(&format!(
                "services: {{web: {{image: x, restart: '{restart}', ports: ['80:80']}}}}"
            ));
            for name in ["try.s-web", "next.s-web"] {
                let started = BTreeMap::from([("web".to_owned(), name.to_owned())]);
                let verdict =
                    watched(&stack, &started)
                        .remove(0)
                        .look(Some(&container("exited", 0, 0)), NEEDS, Instant::now());
                match stays {
                    true => assert!(
                        matches!(&verdict, Verdict::Fallen(why) if why.contains("publishes a port")),
                        "{restart} {name}: {verdict:?}"
                    ),
                    false => assert_eq!(verdict, Verdict::Steady, "{name}"),
                }
            }
        }
    }

    #[test]
    fn one_that_is_back_and_had_to_stay_is_down_with_code_0() {
        for (restart, stays, is_down) in [
            ("on-failure", true, true),
            ("on-failure:3", true, true),
            ("on-failure", false, false),
            ("no", false, false),
        ] {
            let returned = Returned {
                service: "web".into(),
                container: "s-web".into(),
                restart: restart.into(),
                stays,
            };
            let ended = container("exited", 0, 0);
            let verdict = returned.watched(true).look(Some(&ended), NEEDS, Instant::now());
            assert_eq!(matches!(verdict, Verdict::Fallen(_)), is_down, "{restart}: {verdict:?}");
        }
    }

    #[test]
    fn one_that_may_finish_is_done_with_code_0_only() {
        let start = Instant::now();

        assert_eq!(
            one("no").look(Some(&container("exited", 0, 0)), NEEDS, start),
            Verdict::Steady
        );
        assert_eq!(
            one("no").look(Some(&container("exited", 3, 0)), NEEDS, start),
            Verdict::Fallen("exited with code 3".into())
        );
        assert_eq!(
            one("on-failure").look(Some(&container("exited", 3, 1)), NEEDS, start),
            Verdict::Waiting
        );
        assert_eq!(
            one("always").look(Some(&container("exited", 0, 1)), NEEDS, start),
            Verdict::Waiting
        );
    }
}
