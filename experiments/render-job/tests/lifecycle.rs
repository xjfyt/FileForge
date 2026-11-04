use fileforge_render_job_experiment::lifecycle::*;
use std::time::Duration;
fn t(n: u64) -> Duration {
    Duration::from_millis(n)
}
fn guard() -> JobGuard {
    JobGuard::new(Limits {
        input_bytes: 4,
        output_bytes: 4,
        log_bytes: 4,
        pages: 4,
        deadline: t(10),
    })
}
#[test]
fn cumulative_boundary_and_first_failure_for_every_resource() {
    for r in [
        Resource::InputBytes,
        Resource::OutputBytes,
        Resource::LogBytes,
        Resource::Pages,
    ] {
        let mut g = guard();
        g.admit(r, 2, t(1)).unwrap();
        g.admit(r, 2, t(2)).unwrap();
        assert_eq!(g.admit(r, 1, t(3)), Err(Failure::BudgetExceeded(r)));
        assert_eq!(g.used(r), 4);
        assert_eq!(g.cancel(t(4)), Err(Failure::BudgetExceeded(r)));
        assert_eq!(
            g.observe_exit(Exit::Success, t(5)),
            Err(Failure::BudgetExceeded(r))
        );
        assert_eq!(g.phase(), Phase::AwaitingCleanup);
        assert_eq!(
            g.observe_cleanup(Cleanup::Confirmed, t(6)),
            Err(Failure::BudgetExceeded(r))
        );
        assert_eq!(g.phase(), Phase::Rejected);
    }
}
#[test]
fn success_only_schedules_validation() {
    let mut g = guard();
    g.observe_exit(Exit::Success, t(1)).unwrap();
    assert_eq!(g.phase(), Phase::AwaitingCleanup);
    g.observe_cleanup(Cleanup::Confirmed, t(2)).unwrap();
    assert_eq!(g.phase(), Phase::ReadyForOutputValidation);
    assert_eq!(g.first_failure(), None);
}
#[test]
fn unconfirmed_cleanup_cannot_be_upgraded() {
    let mut g = guard();
    g.observe_exit(Exit::Success, t(1)).unwrap();
    assert_eq!(
        g.observe_cleanup(Cleanup::Unconfirmed, t(2)),
        Err(Failure::CleanupUnconfirmed)
    );
    assert_eq!(
        g.observe_cleanup(Cleanup::Confirmed, t(3)),
        Err(Failure::CleanupUnconfirmed)
    );
    assert_eq!(g.phase(), Phase::Rejected);
}
#[test]
fn out_of_order_events_fail_closed() {
    let mut g = guard();
    assert_eq!(
        g.observe_cleanup(Cleanup::Confirmed, t(1)),
        Err(Failure::InvalidTransition)
    );
    assert_eq!(g.phase(), Phase::StopRequired);
    assert_eq!(
        g.observe_exit(Exit::Success, t(2)),
        Err(Failure::InvalidTransition)
    );
    assert_eq!(
        g.observe_cleanup(Cleanup::Confirmed, t(3)),
        Err(Failure::InvalidTransition)
    );
    assert_eq!(g.phase(), Phase::Rejected);
    let mut g = guard();
    g.observe_exit(Exit::Success, t(1)).unwrap();
    assert_eq!(
        g.observe_exit(Exit::Success, t(2)),
        Err(Failure::InvalidTransition)
    );
    assert_eq!(g.phase(), Phase::Rejected);
}
#[test]
fn deadline_covers_cleanup_and_cannot_reset() {
    let mut g = guard();
    g.tick(t(9)).unwrap();
    assert_eq!(g.tick(t(10)), Err(Failure::Deadline));
    assert_eq!(g.observe_exit(Exit::Success, t(11)), Err(Failure::Deadline));
    assert_eq!(
        g.observe_cleanup(Cleanup::Confirmed, t(12)),
        Err(Failure::Deadline)
    );
    assert_eq!(g.phase(), Phase::Rejected);
    let mut g = guard();
    g.observe_exit(Exit::Success, t(9)).unwrap();
    assert_eq!(
        g.observe_cleanup(Cleanup::Confirmed, t(10)),
        Err(Failure::Deadline)
    );
}
#[test]
fn clock_regression_and_cancel_are_sticky() {
    let mut g = guard();
    g.tick(t(3)).unwrap();
    assert_eq!(
        g.admit(Resource::Pages, 1, t(2)),
        Err(Failure::ClockRegression)
    );
    assert_eq!(g.used(Resource::Pages), 0);
    let mut g = guard();
    assert_eq!(g.cancel(t(0)), Err(Failure::Cancelled));
    assert_eq!(g.observe_exit(Exit::Failure, t(1)), Err(Failure::Cancelled));
    assert_eq!(
        g.observe_cleanup(Cleanup::Unconfirmed, t(2)),
        Err(Failure::Cancelled)
    );
    assert_eq!(g.phase(), Phase::Rejected);
}
#[test]
fn integer_overflow_and_zero_budgets() {
    let mut g = JobGuard::new(Limits {
        input_bytes: u64::MAX,
        output_bytes: 0,
        log_bytes: 0,
        pages: 0,
        deadline: t(10),
    });
    g.admit(Resource::InputBytes, u64::MAX, t(1)).unwrap();
    assert_eq!(
        g.admit(Resource::InputBytes, 1, t(2)),
        Err(Failure::CounterOverflow(Resource::InputBytes))
    );
    let mut g = JobGuard::new(Limits {
        input_bytes: 0,
        output_bytes: 0,
        log_bytes: 0,
        pages: 0,
        deadline: t(10),
    });
    g.admit(Resource::OutputBytes, 0, t(1)).unwrap();
    assert_eq!(
        g.admit(Resource::OutputBytes, 1, t(1)),
        Err(Failure::BudgetExceeded(Resource::OutputBytes))
    );
}
#[test]
fn engine_failure_and_post_exit_admission_reject() {
    let mut g = guard();
    assert_eq!(
        g.observe_exit(Exit::Failure, t(1)),
        Err(Failure::EngineFailed)
    );
    assert_eq!(
        g.observe_cleanup(Cleanup::Confirmed, t(2)),
        Err(Failure::EngineFailed)
    );
    let mut g = guard();
    g.observe_exit(Exit::Success, t(1)).unwrap();
    assert_eq!(
        g.admit(Resource::Pages, 1, t(2)),
        Err(Failure::InvalidTransition)
    );
    assert_eq!(g.phase(), Phase::Rejected);
}

