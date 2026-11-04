//! Deliberately no extraction CLI: worker entry is called only by a test host.
use fileforge_extraction_supervisor_experiment::{run_anydoc_worker, WORKER_ARG};
fn main() {
    if std::env::args().skip(1).collect::<Vec<_>>() != [WORKER_ARG] {
        eprintln!("Experimental worker only; no product CLI. Strict sandbox unavailable.");
        std::process::exit(2);
    }
    if run_anydoc_worker(std::io::stdin().lock(), std::io::stdout().lock()).is_err() {
        std::process::exit(2);
    }
}
