use laravel::prelude::*;

use crate::support::catalog::T3_CODE;

/// T3 Code had a page of its own here. It is looked after with the other apps now.
pub async fn index() -> Redirect {
    Redirect::to(format!("/apps/{}", T3_CODE.key))
}
