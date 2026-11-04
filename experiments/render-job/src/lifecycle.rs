//! Pure admission accounting, not an OS sandbox or an output validator.
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    InputBytes,
    OutputBytes,
    LogBytes,
    Pages,
}
impl Resource {
    fn index(self) -> usize {
        match self {
            Self::InputBytes => 0,
            Self::OutputBytes => 1,
            Self::LogBytes => 2,
            Self::Pages => 3,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub log_bytes: u64,
    pub pages: u64,
    pub deadline: Duration,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    BudgetExceeded(Resource),
    CounterOverflow(Resource),
    Deadline,
    ClockRegression,
    Cancelled,
    EngineFailed,
    CleanupUnconfirmed,
    InvalidTransition,
}
/// Scheduling/result state only. Rejected does NOT attest that processes stopped;
/// the external supervisor retains cleanup responsibility after every failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Running,
    StopRequired,
    AwaitingCleanup,
    ReadyForOutputValidation,
    Rejected,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Success,
    Failure,
}
/// Caller-supplied supervisor evidence, NOT independently verified by this core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cleanup {
    Confirmed,
    Unconfirmed,
}

#[derive(Debug)]
pub struct JobGuard {
    limits: Limits,
    used: [u64; 4],
    elapsed: Duration,
    phase: Phase,
    first_failure: Option<Failure>,
}
impl JobGuard {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            used: [0; 4],
            elapsed: Duration::ZERO,
            phase: Phase::Running,
            first_failure: None,
        }
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn first_failure(&self) -> Option<Failure> {
        self.first_failure
    }
    pub fn used(&self, resource: Resource) -> u64 {
        self.used[resource.index()]
    }
    fn fail(&mut self, failure: Failure) -> Failure {
        let first = *self.first_failure.get_or_insert(failure);
        self.phase = match self.phase {
            Phase::Running | Phase::StopRequired => Phase::StopRequired,
            _ => Phase::Rejected,
        };
        first
    }
    fn clock(&mut self, elapsed: Duration) -> Result<(), Failure> {
        if elapsed < self.elapsed {
            return Err(self.fail(Failure::ClockRegression));
        }
        self.elapsed = elapsed;
        if elapsed >= self.limits.deadline {
            return Err(self.fail(Failure::Deadline));
        }
        Ok(())
    }
    /// Check between operations. A caller must drive this from a monotonic clock.
    pub fn tick(&mut self, elapsed: Duration) -> Result<(), Failure> {
        if matches!(
            self.phase,
            Phase::ReadyForOutputValidation | Phase::Rejected
        ) {
            return Err(self.fail(Failure::InvalidTransition));
        }
        self.clock(elapsed)?;
        match self.first_failure {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
    /// Reserve BEFORE allocating/reading/writing. Charges are cumulative, never refunded.
    /// Does not constrain a foreign engine's independent allocations or writes.
    pub fn admit(
        &mut self,
        resource: Resource,
        amount: u64,
        elapsed: Duration,
    ) -> Result<(), Failure> {
        if self.phase != Phase::Running {
            return Err(self.fail(Failure::InvalidTransition));
        }
        self.clock(elapsed)?;
        let i = resource.index();
        let next = self.used[i]
            .checked_add(amount)
            .ok_or_else(|| self.fail(Failure::CounterOverflow(resource)))?;
        let cap = [
            self.limits.input_bytes,
            self.limits.output_bytes,
            self.limits.log_bytes,
            self.limits.pages,
        ][i];
        if next > cap {
            return Err(self.fail(Failure::BudgetExceeded(resource)));
        }
        self.used[i] = next;
        Ok(())
    }
    pub fn cancel(&mut self, elapsed: Duration) -> Result<(), Failure> {
        if matches!(
            self.phase,
            Phase::ReadyForOutputValidation | Phase::Rejected
        ) {
            return Err(self.fail(Failure::InvalidTransition));
        }
        let _ = self.clock(elapsed);
        Err(self.fail(Failure::Cancelled))
    }
    /// Exit is not cleanup: success cannot authorize output acceptance.
    pub fn observe_exit(&mut self, exit: Exit, elapsed: Duration) -> Result<(), Failure> {
        if !matches!(self.phase, Phase::Running | Phase::StopRequired) {
            return Err(self.fail(Failure::InvalidTransition));
        }
        let _ = self.clock(elapsed);
        if exit == Exit::Failure {
            self.fail(Failure::EngineFailed);
        }
        self.phase = Phase::AwaitingCleanup;
        match self.first_failure {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
    /// Only a real supervisor may supply Confirmed. This enum is not proof or a capability.
    /// ReadyForOutputValidation is an internal scheduling state, never a publication permit.
    pub fn observe_cleanup(&mut self, cleanup: Cleanup, elapsed: Duration) -> Result<(), Failure> {
        if self.phase != Phase::AwaitingCleanup {
            return Err(self.fail(Failure::InvalidTransition));
        }
        let _ = self.clock(elapsed);
        if cleanup == Cleanup::Unconfirmed {
            self.fail(Failure::CleanupUnconfirmed);
        }
        if let Some(e) = self.first_failure {
            self.phase = Phase::Rejected;
            Err(e)
        } else {
            self.phase = Phase::ReadyForOutputValidation;
            Ok(())
        }
    }
}
