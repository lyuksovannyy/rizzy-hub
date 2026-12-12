//! Whoever reaches a fresh install first would own it, so creating the first account needs a
//! one-time code printed to the server log.

use std::sync::OnceLock;

static CODE: OnceLock<String> = OnceLock::new();

pub fn code() -> &'static str {
    CODE.get_or_init(|| {
        let code = laravel::str::random(12).to_uppercase();
        tracing::warn!("Rizzy Hub first-run setup code: {code}");
        code
    })
}

pub fn matches(candidate: &str) -> bool {
    let expected = code();

    candidate.trim().eq_ignore_ascii_case(expected)
}
