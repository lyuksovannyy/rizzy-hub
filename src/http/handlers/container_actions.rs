use hub_ops::Action;
use hub_ops::inventory::{self, ContainerDetails};
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::displays::{self, Displays};
use crate::support::guards;
use crate::support::machines::{self, Busy, Machine};

#[laravel::input]
#[validate(authenticated)]
pub struct ContainerAction {
    #[validate(required, one_of("start", "stop", "restart", "remove"))]
    pub action: String,
}

impl ContainerAction {
    fn action(&self) -> Action {
        match self.action.as_str() {
            "start" => Action::Start,
            "stop" => Action::Stop,
            "remove" => Action::Remove,
            _ => Action::Restart,
        }
    }
}

pub async fn store(
    hub: Section<Hub>,
    Params((server, name)): Params<(String, String)>,
    Valid(form): Valid<ContainerAction>,
) -> laravel::Result<Redirect> {
    let machine = Machine::find(&server, &hub).await?;
    let action = form.action();

    // The engine takes an ID, or the start of one, as well as a name: ask it whose that is, and
    // act on exactly that container.
    let container = match machines::answer(machine.engine.detail(&name)).await {
        Ok(container) => container,
        Err(error) => {
            inertia::flash("error", format!("{name} was left as it is: {error}"))?;
            return Ok(Redirect::back());
        }
    };
    let busy = Busy::load().await?.reason(&container.labels).map(str::to_owned);
    if let Some(reason) = refusal(&machine, &container, action).or(busy) {
        inertia::flash("error", reason)?;
        return Ok(Redirect::back());
    }

    let display = Displays::load()
        .await?
        .of(&container.name, &container.image, &container.labels);
    let called = displays::called(&container.name, &display);
    match guards::act(&hub, &machine, &container, action).await {
        Ok(()) => inertia::flash("toast", format!("{called} {}.", done(action)))?,
        Err(error) => inertia::flash("error", format!("{called} on {}: {error}", machine.name))?,
    }

    Ok(Redirect::back())
}

/// Why the hub never does this to a container it can't do without.
pub fn refusal(machine: &Machine, container: &ContainerDetails, action: Action) -> Option<String> {
    let name = &container.name;
    let part = inventory::hubs_part(name, &container.labels)?;

    match (action, part) {
        (Action::Stop | Action::Remove, _) => Some(format!(
            "{name} is part of Rizzy Hub, so it can't be stopped or removed here."
        )),
        // The container this process runs in: nobody would be left to start it again.
        (Action::Restart, "rizzy-hub") if machine.is_hub() => {
            Some("The hub can't restart itself. Run `systemctl --user restart rizzy-hub` on its machine.".into())
        }
        // The hub's units require it, so systemd restarts them along with it.
        (Action::Restart, "rizzy-mariadb") if machine.is_hub() => Some(
            "The hub restarts with its database. Run `systemctl --user restart rizzy-mariadb` on its machine.".into(),
        ),
        _ => None,
    }
}

fn done(action: Action) -> &'static str {
    match action {
        Action::Start => "started",
        Action::Stop => "stopped",
        Action::Restart => "restarted",
        Action::Remove => "removed",
    }
}
