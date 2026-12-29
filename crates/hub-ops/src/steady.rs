//! Whether the containers a deploy started stay up. The engine calls a start a success as soon as
//! the process exists, also when it exits at once and the restart policy starts it over and over.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use tokio::time::Instant;

use crate::rollout::{GIVEN_UP_AFTER, is_to_stay, is_waited_for, starts_again_after_any_end};
use crate::{Container, Containers, Result, Stack, StackService};

const POLL: Duration = Duration::from_secs(1);
/// Lists that may fail in a row before nothing can be said.
const LIST_ATTEMPTS: u32 = 5;
/// A container that was started again may do the same soon, so it has to run this much longer.
const AFTER_A_RESTART: u32 = 3;
/// How long one that keeps crashing gets when nothing started with it that it could be waiting for,
/// in times what one has to run.
pub(crate) const ALONE: u32 = AFTER_A_RESTART;
/// How long all of them get, in times what one has to run: an app may exit a few times until its
/// database answers.
pub(crate) const PATIENCE: u32 = 12;

/// Whether a container that keeps crashing will ever stay up. The count of its starts says little:
/// Podman starts one again without a growing pause, so many can be over within seconds, and one that
/// runs well since its database answers keeps its count. And one that runs for two seconds each time
/// is up at nearly every look.
#[derive(Default)]
pub(crate) struct Crashes {
    /// When it was first looked at, and how often it had been started again by then.
    first: Option<(Instant, i64)>,
    /// The count of the look before.
    last: Option<i64>,
    last_exit: Option<i64>,
}

impl Crashes {
    /// `exit` is how its last run ended, when it is down at this look. Without `patience` it is never
    /// hopeless.
    pub(crate) fn are_hopeless(
        &mut self,
        restarts: i64,
        exit: Option<i64>,
        patience: Option<Duration>,
        now: Instant,
    ) -> bool {
        let (since, at_first) = *self.first.get_or_insert((now, restarts));
        let rose = self.last.replace(restarts).is_some_and(|last| restarts > last);
        self.last_exit = exit.or(self.last_exit);
        let Some(patience) = patience.filter(|_| restarts >= GIVEN_UP_AFTER) else {
            return false;
        };
        if patience.is_zero() {
            return exit.is_some();
        }
        // Docker waits up to a minute between two starts, so the next one can still be due from before
        // what it asks for was there. One that began since the first look has to have failed.
        let failed = restarts - at_first - i64::from(exit.is_none());

        now.duration_since(since) >= patience && (exit.is_some() || rose) && failed >= 1
    }

    /// "exited with code 2 and was started again 8 times", or the half of it that is known.
    pub(crate) fn told(&self, restarts: i64) -> Option<String> {
        let exit = self.last_exit.map(|code| format!("exited with code {code}"));
        let times = if restarts == 1 { "time" } else { "times" };
        let again = (restarts > 0).then(|| format!("was started again {restarts} {times}"));
        let told: Vec<String> = [exit, again].into_iter().flatten().collect();

        (!told.is_empty()).then(|| told.join(" and "))
    }
}

/// What a deploy of a stack started so far, by service.
#[derive(Debug, Clone, Default)]
pub struct Started {
    /// The name of each container. A job that has finished is no longer among them: nobody waits for
    /// it any more.
    pub containers: BTreeMap<String, String>,
    /// Those that a health check proves (`Rollout::checked`).
    pub checked: BTreeSet<String>,
    /// Those that were never watched, take the place of a container that ran and ran beside no job that
    /// others wait for. The first exit of the only one without a check is its end: there is nothing it
    /// could be waiting for, and an old one to go back to.
    pub replaced: BTreeSet<String>,
    /// When the turn of each came, every changed service with a later one still answered from its old
    /// container (`Turn.settled`). Otherwise the deploy itself may be why one exits.
    pub settled: bool,
}

/// A container that didn't stay up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fallen {
    pub service: String,
    pub container: String,
    /// "exited with code 2 and was started again 8 times"
    pub reason: String,
    /// It fell at its first exit, though its engine would start it again.
    pub at_first_exit: bool,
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
        Watched {
            service: self.service.clone(),
            container: self.container.clone(),
            may_finish: !self.stays,
            restart: self.restart.clone(),
            alone,
            has_one_try: false,
            fell_at_first: false,
            first_look: None,
            crashes: Crashes::default(),
            run: None,
        }
    }
}

