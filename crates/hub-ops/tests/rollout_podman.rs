//! What a safe redeploy relies on, on a real engine: containers that are made but not started,
//! names and restart policies that change, ports that are free again, and the way back. Needs
//! Podman (Docker with `RIZZY_TEST_RUNTIME=docker`) and network access:
//! `cargo test -p hub-ops --test rollout_podman -- --ignored`.

use std::collections::BTreeMap;
use std::time::Duration;

use hub_ops::rollout::{Existing, Known, Placed, Placement, Rehearsal, Rollout, Trial, hold_steps, return_steps};
use hub_ops::{Containers, Runtime, Stack, Standstill};

mod common;

use common::{clear, command, create, deploy, run, standing};

const ALPINE: &str = "mirror.gcr.io/library/alpine:3";

fn stack(engine: &Containers, name: &str, yaml: &str) -> Stack {
    let env = BTreeMap::from([("SECRET".to_owned(), "a \"b\" $c".to_owned())]);
    let mut stack = Stack::parse(name, &yaml.replace("ALPINE", ALPINE), &env).unwrap();
    stack.runtime = engine.runtime();
    stack
}

fn worked(done: common::Done) -> Vec<(String, String)> {
    done.unwrap_or_else(|(title, error)| panic!("{title}: {error}"))
}

async fn one(engine: &Containers, name: &str) -> Existing {
    engine
        .standing(&[name.to_owned()])
        .await
        .unwrap()
        .pop()
        .unwrap_or_else(|| panic!("no {name}"))
}

/// What the containers behind `alias` answer, asked often enough to reach every one of them.
async fn answers(engine: &Containers, asker: &str, alias: &str) -> Vec<String> {
    let script =
        format!("for i in $(seq 30); do wget -T 2 -qO- http://{alias}/ 2>/dev/null || echo none; done | sort -u");
    let output = engine.exec_in(asker, &["sh", "-c", &script]).await.unwrap();

    output.lines().map(str::to_owned).collect()
}

