#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use hub_ops::rollout::{Existing, Known, Placement, Rollout};
use hub_ops::{Containers, Runtime, Stack, Step, Target};

/// The local engine the ignored tests run against: Podman, or Docker with
/// `RIZZY_TEST_RUNTIME=docker`.
pub fn engine() -> Containers {
    let runtime = std::env::var("RIZZY_TEST_RUNTIME")
        .ok()
        .and_then(|name| Runtime::parse(&name))
        .unwrap_or_default();

    Containers::new(Target::Local, runtime)
}

/// One command of the engine as a step.
pub fn command(args: &[&str]) -> Step {
    Step {
        title: args.join(" "),
        args: args.iter().map(|&arg| arg.to_owned()).collect(),
        env: Vec::new(),
        timeout: Duration::from_secs(60),
        may_fail: false,
        wait: None,
    }
}

pub type Done = Result<Vec<(String, String)>, (String, String)>;

/// Runs steps in order until one that may not fails, and answers with the title and output of
/// each, or of the one that failed.
pub async fn run(engine: &Containers, steps: &[Step]) -> Done {
    let mut done = Vec::new();
    for step in steps {
        match engine.step(step).await {
            Ok(output) => done.push((step.title.clone(), output)),
            Err(_) if step.may_fail => {}
            Err(error) => return Err((step.title.clone(), error.to_string())),
        }
    }

    Ok(done)
}

/// The stack's containers as they stand.
pub async fn standing(engine: &Containers, stack: &str) -> Vec<Existing> {
    engine.stack_standing(stack).await.unwrap()
}

/// Makes the new container of every service and answers with them, not one of them started.
pub async fn create(engine: &Containers, stack: &Stack, old: &[Existing]) -> (Rollout, Vec<Existing>) {
    let rollout = Rollout::plan(
        stack,
        &Known {
            old,
            placed: &Placement::new(),
            images: &BTreeMap::new(),
            only: None,
        },
    );
    for change in &rollout.changes {
        let step = rollout.create_step(stack, &change.service, true).unwrap();
        run(engine, &[step])
            .await
            .unwrap_or_else(|(title, error)| panic!("{title}: {error}"));
    }
    let names: Vec<String> = rollout.new_containers(stack).into_values().collect();
    let new = engine.standing(&names).await.unwrap();
    assert_eq!(names.len(), new.len());

    (rollout, new)
}

/// Replaces every container of the stack, as a deploy from the hub does.
pub async fn deploy(engine: &Containers, stack: &Stack) -> Done {
    let mut done = run(engine, &stack.prepare_steps()).await?;
    done.extend(replace(engine, stack).await?);

    Ok(done)
}

/// `deploy` with the images the machine has.
pub async fn replace(engine: &Containers, stack: &Stack) -> Done {
    let leftovers: BTreeSet<String> = standing(engine, &stack.name)
        .await
        .into_iter()
        .map(|container| container.name)
        .filter(|name| hub_ops::rollout::is_on_trial(name))
        .collect();
    for name in leftovers {
        engine.discard(&name).await.unwrap();
    }
    let setup: Vec<Step> = stack
        .prepare_steps()
        .into_iter()
        .filter(|step| !step.title.starts_with("Pull ") && !step.title.starts_with("Build "))
        .collect();
    run(engine, &setup).await?;
    let old = standing(engine, &stack.name).await;
    let (rollout, new) = create(engine, stack, &old).await;
    let mut done = Vec::new();
    let checked = rollout.checked(stack, &new);
    let mut unproven = BTreeSet::new();
    for turn in rollout.turns(stack, &old, &new, true) {
        if !turn.settled && checked.contains(&turn.service) {
            unproven.insert(turn.service.clone());
        }
        done.extend(run(engine, &turn.waits).await?);
        done.extend(run(engine, &[turn.hold, turn.start].concat()).await?);
    }
    done.extend(run(engine, &rollout.last_waits(stack, &new, &unproven)).await?);
    for change in &rollout.changes {
        let next = rollout.container_of(stack, &change.service);
        let id = &new.iter().find(|container| container.name == next).unwrap().id;
        assert!(
            engine
                .take_over(&stack.container_name(&change.service), id)
                .await
                .unwrap()
        );
    }
    for name in &rollout.dropped {
        engine.discard(name).await.unwrap();
    }

    Ok(done)
}

/// Removes what a test left of a stack, volumes included.
pub async fn clear(engine: &Containers, stack: &str, volumes: &[&str]) {
    let names: Vec<String> = standing(engine, stack)
        .await
        .into_iter()
        .map(|container| container.name)
        .collect();
    let volumes: Vec<String> = volumes.iter().map(|&volume| volume.to_owned()).collect();
    for step in hub_ops::compose::remove_steps(stack, &names, &volumes) {
        let _ = engine.step(&step).await;
    }
}
