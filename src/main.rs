use std::path::Path;
use std::process::ExitCode;

use app::support::startup;
use laravel::config::Env;

// mimalloc handles a server's many small, short-lived allocations across threads faster than the system allocator...
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    if serving() {
        let problems = startup::check(&Env::from_process(), Path::new("."));

        for warning in &problems.warnings {
            eprintln!("warning: {warning}");
        }
        if !problems.fatal.is_empty() {
            eprintln!("Rizzy Hub can't start yet:");
            for problem in &problems.fatal {
                eprintln!("  - {problem}");
            }
            eprintln!(
                "\nRun `npm run setup` once to prepare everything, or `npm run dev` to set up and start in one go."
            );
            return ExitCode::FAILURE;
        }
    }

    app::configure().run()
}

fn serving() -> bool {
    matches!(std::env::args().nth(1).as_deref(), None | Some("serve"))
}