#[test]
fn repeated_cleanup_and_zero_deadline_fail_closed() {
    let mut g = guard();
    g.observe_exit(Exit::Success, t(1)).unwrap();
    g.observe_cleanup(Cleanup::Confirmed, t(2)).unwrap();
    assert_eq!(
        g.observe_cleanup(Cleanup::Confirmed, t(3)),
        Err(Failure::InvalidTransition)
    );
    assert_eq!(g.phase(), Phase::Rejected);
    let mut g = JobGuard::new(Limits {
        input_bytes: 1,
        output_bytes: 1,
        log_bytes: 1,
        pages: 1,
        deadline: Duration::ZERO,
    });
    assert_eq!(g.tick(Duration::ZERO), Err(Failure::Deadline));
}

#[test]
fn exhaustive_short_event_sequences_never_erase_failure() {
    // 7^5 deterministic event sequences, including repeated/invalid transitions.
    for sequence in 0..7_u32.pow(5) {
        let mut code = sequence;
        let mut g = guard();
        let mut first = None;
        for step in 0..5 {
            let time = t(step);
            let _ = match code % 7 {
                0 => g.admit(Resource::OutputBytes, 3, time),
                1 => g.cancel(time),
                2 => g.observe_exit(Exit::Success, time),
                3 => g.observe_exit(Exit::Failure, time),
                4 => g.observe_cleanup(Cleanup::Confirmed, time),
                5 => g.observe_cleanup(Cleanup::Unconfirmed, time),
                _ => g.tick(time),
            };
            code /= 7;
            if first.is_none() {
                first = g.first_failure();
            }
            assert_eq!(g.first_failure(), first);
            if first.is_some() {
                assert_ne!(g.phase(), Phase::ReadyForOutputValidation);
            }
            assert!(g.used(Resource::OutputBytes) <= 4);
        }
    }
}