/// One service whose container is watched.
struct Watched {
    service: String,
    container: String,
    /// It may also exit with code 0, and won't be started again after that.
    may_finish: bool,
    /// Its restart policy.
    restart: String,
    /// Nothing in this deploy is left that it could still be waiting for, so a few crashes tell.
    alone: bool,
    /// Its first exit is its end.
    has_one_try: bool,
    fell_at_first: bool,
    first_look: Option<Instant>,
    crashes: Crashes,
    run: Option<Run>,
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

impl Started {
    /// Those that nothing else has vouched for: one with a check was waited for until it was healthy,
    /// and one that others wait for until it finished.
    pub fn watched<'a>(&self, stack: &'a Stack) -> Vec<&'a StackService> {
        stack
            .services
            .iter()
            .filter(|service| self.containers.contains_key(&service.name))
            .filter(|service| !self.checked.contains(&service.name) && !is_waited_for(stack, &service.name))
            .collect()
    }

    /// Whether a job that others wait for is still at work. Another container may need what it does,
    /// also one that says nothing of it in the file.
    pub fn has_unfinished_job(&self, stack: &Stack) -> bool {
        self.containers.keys().any(|service| is_waited_for(stack, service))
    }
}

fn watched(stack: &Stack, started: &Started) -> Vec<Watched> {
    let unchecked = started
        .containers
        .keys()
        .filter(|name| !started.checked.contains(*name));
    let alone = unchecked.count() == 1 && started.settled;

    started
        .watched(stack)
        .into_iter()
        .filter_map(|service| {
            Some(Watched {
                service: service.name.clone(),
                container: started.containers.get(&service.name)?.clone(),
                may_finish: !is_to_stay(stack, service),
                restart: service.restart.clone(),
                alone,
                has_one_try: alone && started.replaced.contains(&service.name),
                fell_at_first: false,
                first_look: None,
                crashes: Crashes::default(),
                run: None,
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
        let deadline = *self.first_look.get_or_insert(now) + needs * PATIENCE;
        let verdict = self.judge(container, needs, now);
        // A run that began in time may show that it holds.
        let began_in_time = container.is_running() && self.run.as_ref().is_some_and(|run| run.since < deadline);

        match verdict {
            Verdict::Waiting if now >= deadline && !began_in_time => Verdict::Fallen(self.reason(Some(container))),
            verdict => verdict,
        }
    }

    fn judge(&mut self, container: &Container, needs: Duration, now: Instant) -> Verdict {
        // Docker's word between two starts is `restarting`.
        let is_down = matches!(container.state.as_str(), "exited" | "restarting");
        let has_ended = container.state == "exited" && container.exit_code == 0 && self.ends_for_good();
        let was_started_again = container.restarts > 0;
        let had_exited = self.crashes.last_exit.is_some();
        // The old one may be down for it, so nobody is made to wait for a hopeless one.
        let is_hopeless = self.crashes.are_hopeless(
            container.restarts,
            is_down.then_some(container.exit_code),
            self.alone.then(|| needs * ALONE),
            now,
        );
        if has_ended && !self.may_finish {
            return Verdict::Fallen("ended by itself, and it publishes a port, so it should keep running".into());
        }
        if self.has_one_try && (was_started_again || is_down && !has_ended) {
            self.fell_at_first = was_started_again || self.restart != "no";
            return Verdict::Fallen(self.reason(Some(container)));
        }
        if has_ended {
            return Verdict::Steady;
        }
        if is_hopeless {
            return Verdict::Fallen(self.reason(Some(container)));
        }
        if container.is_running() {
            let started = (container.restarts, container.started_at.clone());
            if self.run.as_ref().is_none_or(|run| run.started != started) {
                self.run = Some(Run {
                    is_first: self.run.is_none() && !had_exited && !was_started_again,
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

        match self.restart.as_str() {
            "no" if container.state == "exited" => Verdict::Fallen(self.reason(Some(container))),
            _ => Verdict::Waiting,
        }
    }

    /// Nothing starts it again after a good end.
    fn ends_for_good(&self) -> bool {
        !starts_again_after_any_end(&self.restart)
    }

    fn reason(&self, container: Option<&Container>) -> String {
        let told = self.crashes.told(container.map_or(0, |container| container.restarts));

        told.unwrap_or_else(|| match container {
            Some(container) => format!("is still {}", container.state),
            None => "is gone".into(),
        })
    }
}

/// How a watch ended for each.
#[derive(Default)]
struct Seen {
    /// How often the engine had started each again at that moment, by service. One that crashes later
    /// has a higher count.
    steady: BTreeMap<String, i64>,
    fallen: Vec<Fallen>,
}

impl Containers {
    /// Watches what nothing else vouched for until each ran for `needs` without being started again.
    /// Answers with how often each had been started again when it got there, by service, or with the
    /// first that doesn't. An error says that the engine didn't answer, and nothing about the
    /// containers.
    pub async fn stay_up(
        &self,
        stack: &Stack,
        started: &Started,
        needs: Duration,
    ) -> Result<std::result::Result<BTreeMap<String, i64>, Fallen>> {
        let mut seen = self.watch(&stack.name, watched(stack, started), needs, true).await?;

        Ok(match seen.fallen.pop() {
            Some(fallen) => Err(fallen),
            None => Ok(seen.steady),
        })
    }

    /// `stay_up` for containers of `stack` that ran before and run again. Answers with every one that
    /// doesn't get there.
    pub async fn stay_back(&self, stack: &str, returned: &[Returned], needs: Duration) -> Result<Vec<Fallen>> {
        let alone = returned.len() == 1;
        let watched = returned.iter().map(|one| one.watched(alone)).collect();

        Ok(self.watch(stack, watched, needs, false).await?.fallen)
    }

    /// Watches until each is steady or has fallen, or until the `first` has fallen.
    async fn watch(&self, stack: &str, mut left: Vec<Watched>, needs: Duration, first: bool) -> Result<Seen> {
        let mut failures = 0;
        let mut seen = Seen::default();

        while !left.is_empty() {
            match self.stack_containers(stack).await {
                Ok(containers) => {
                    failures = 0;
                    let now = Instant::now();
                    let mut waiting = Vec::new();
                    for mut service in left {
                        let container = containers.iter().find(|c| c.name == service.container);
                        let reason = match service.look(container, needs, now) {
                            Verdict::Steady => {
                                let restarts = container.map_or(0, |container| container.restarts);
                                seen.steady.insert(service.service, restarts);
                                continue;
                            }
                            Verdict::Waiting => {
                                waiting.push(service);
                                continue;
                            }
                            Verdict::Fallen(reason) => reason,
                        };
                        seen.fallen.push(Fallen {
                            container: service.container,
                            service: service.service,
                            reason,
                            at_first_exit: service.fell_at_first,
                        });
                        if first {
                            return Ok(seen);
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

        Ok(seen)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The services whose containers are watched, sorted.
    pub(crate) fn names(stack: &Stack, started: &Started) -> Vec<String> {
        let mut names: Vec<String> = watched(stack, started).into_iter().map(|one| one.service).collect();
        names.sort();
        names
    }

    const NEEDS: Duration = Duration::from_secs(5);

    fn stack(yaml: &str) -> Stack {
        Stack::parse("s", yaml, &BTreeMap::new()).unwrap()
    }

    fn started(containers: &[(&str, &str)]) -> Started {
        let containers = containers.iter();
        Started {
            containers: containers
                .map(|(service, name)| ((*service).to_owned(), (*name).to_owned()))
                .collect(),
            settled: true,
            ..Started::default()
        }
    }

    fn one(restart: &str) -> Watched {
        let stack = stack(&format!("services: {{web: {{image: x, restart: '{restart}'}}}}"));
        watched(&stack, &started(&[("web", "next.s-web")])).remove(0)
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

        let of = |services: &[&str], settled: bool| Started {
            containers: services
                .iter()
                .map(|service| ((*service).to_owned(), format!("next.s-{service}")))
                .collect(),
            checked: BTreeSet::from(["db".to_owned()]),
            replaced: BTreeSet::from(["web".to_owned()]),
            settled,
        };
        assert_eq!(names(&stack, &of(&["db", "seed", "web"], true)), ["web"]);
        assert!(names(&stack, &of(&["db"], true)).is_empty());

        // Those with a check are healthy whenever something is watched, so nobody waits for them.
        let web = |started: &Started| {
            let web = watched(&stack, started).remove(0);
            (web.alone, web.has_one_try)
        };
        assert_eq!(web(&of(&["db", "web"], true)), (true, true));
        assert_eq!(
            web(&of(&["db", "web"], false)),
            (false, false),
            "its turn came too early"
        );
        assert_eq!(web(&of(&["seed", "web"], true)), (false, false));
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

        // One that runs a moment each time is up at every look, and only the count tells...
        let mut web = one("unless-stopped");
        let up = |restarts| container("running", 0, restarts);
        for second in 0..15 {
            let now = start + Duration::from_secs(second);
            assert_eq!(web.look(Some(&up(second as i64)), NEEDS, now), Verdict::Waiting);
        }
        assert_eq!(
            web.look(Some(&up(15)), NEEDS, start + NEEDS * 3),
            Verdict::Fallen("was started again 15 times".into())
        );
        // ...while one that runs since a good start keeps its count.
        let mut web = one("unless-stopped");
        assert_eq!(web.look(Some(&up(9)), NEEDS, start), Verdict::Waiting);
        assert_eq!(web.look(Some(&up(9)), NEEDS, start + NEEDS * 3), Verdict::Steady);

        // A database that starts beside it may take longer to answer.
        let stack = stack("services: {web: {image: x, restart: always}, db: {image: x}}");
        let both = started(&[("web", "next.s-web"), ("db", "next.s-db")]);
        let mut web = watched(&stack, &both).remove(0);
        let down = container("exited", 1, 9);
        assert_eq!(web.look(Some(&down), NEEDS, start), Verdict::Waiting);
        assert_eq!(web.look(Some(&down), NEEDS, start + NEEDS * 11), Verdict::Waiting);
    }

    #[test]
    fn a_service_with_a_port_is_not_done_when_it_ends() {
        for (restart, replaced) in [
            ("on-failure", true),
            ("on-failure:3", false),
            ("no", true),
            ("no", false),
        ] {
            let stack = stack(&format!(
                "services: {{web: {{image: x, restart: '{restart}', ports: ['80:80']}}}}"
            ));
            let mut started = started(&[("web", "next.s-web")]);
            started.replaced.extend(replaced.then(|| "web".to_owned()));
            let mut web = watched(&stack, &started).remove(0);

            assert_eq!(
                web.look(Some(&container("exited", 0, 0)), NEEDS, Instant::now()),
                Verdict::Fallen("ended by itself, and it publishes a port, so it should keep running".into()),
                "{restart}"
            );
            assert!(!web.fell_at_first, "nothing starts it again");
        }
    }

    #[test]
    fn the_first_exit_ends_one_that_replaced_another() {
        let start = Instant::now();
        let watched_as = |restart: &str, beside: Option<&str>, settled: bool, replaced: bool| {
            let stack = stack(&format!(
                "services: {{web: {{image: x, restart: '{restart}'}}, db: {{image: x}}}}"
            ));
            let mut started = started(&[("web", "next.s-web")]);
            started
                .containers
                .extend(beside.map(|other| (other.to_owned(), format!("next.s-{other}"))));
            started.settled = settled;
            started.replaced.extend(replaced.then(|| "web".to_owned()));
            let mut all = watched(&stack, &started);
            all.remove(all.iter().position(|one| one.service == "web").unwrap())
        };

        // With any code, seen down or told only by the count.
        for (state, code, restarts, says) in [
            ("exited", 0, 0, "exited with code 0"),
            ("exited", 2, 0, "exited with code 2"),
            ("restarting", 2, 1, "exited with code 2 and was started again 1 time"),
            ("running", 0, 1, "was started again 1 time"),
        ] {
            let seen = container(state, code, restarts);
            let mut web = watched_as("always", None, true, true);
            assert_eq!(
                web.look(Some(&container("running", 0, 0)), NEEDS, start),
                Verdict::Waiting
            );
            assert_eq!(web.look(Some(&seen), NEEDS, start), Verdict::Fallen(says.into()));
            assert!(web.fell_at_first, "{says}");

            // A neighbour, the deploy itself or a first install can be why.
            for (beside, settled, replaced) in [(Some("db"), true, true), (None, false, true), (None, true, false)] {
                let mut web = watched_as("always", beside, settled, replaced);
                assert_eq!(web.look(Some(&seen), NEEDS, start), Verdict::Waiting, "{says}");
                let again = container("running", 0, 1);
                assert_eq!(web.look(Some(&again), NEEDS, start), Verdict::Waiting);
                assert_eq!(
                    web.look(Some(&again), NEEDS, start + NEEDS * 3),
                    Verdict::Steady,
                    "{says}"
                );
            }
        }

        // One that may end is through when it ends well, and only at its first try.
        let ended = |restarts| container("exited", 0, restarts);
        for restart in ["no", "on-failure"] {
            let mut job = watched_as(restart, None, true, true);
            assert_eq!(job.look(Some(&ended(0)), NEEDS, start), Verdict::Steady, "{restart}");
        }
        let mut job = watched_as("on-failure", None, true, true);
        assert!(matches!(job.look(Some(&ended(1)), NEEDS, start), Verdict::Fallen(_)));
        let mut job = watched_as("no", None, true, true);
        assert!(matches!(
            job.look(Some(&container("exited", 3, 0)), NEEDS, start),
            Verdict::Fallen(_)
        ));
        assert!(!job.fell_at_first, "nothing would start it again");
    }

    /// Docker can wait a minute before the start that works.
    #[test]
    fn a_run_that_began_in_time_may_finish() {
        let start = Instant::now();
        let at = |second: u64| start + Duration::from_secs(second);
        let beside_another = || {
            let stack = stack("services: {web: {image: x}, db: {image: x}}");
            let both = started(&[("web", "next.s-web"), ("db", "next.s-db")]);
            let mut all = watched(&stack, &both);
            all.remove(all.iter().position(|one| one.service == "web").unwrap())
        };
        let (down, up) = (container("restarting", 1, 9), container("running", 0, 9));

        let mut web = beside_another();
        for second in 0..55 {
            assert_eq!(web.look(Some(&down), NEEDS, at(second)), Verdict::Waiting);
        }
        for second in 55..70 {
            assert_eq!(web.look(Some(&up), NEEDS, at(second)), Verdict::Waiting, "{second}");
        }
        assert_eq!(web.look(Some(&up), NEEDS, at(70)), Verdict::Steady);

        let mut web = beside_another();
        assert_eq!(web.look(Some(&down), NEEDS, at(0)), Verdict::Waiting);
        assert!(
            matches!(web.look(Some(&up), NEEDS, at(61)), Verdict::Fallen(_)),
            "too late"
        );
        let mut web = beside_another();
        assert_eq!(web.look(Some(&down), NEEDS, at(0)), Verdict::Waiting);
        assert_eq!(web.look(Some(&up), NEEDS, at(58)), Verdict::Waiting);
        assert!(
            matches!(web.look(Some(&down), NEEDS, at(62)), Verdict::Fallen(_)),
            "it fell again"
        );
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

    /// The watch of one goes on while another one, which held already, begins to crash.
    #[tokio::test]
    async fn the_count_is_from_the_moment_each_held() {
        let dir = std::env::temp_dir().join(format!("rizzy-steady-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/engine-that-falls-silent");
        std::os::unix::fs::symlink(script, dir.join("podman")).unwrap();
        let list = |web: i64| {
            let one = |name: &str, restarts: i64| {
                format!(r#"{{"Id":"{name}","Names":["next.s-{name}"],"State":"running","Restarts":{restarts}}}"#)
            };
            // Renamed, so nobody reads half of it.
            std::fs::write(dir.join("next"), format!("[{},{}]", one("web", web), one("worker", 1))).unwrap();
            std::fs::rename(dir.join("next"), dir.join("state")).unwrap();
        };
        list(0);
        let stack = stack("services: {web: {image: x}, worker: {image: x}}");
        let started = started(&[("web", "next.s-web"), ("worker", "next.s-worker")]);
        let engine = Containers::local_through(dir.join("podman"));

        let crashing = async {
            tokio::time::sleep(Duration::from_millis(1700)).await;
            list(7);
        };
        let (seen, ()) = tokio::join!(engine.stay_up(&stack, &started, Duration::from_millis(900)), crashing);

        let expected = [("web", 0), ("worker", 1)].map(|(service, count)| (service.to_owned(), count));
        assert_eq!(seen.unwrap(), Ok(BTreeMap::from(expected)));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
