//! Run a bounded list of independent operations and retain one outcome per index.
use fileforge_core::{Error, SCHEMA_VERSION};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Serialize)]
struct Item<T> {
    index: usize,
    report: T,
    #[serde(skip)]
    exit_code: u8,
}

#[derive(Serialize)]
pub(super) struct BatchReport<T> {
    schema_version: &'static str,
    status: &'static str,
    jobs: usize,
    reports: Vec<Item<T>>,
    pub(super) exit_code: u8,
}

impl<T> BatchReport<T> {
    pub(super) fn summary(&self, operation: &str) -> String {
        format!(
            "{}: {} {operation} reports with {} workers; use --json for per-file results",
            self.status,
            self.reports.len(),
            self.jobs
        )
    }
}

pub(super) fn execute<T: Send>(
    inputs: &[PathBuf],
    jobs: usize,
    process: impl Fn(&std::path::Path) -> (T, u8) + Sync,
    item_panic: impl Fn() -> T + Sync,
) -> Result<BatchReport<T>, Error> {
    let next = AtomicUsize::new(0);
    let (mut reports, jobs) = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(jobs);
        for _ in 0..jobs {
            let next = &next;
            let process = &process;
            let item_panic = &item_panic;
            match std::thread::Builder::new().spawn_scoped(scope, move || {
                let mut results = Vec::new();
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(input) = inputs.get(index) else {
                        break;
                    };
                    let (report, exit_code) =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| process(input)))
                            .unwrap_or_else(|_| (item_panic(), 1));
                    results.push(Item {
                        index,
                        report,
                        exit_code,
                    });
                }
                results
            }) {
                Ok(handle) => handles.push(handle),
                Err(err) if handles.is_empty() => {
                    return Err(Error {
                        code: "worker_start_failed",
                        message: format!("could not start a batch worker: {err}"),
                        exit_code: 1,
                    });
                }
                // Started workers can finish the same queue at lower parallelism.
                Err(_) => break,
            }
        }
        let jobs = handles.len();
        let mut reports = Vec::with_capacity(inputs.len());
        let mut worker_failed = false;
        for handle in handles {
            match handle.join() {
                Ok(results) => reports.extend(results),
                Err(_) => worker_failed = true,
            }
        }
        if worker_failed {
            return Err(Error {
                code: "worker_failed",
                message: "a batch worker panicked".into(),
                exit_code: 1,
            });
        }
        Ok((reports, jobs))
    })?;

    reports.sort_unstable_by_key(|item| item.index);
    let successes = reports.iter().filter(|item| item.exit_code == 0).count();
    let (status, exit_code) = if successes == reports.len() {
        ("success", 0)
    } else if successes > 0 {
        ("partial", 5)
    } else if reports.iter().all(|item| item.exit_code == 4) {
        ("failed", 4)
    } else {
        ("failed", 1)
    };
    Ok(BatchReport {
        schema_version: SCHEMA_VERSION,
        status,
        jobs,
        reports,
        exit_code,
    })
}
