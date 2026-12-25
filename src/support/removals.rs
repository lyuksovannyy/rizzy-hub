use laravel::prelude::*;
use laravel::str::Uuid;

/// Where to go once `removed` is gone: back to the list with its search and filters, or to the
/// plain list from the thing's own page, which no longer exists.
pub fn return_to(request: &Request, removed: Uuid, list: Redirect) -> Redirect {
    let removed = removed.to_string();

    match request.header("referer") {
        Some(page) if !page.contains(&removed) => Redirect::back(),
        _ => list,
    }
}
