use hub_ops::Action;
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::targets;

#[laravel::input]
#[validate(authenticated)]
pub struct ContainerAction {
    #[validate(required, one_of("start", "stop", "restart", "remove"))]
    pub action: String,
}

fn parse(action: &str) -> Action {
    match action {
        "start" => Action::Start,
        "stop" => Action::Stop,
        "remove" => Action::Remove,
        _ => Action::Restart,
    }
}

pub async fn store(
    hub: Section<Hub>,
    Params((server, name)): Params<(String, String)>,
    Valid(form): Valid<ContainerAction>,
) -> laravel::Result<Redirect> {
    let (containers, _) = targets::containers(&server, &hub).await?;

    match containers.act(&name, parse(&form.action)).await {
        Ok(()) => inertia::flash("toast", format!("{name}: {} done.", form.action))?,
        Err(error) => inertia::flash("error", error.to_string())?,
    }

    Ok(Redirect::back())
}
