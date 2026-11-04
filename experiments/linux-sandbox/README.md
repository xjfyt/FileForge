# Linux strict sandbox feasibility experiment

**Not a sandbox implementation or production launcher. Strict stays unavailable.**
This experiment is separate from the root workspace, the production CLI, and the
extraction-supervisor POC. It launches no document parser and reads no document.
Only the read-only diagnostic probe and its tests are implemented. No worker
filesystem, network, memory, descendant, or parent-death guarantee is claimed.

## Run

From the repository root, using the Python standard library only:

```sh
python3 -m unittest discover -s experiments/linux-sandbox -v
python3 experiments/linux-sandbox/probe.py
```

The probe reads bounded `/proc/self/mountinfo` and `/proc/self/status` data, emits
JSON, and deliberately exits **78** (`EX_CONFIG`). Every report says
`sandbox_unavailable`. It does not mount filesystems, modify cgroups/sysctls,
request elevation, install software, probe documents, or use the network.
A visible cgroup mount is an observation, not proof of usable delegation.
There is no launch API or empty launcher stub in this experiment. The diagnostic
report is not an authorization token and cannot enable strict execution. The
existing supervisor keeps its own strict refusal unchanged. This probe is
deliberately **not integrated** into that POC.

## Observed on 2026-11-04

This executor was Linux 6.18.57, x86_64, uid 1000. Read-only inspection found:

- `/proc/self/cgroup` reports `0::/` (membership alone is not delegation).
- `/proc/self/mountinfo` contains **no cgroup2 mount**.
- `/sys/fs/cgroup` is absent, so no per-job `memory.max`, `memory.swap.max`,
  `pids.max`, `cgroup.kill`, or writable delegated subtree is accessible.
- Effective/permitted capabilities are zero; inherited `NoNewPrivs=1`,
  `Seccomp=2`. The inherited filter's policy is unknown and is not credited as
  FileForge containment.
- A single disposable, document-free namespace check succeeded (exit 0):

  ```sh
  /usr/bin/unshare --user --map-root-user --mount --net --pid --fork /usr/bin/true
  ```

  This establishes namespace creation for that command at that time, **not**
  mount confinement, isolation acceptance, or cgroup resource enforcement. Root
  mapping is confined to the child user namespace; no host privilege was gained.
  The read-only Python probe does not rerun this check and reports namespace
  setup as untested by that probe.

The environment blocker is missing accessible cgroup v2 delegation, **not** a
failed namespace syscall. No mount, remount, permission workaround, privileged
helper, or security-setting change was attempted. No host denial was bypassed.
A usable strict backend also remains unimplemented and unvalidated, independently
of this host limitation. Six diagnostic tests passed. They do not
validate sandbox enforcement; destructive adversarial parser tests were not run.

## Proposed launcher sequence, not implemented

This follows [ADR-0002](../../docs/decisions/ADR-0002-extraction-containment.md).
An already-authorized native Linux test environment must expose an appropriate
per-user cgroup v2 delegated subtree. A user/admin provisions it outside this
experiment; do not weaken host controls just to run the tests.

1. Trusted supervisor creates a private per-job cgroup in that delegation. Verify
   actual cgroup2 identity and descriptor-relative ownership; refuse symlinks,
   arbitrary writable directories, or missing controllers. Configure and read
   back memory/swap/pids limits and OOM-group behavior. Reserve overall admission.
2. Spawn a minimal trusted launcher into the cgroup atomically (for example a
   verified `clone3(CLONE_INTO_CGROUP)` path). If using a startup barrier instead,
   only bounded trusted setup may run before placement; no parser, document
   bytes, or descendants may run before successful placement and release. Fail
   closed on every setup error. Parent-death monitoring covers the startup race.
3. Create user/mount/network/PID isolation. Expose only fixed trusted read-only
   worker/runtime files in a new mount root; no host home, cgroup mount, host
   `/proc`, credential directories, or arbitrary runtime search paths. Use no
   temporary filesystem unless necessary, then use a private bounded tmpfs.
   A network namespace alone does not remove inherited sockets or every IPC path.
4. Close all descriptors except explicit IPC pipes (including inherited sockets,
   directory descriptors, namespace handles, and cgroup control descriptors).
   Scrub the environment, set rlimits and `no_new_privs`, drop capabilities,
   install an architecture-checked seccomp allowlist, and prevent namespace and
   mount changes. Deny fork/vfork/clone/clone3 if threads are unnecessary; a
   threaded profile needs separate audited restrictions. Never fall back to an
   unrestricted syscall or launch path. Trusted setup acknowledgement is bounded.
5. Only then receive bounded document bytes using the existing protocol. The
   supervisor handles concurrent bounded pipe I/O, deadline, cancellation, and
   result validation. Start from original synthetic fixtures only.
6. Every exit path kills the entire per-job cgroup when needed, reaps the owned
   processes, checks the cgroup is unpopulated, closes IPC, and removes only
   task-owned state. A separate trusted lifetime guard must act on supervisor
   death; process-group kill and PDEATHSIG on one process do not prove complete
   descendant cleanup. Cleanup failure remains a distinct failure.

A namespace/seccomp-only launcher or `RLIMIT_AS` fallback would not meet this
ADR's aggregate memory/descendant requirements. Do not label it strict.

## Acceptance gates still open

Run each against a real launcher in an authorized native environment, with an
independent external watchdog and original synthetic fixtures. Record attempted,
passed, denied, and not-run separately. Current status for every gate below is
**not run / backend absent**.

- Read/write host and sibling files; symlink traversal; directory-FD escape;
  runtime-path poisoning; abstract/path Unix sockets; IPv4/IPv6 and inherited
  socket/descriptor access. Verify no outside-visible file/network side effects.
- Fork/clone/clone3 and thread variants; setsid/double-fork; namespace recreation;
  capability regain and exec. Prove all descendants stay in the task boundary.
- Memory allocation until kernel limit, swap, CPU loop, process/thread exhaustion,
  tmpfs byte/inode exhaustion, stdout/stderr flooding, and blocked input. Capture
  `memory.events`/`pids.events` evidence, not guesses based on SIGKILL alone.
- Parent death before placement, during setup, and during parsing; launcher death;
  limits/filter/mount setup failure; cgroup placement failure; cancellation racing
  with success; cleanup failure; forced timeout. Verify no parser starts before
  constraints and no descendants or task artifacts survive reported cleanup.
- Run actual DOCX/PDF synthetic happy paths and malformed/compressed-bomb cases
  only after all setup gates. Validate protocol behavior through the existing
  supervisor and preserve strict refusal on hosts missing any prerequisite.

## Sources and interpretation

- [Kernel cgroup v2 documentation](https://docs.kernel.org/admin-guide/cgroup-v2.html)
  describes resource controllers, delegation, and process membership. FileForge
  must verify usable per-job controls rather than infer them from membership.
- [Kernel seccomp documentation](https://docs.kernel.org/userspace-api/seccomp_filter.html)
  explicitly distinguishes syscall filtering from a complete sandbox and requires
  architecture-aware policies. This experiment does not install such a policy.

Safe next steps are to keep strict unavailable here and run a future complete
backend in a separately authorized, properly delegated Linux environment. The
existing trusted-fixture supervisor can continue its protocol tests, but must
not process real user documents as a workaround.