/// A web server that answers with /tmp/index.html, and stops when it is asked to.
const SERVE: &str = r#"cat > /tmp/answer <<'EOF'
#!/bin/sh
while read -r line && [ ${#line} -gt 1 ]; do :; done
printf 'HTTP/1.0 200 OK\r\n\r\n'
cat /tmp/index.html
EOF
chmod +x /tmp/answer
trap 'exit 0' TERM
nc -lk -p 80 -e /tmp/answer &
wait"#;

/// A Compose `command:` that runs this script.
fn shell(script: &str) -> String {
    format!("[sh, -c, {:?}]", script.replace('$', "$$"))
}

/// A container that serves what its variable says.
fn page_of_variable(before: &str) -> String {
    shell(&format!("{before}echo \"$SAYS\" > /tmp/index.html\n{SERVE}"))
}

#[tokio::test]
#[ignore]
async fn a_container_is_made_beside_the_old_one_and_takes_its_place() {
    let engine = common::engine();
    let name = "rizzy-probe-rollout-beside";
    let of = |says: &str| {
        let page = page_of_variable("");
        stack(
            &engine,
            name,
            &format!(
                "services: {{web: {{image: ALPINE, command: {page}, environment: {{SAYS: {says}, SECRET: '${{SECRET}}'}}}}, asker: {{image: ALPINE, command: sleep 600}}}}"
            ),
        )
    };
    clear(&engine, name, &[]).await;
    worked(deploy(&engine, &of("old")).await);
    let asker = format!("{name}-asker");
    assert_eq!(answers(&engine, &asker, "web").await, ["old"]);

    let old = standing(&engine, name).await;
    let new = of("new");
    let (rollout, made) = create(&engine, &new, &old).await;
    let web = made
        .iter()
        .find(|container| container.name == format!("next.{name}-web"))
        .unwrap();
    assert!(!web.running);
    assert_eq!(web.restart, "no");
    let listed = engine.stack_containers(name).await.unwrap();
    assert_eq!(listed.len(), 4);
    assert_eq!(
        answers(&engine, &asker, "web").await,
        ["old"],
        "an alias answers once started"
    );

    let turns = rollout.turns(&new, &old, &made, true);
    let turn = turns.iter().find(|turn| turn.service == "web").unwrap();
    assert!(turn.hold.is_empty());
    worked(run(&engine, &turn.start).await);
    let web = one(&engine, &web.name).await;
    assert!(
        web.running && matches!(web.restart.as_str(), "always" | "unless-stopped"),
        "{web:?}"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let both = answers(&engine, &asker, "web").await;
    println!("while both run: {both:?}");
    assert!(
        both.iter().all(|answer| ["new", "old"].contains(&answer.as_str())),
        "once the new one serves, every question is answered"
    );
    let secret = engine
        .exec_in(&web.name, &["sh", "-c", "printf %s \"$SECRET\""])
        .await
        .unwrap();
    assert_eq!(secret, "a \"b\" $c", "handed over on stdin");

    // Twice, as after a cut between the removal and the renaming.
    let service = format!("{name}-web");
    engine.discard(&service).await.unwrap();
    assert!(engine.take_over(&service, &web.id).await.unwrap());
    assert!(engine.take_over(&service, &web.id).await.unwrap());
    let now = one(&engine, &service).await;
    assert_eq!((now.id.as_str(), now.running), (web.id.as_str(), true));
    assert_eq!(answers(&engine, &asker, "web").await, ["new"]);
    assert!(
        !engine.take_over(&service, &"0".repeat(64)).await.unwrap(),
        "that one is gone"
    );
    assert!(engine.standing(&[format!("next.{service}")]).await.unwrap().is_empty());

    clear(&engine, name, &[]).await;
}

const COUNTER: &str = r#"
services:
  web:
    image: ALPINE
    command: RUN
    ports: ["127.0.0.1:28131:80"]
    volumes: ["data:/data", "/scratch"]
volumes: {data: {}}
"#;

fn page() -> String {
    use std::io::{Read, Write};
    let mut answer = String::new();
    if let Ok(mut stream) = std::net::TcpStream::connect("127.0.0.1:28131") {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.write_all(b"GET / HTTP/1.0\r\n\r\n");
        let _ = stream.read_to_string(&mut answer);
    }
    answer.rsplit("\r\n\r\n").next().unwrap_or_default().replace('\n', " ")
}

async fn until_page(wanted: &str) {
    for _ in 0..50 {
        if page().trim() == wanted {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("wanted {wanted:?}, got {:?}", page());
}

#[tokio::test]
#[ignore]
async fn the_old_container_comes_back_with_its_port_and_data_when_the_new_one_fails() {
    let engine = common::engine();
    let name = "rizzy-probe-rollout-back";
    let volume = format!("{name}_data");
    let of = |version: &str, runs: &str| {
        let script = format!("echo {version} >> /data/starts\ncp /data/starts /tmp/index.html\n{runs}");
        let yaml = COUNTER.replace("RUN", &shell(&script));
        stack(&engine, name, &yaml)
    };
    clear(&engine, name, &[&volume]).await;
    worked(deploy(&engine, &of("one", SERVE)).await);
    until_page("one").await;

    let bad = of("two", "exit 3");
    let old = standing(&engine, name).await;
    assert_eq!(old[0].ports.len(), 1);
    assert_eq!(
        old[0]
            .unnamed_volumes()
            .map(|volume| volume.target.as_str())
            .collect::<Vec<_>>(),
        ["/scratch"]
    );
    let (rollout, made) = create(&engine, &bad, &old).await;
    until_page("one").await;
    let turns = rollout.turns(&bad, &old, &made, true);
    assert_eq!(turns[0].aside[0].id, old[0].id);
    worked(run(&engine, &turns[0].hold).await);
    let held = one(&engine, &old[0].name).await;
    assert!(!held.running);
    assert_eq!(held.restart, "no", "a reboot now starts neither");
    worked(run(&engine, &turns[0].start).await);
    let fallen = engine
        .stay_up(&bad, &rollout.new_containers(&bad), Duration::from_secs(1))
        .await
        .unwrap()
        .expect("it exits at once");
    assert_eq!(fallen.container, format!("next.{name}-web"));
    println!("{fallen:?}");

    engine.discard(&fallen.container).await.unwrap();
    let now = one(&engine, &old[0].name).await;
    worked(
        run(
            &engine,
            &return_steps(&now, name, &old[0].restart, old[0].running, false),
        )
        .await,
    );
    let back = one(&engine, &old[0].name).await;
    assert_eq!(
        (&back.id, &back.restart, back.running),
        (&old[0].id, &old[0].restart, true)
    );
    let page = page_after_start().await;
    assert!(page.starts_with("one two") && page.trim().ends_with("one"), "{page}");

    // And one that works takes the port over.
    worked(deploy(&engine, &of("three", SERVE)).await);
    let page = page_after_start().await;
    assert!(page.trim().ends_with("three"), "{page}");
    assert_eq!(standing(&engine, name).await.len(), 1);

    clear(&engine, name, &[&volume]).await;
}

/// What Podman's boot unit starts after a reboot, asked at every point of the switch: the old
/// container, none or the new one, and never two of them.
#[tokio::test]
#[ignore]
async fn a_reboot_in_the_switch_never_starts_both() {
    let engine = common::engine();
    if engine.runtime() != Runtime::Podman {
        return; // Docker's daemon does this itself, by the same policies.
    }
    let name = "rizzy-probe-rollout-boot";
    let volume = format!("{name}_data");
    let of = |tag: u8| {
        stack(
            &engine,
            name,
            &format!(
                "services: {{db: {{image: ALPINE, command: sleep 60{tag}, volumes: ['data:/d']}}}}\nvolumes: {{data: {{}}}}"
            ),
        )
    };
    clear(&engine, name, &[&volume]).await;
    worked(deploy(&engine, &of(0)).await);
    let new = of(1);
    let old = standing(&engine, name).await;
    let (rollout, made) = create(&engine, &new, &old).await;
    let turn = rollout.turns(&new, &old, &made, true).remove(0);
    let steps = [turn.hold, turn.start].concat();
    let label = format!("label=rizzy.stack={name}");
    let (current, next) = (format!("{name}-db"), format!("next.{name}-db"));

    // As podman-restart.service has it, before Podman 6 and since.
    let is_new = !engine.version().await.unwrap().starts_with(['4', '5']);
    let filter = if is_new {
        "should-start-on-boot=true"
    } else {
        "restart-policy=always"
    };
    let mut started = Vec::new();
    for done in 0..=steps.len() {
        if done > 0 {
            worked(run(&engine, &steps[done - 1..done]).await);
        }
        // The power goes, and comes back.
        let before = standing(&engine, name).await;
        worked(run(&engine, &[command(&["stop", "--time", "0", &current, &next])]).await);
        let boot = ["start", "--all", "--filter", filter, "--filter", &label];
        worked(run(&engine, &[command(&boot)]).await);
        let mut running: Vec<String> = standing(&engine, name)
            .await
            .into_iter()
            .filter(|container| container.running)
            .map(|container| container.name.replace(name, "s"))
            .collect();
        running.sort();
        started.push(running);
        // As it was, for the next step.
        worked(run(&engine, &[command(&["stop", "--time", "0", &current, &next])]).await);
        for container in before.iter().filter(|container| container.running) {
            worked(run(&engine, &[command(&["start", &container.name])]).await);
        }
    }
    clear(&engine, name, &[&volume]).await;

    println!("{started:?}");
    assert!(started.iter().all(|running| running.len() <= 1), "{started:?}");
    assert_eq!(started[0], ["s-db"]);
    // Before Podman 6 the new one starts as soon as its policy says so, since then only after it
    // ran once. Whoever goes on with the deploy starts it, or the old one, when nothing runs.
    assert!(started[2].is_empty(), "the old one was stopped for good");
    assert_eq!(started[4], ["next.s-db"]);
}

async fn page_after_start() -> String {
    for _ in 0..50 {
        let page = page();
        if !page.trim().is_empty() {
            return page;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("nobody answers");
}

#[tokio::test]
#[ignore]
async fn a_container_whose_image_and_settings_stay_is_recognised() {
    let engine = common::engine();
    let name = "rizzy-probe-rollout-same";
    let yaml = "services: {web: {image: ALPINE, command: sleep 600, environment: {A: b}}, pinned: {image: ALPINE, command: sleep 600}}";
    let mut stack = stack(&engine, name, yaml);
    clear(&engine, name, &[]).await;
    worked(deploy(&engine, &stack).await);
    let old = standing(&engine, name).await;
    let placed: Placement = stack
        .services
        .iter()
        .map(|service| {
            let container = stack.container_name(&service.name);
            let placed = Placed {
                id: old.iter().find(|old| old.name == container).unwrap().id.clone(),
                settings: stack.settings_of(&service.name).unwrap(),
            };
            (service.name.clone(), placed)
        })
        .collect();

    // By name and by ID, which the engines spell differently.
    let id = old[0].image_id.clone();
    stack.pin_some(&BTreeMap::from([("pinned".to_owned(), id)])).unwrap();
    let images = engine.image_ids(&stack.image_references()).await.unwrap();
    println!("{images:?}");
    let known = Known {
        old: &old,
        placed: &placed,
        images: &images,
        only: None,
    };
    assert!(Rollout::plan(&stack, &known).is_empty());
    let nothing = engine
        .image_ids(&["localhost/rizzy-probe-rollout:none".into()])
        .await
        .unwrap();
    assert!(nothing.is_empty());

    clear(&engine, name, &[]).await;
}

#[tokio::test]
#[ignore]
async fn a_trial_runs_where_nobody_asks_for_it() {
    let engine = common::engine();
    let name = "rizzy-probe-rollout-trial";
    let of = |says: &str, end: &str| {
        let page = page_of_variable(end);
        stack(
            &engine,
            name,
            &format!(
                "services: {{web: {{image: ALPINE, command: {page}, environment: {{SAYS: {says}}}, ports: ['127.0.0.1:28132:80']}}, asker: {{image: ALPINE, command: sleep 600}}}}"
            ),
        )
    };
    clear(&engine, name, &[]).await;
    worked(deploy(&engine, &of("old", "")).await);
    let asker = format!("{name}-asker");
    let started = |trial: &Trial| BTreeMap::from([("web".to_owned(), trial.container.clone())]);
    let watch = Duration::from_secs(1);

    let good = of("new", "");
    let old = standing(&engine, name).await;
    let rollout = Rollout::plan(
        &good,
        &Known {
            old: &old,
            placed: &Placement::new(),
            images: &BTreeMap::new(),
            only: None,
        },
    );
    assert!(
        rollout
            .changes
            .iter()
            .all(|change| change.rehearsal == Rehearsal::Wanted)
    );
    let trial = Trial::of(&good, "web").unwrap();
    worked(run(&engine, std::slice::from_ref(&trial.start)).await);
    assert_eq!(engine.stay_up(&good, &started(&trial), watch).await.unwrap(), None);
    assert_eq!(answers(&engine, &asker, "web").await, ["old"]);
    assert_eq!(answers(&engine, &asker, "try-web").await, ["new"]);
    engine.discard(&trial.container).await.unwrap();

    let done = of("new", "exit 0\n");
    let trial = Trial::of(&done, "web").unwrap();
    worked(run(&engine, std::slice::from_ref(&trial.start)).await);
    let fallen = engine.stay_up(&done, &started(&trial), watch).await.unwrap();
    assert!(
        fallen
            .unwrap()
            .reason
            .starts_with("ended by itself with code 0 on its trial")
    );
    engine.discard(&trial.container).await.unwrap();

    let bad = of("new", "exit 4\n");
    let trial = Trial::of(&bad, "web").unwrap();
    worked(run(&engine, std::slice::from_ref(&trial.start)).await);
    let begun = std::time::Instant::now();
    let fallen = engine
        .stay_up(&bad, &started(&trial), Duration::from_secs(5))
        .await
        .unwrap();
    println!("{fallen:?} after {:?}", begun.elapsed());
    assert!(fallen.unwrap().reason.starts_with("exited with code 4"));
    assert!(begun.elapsed() < Duration::from_secs(40), "it ends with the last try");
    engine.discard(&trial.container).await.unwrap();
    engine.discard(&trial.container).await.unwrap();
    assert_eq!(answers(&engine, &asker, "web").await, ["old"]);

    clear(&engine, name, &[]).await;
}

/// A neighbour that changes too keeps a trial back until its turn, and still nobody meets a broken
/// /// version. (A container can't just get its alias once it is good: no engine adds one to a
/// container that is on the network already.)
#[tokio::test]
#[ignore]
async fn a_broken_version_answers_no_neighbour() {
    let engine = common::engine();
    let name = "rizzy-probe-rollout-turn";
    let of = |says: &str, end: &str, db: u8| {
        let page = page_of_variable(end);
        stack(
            &engine,
            name,
            &format!(
                "services: {{db: {{image: ALPINE, command: sleep 60{db}, volumes: ['data:/d']}}, web: {{image: ALPINE, command: {page}, environment: {{SAYS: {says}}}, depends_on: [db]}}}}\nvolumes: {{data: {{}}}}"
            ),
        )
    };
    let volume = format!("{name}_data");
    clear(&engine, name, &[&volume]).await;
    worked(deploy(&engine, &of("old", "", 0)).await);

    let bad = of("new", "exit 4\n", 1);
    let old = standing(&engine, name).await;
    let (rollout, made) = create(&engine, &bad, &old).await;
    let turns = rollout.turns(&bad, &old, &made, true);
    worked(run(&engine, &[turns[0].hold.clone(), turns[0].start.clone()].concat()).await);
    let trial = turns[1].trial.as_ref().expect("its neighbours are there now");
    worked(run(&engine, std::slice::from_ref(&trial.start)).await);
    assert_eq!(answers(&engine, &format!("next.{name}-db"), "web").await, ["old"]);
    let started = BTreeMap::from([("web".to_owned(), trial.container.clone())]);
    let fallen = engine.stay_up(&bad, &started, Duration::from_secs(1)).await.unwrap();
    assert!(fallen.is_some());

    let alias = ["network", "connect", "--alias", "other", name, &format!("{name}-web")];
    assert!(run(&engine, &[command(&alias)]).await.is_err());

    clear(&engine, name, &[&volume]).await;
}

/// The hub dies while it stops a container that takes its time.
#[tokio::test]
#[ignore]
async fn a_container_whose_stop_was_killed_can_be_brought_back_and_set_aside() {
    let engine = common::engine();
    if engine.runtime() == Runtime::Docker {
        return; // Its daemon goes on with the stop by itself.
    }
    let name = "rizzy-probe-rollout-stopping";
    let of = |seconds: u32| {
        stack(
            &engine,
            name,
            &format!(
                "services: {{web: {{image: ALPINE, command: sleep {seconds}, volumes: ['data:/d']}}}}\nvolumes: {{data: {{}}}}"
            ),
        )
    };
    let volume = format!("{name}_data");
    let web = format!("{name}-web");
    clear(&engine, name, &[&volume]).await;
    worked(deploy(&engine, &of(600)).await);
    let cut_off = async || {
        // `sleep` as a container's first process ignores SIGTERM.
        let mut stop = tokio::process::Command::new("podman")
            .args(["stop", &web])
            .spawn()
            .unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        stop.kill().await.unwrap();
        let now = one(&engine, &web).await;
        assert!(now.stopping && now.running && !now.up, "{now:?}");
        now
    };

    let now = cut_off().await;
    worked(run(&engine, &return_steps(&now, name, &now.restart, true, false)).await);
    let back = one(&engine, &web).await;
    assert!(back.up && back.id == now.id, "{back:?}");

    cut_off().await;
    worked(deploy(&engine, &of(601)).await);
    let new = one(&engine, &web).await;
    assert!(new.up && new.id != now.id, "{new:?}");

    clear(&engine, name, &[&volume]).await;
}

/// Podman says `exited` of a container that keeps failing for the moments between two tries, and a
/// deploy may have seen it in one of them.
#[tokio::test]
#[ignore]
async fn a_container_that_keeps_failing_rests_once_it_is_set_aside() {
    let engine = common::engine();
    let name = "rizzy-probe-fx-ops-rollout-failing";
    let volume = format!("{name}_data");
    let db = format!("{name}-db");
    let mut between = 0;
    for restart in ["on-failure", "always"].into_iter().cycle().take(20) {
        clear(&engine, name, &[&volume]).await;
        let failing = shell("sleep 0.2; exit 1");
        let stack = stack(
            &engine,
            name,
            &format!(
                "services: {{db: {{image: ALPINE, command: {failing}, restart: {restart}, volumes: ['data:/d']}}}}\nvolumes: {{data: {{}}}}"
            ),
        );
        worked(deploy(&engine, &stack).await);
        let mut seen = one(&engine, &db).await;
        for _ in 0..100 {
            if !seen.up {
                break;
            }
            seen = one(&engine, &db).await;
        }
        between += u32::from(!seen.up);

        worked(run(&engine, &hold_steps(&seen, name, true)).await);
        let mut look = Standstill::of(&engine, name).among(vec![seen.id.clone()]).at_a_glance();
        assert!(look.moving().await.unwrap().is_empty(), "{restart}");
        let rests = one(&engine, &db).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let still = one(&engine, &db).await;
        assert!(!rests.running && !still.running && still.restart == "no", "{still:?}");
    }
    clear(&engine, name, &[&volume]).await;
    println!("seen between two tries {between} times of 20");
    // Docker says `restarting` there, which is a state of its own.
    assert!(between > 0, "the moment this is about never came");
}

#[tokio::test]
#[ignore]
async fn a_paused_or_crashing_container_can_be_set_aside() {
    let engine = common::engine();
    let name = "rizzy-probe-rollout-odd";
    let of = |tag: u8| {
        stack(
            &engine,
            name,
            &format!(
                "services: {{paused: {{image: ALPINE, command: sleep 60{tag}, volumes: ['a:/d']}}, crashing: {{image: ALPINE, command: 'false', volumes: ['b:/d']}}}}\nvolumes: {{a: {{}}, b: {{}}}}"
            ),
        )
    };
    let volumes = [format!("{name}_a"), format!("{name}_b")];
    let volumes = [volumes[0].as_str(), volumes[1].as_str()];
    clear(&engine, name, &volumes).await;
    worked(deploy(&engine, &of(0)).await);
    worked(run(&engine, &[command(&["pause", &format!("{name}-paused")])]).await);
    let old = standing(&engine, name).await;
    println!("{old:#?}");
    assert!(old.iter().all(|container| container.running && !container.up));

    worked(deploy(&engine, &of(1)).await);
    let now = one(&engine, &format!("{name}-paused")).await;
    assert!(now.running && !now.paused);

    clear(&engine, name, &volumes).await;
}
