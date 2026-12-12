use laravel::config::Section;
use laravel::http::{Method, Next, middleware};
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::unlock;

/// Lets a request through only while full access is unlocked, and pushes the idle deadline
/// forward when it does.
#[middleware]
pub async fn require_unlock(hub: Section<Hub>, session: Session, request: Request, next: Next) -> Response {
    let cookie = request.cookie(unlock::COOKIE);

    if unlock::active_until(&session, cookie.as_deref(), &hub).is_some() {
        unlock::touch(&session, &hub);
        return next.run(request).await;
    }

    unlock::revoke(&session);
    if request.method() == Method::GET {
        unlock::remember_intended(&session, request.full_url());
    }

    Redirect::to("/unlock").into_response()
}
