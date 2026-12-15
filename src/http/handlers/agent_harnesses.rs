use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::agents;

#[laravel::input]
#[validate(authenticated)]
pub struct Choice {
    #[validate(max_items(16))]
    pub harnesses: Vec<String>,
}

/// Sets the coding agents every T3 Code instance installs, and redeploys them all.
pub async fn update(hub: Section<Hub>, Valid(form): Valid<Choice>) -> laravel::Result<Redirect> {
    let message = match agents::choose_harnesses(&hub, &form.harnesses.join(" ")).await? {
        0 => "Saved. Set up T3 Code to use it.".to_owned(),
        1 => "Saved. Redeploying T3 Code with them.".to_owned(),
        count => format!("Saved. Redeploying all {count} T3 Code instances with them."),
    };
    inertia::flash("toast", message)?;

    Ok(Redirect::back())
}
