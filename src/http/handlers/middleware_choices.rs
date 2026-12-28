use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Middleware, Project};
use crate::support::middlewares::{self, BUILT_IN, Pick};
use crate::support::{authentik, authentik_setup};

/// What a form can put in front of a name: the Authentik installs, with why one can't be used, and the
/// middlewares. Asked for when a dialog opens.
pub async fn index() -> laravel::Result<Json<Value>> {
    let mut installs = Vec::new();
    for install in authentik::installs().await? {
        installs.push(json!({
            "uuid": install.uuid,
            "name": install.name,
            "project": Project::find(install.project_id).await?.map(|project| project.name),
            "blocked": authentik_setup::ready(&install).await?.err(),
        }));
    }
    let built_in = BUILT_IN
        .iter()
        .map(|built_in| choice(&Pick::from(built_in), Some(built_in.summary.to_owned())));
    let own = Middleware::query().order_by(Middleware::name.asc()).get().await?;
    let own = own
        .iter()
        .map(|own| choice(&Pick::from(own), own.rule().as_ref().map(middlewares::summary)));

    Ok(Json(json!({
        "installs": installs,
        "middlewares": built_in.chain(own).collect::<Vec<_>>(),
    })))
}

/// Without a summary its options can't be read, and a name that has it may be closed.
fn choice(pick: &Pick, summary: Option<String>) -> Value {
    json!({
        "value": pick.value,
        "name": pick.name,
        "kind": pick.kind,
        "summary": summary,
        "needs_visitors": middlewares::needs_visitors(&pick.kind),
    })
}
