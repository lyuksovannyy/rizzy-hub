use hub_ops::{Action, inventory};
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::machines::{self, Machine};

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
    if let Some(reason) = refusal(&container.name, action) {
        inertia::flash("error", reason)?;
        return Ok(Redirect::back());
    }

    match machine.engine.act(&container.id, action).await {
        Ok(()) => inertia::flash("toast", format!("{} {}.", container.name, done(action)))?,
        Err(error) => inertia::flash("error", format!("{} on {}: {error}", container.name, machine.name))?,
    }

    Ok(Redirect::back())
}

/// Why the hub won't do this to a container it can't do without.
fn refusal(name: &str, action: Action) -> Option<String> {
    match action {
        Action::Stop | Action::Remove if inventory::is_hubs_own(name) => Some(format!(
            "{name} is part of Rizzy Hub, so it can't be stopped or removed here."
        )),
        // The container this process runs in: nobody would be left to start it again.
        Action::Restart if name == "rizzy-hub" => Some(format!(
            "{name} can't restart itself. Run `systemctl --user restart rizzy-hub` on its machine."
        )),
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
