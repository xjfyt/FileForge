# Linux resource-control observations (synthetic only)

**Not a sandbox, parser backend, or production launcher. Untrusted documents
must not be processed with this experiment.** The negative control deliberately
proves that a child can read a host file despite resource limits and a scrubbed
environment. RLIMITs and process groups cannot prevent filesystem access,
network access, namespace/process escape, or hostile descendant survival.

This standalone experiment changes neither FileForge's product capabilities nor
its existing strict refusal. It is outside the Rust workspace and has no parser,
renderer, arbitrary command, input-document, or output-publication API. It uses
only fixed original synthetic Python snippets, the standard library, and the
already installed `/usr/bin/python3`. It installs nothing, requests no elevation,
and makes no namespace, mount, network, seccomp, or cgroup setup attempts.

## Reproduce

Linux with existing `/usr/bin/python3` is required. Run from the repository root:

```sh
python3 -m unittest discover -s experiments/linux-resource-controls -v
python3 -O -m unittest discover -s experiments/linux-resource-controls -v
python3 experiments/linux-resource-controls/probe.py --run-original-synthetic-only
```

A successful **diagnostic** prints JSON but deliberately exits **78** (`EX_CONFIG`),
not 0. Its `strict_status` remains `sandbox_unavailable` and
`untrusted_documents_allowed` is always false. An observation/setup failure
returns 1 with an error type, never a successful launch permit. Missing explicit
synthetic opt-in returns argparse status 2. No real file contents, user paths,
credentials, or arbitrary environment values are stored in reports.

The tests execute the resource observations only on Linux with the installed
interpreter; other platforms explicitly skip those tests. A guard test proves
non-Linux refusal before any child launch. Skips are **not platform acceptance**.
The mocked failed-observation test is Linux-only because it imports Linux's
resource module. No Windows/macOS resource guarantee is implied.

## What the tests establish

- A 64 MiB `RLIMIT_AS` rejects a fixed 128 MiB allocation with `MemoryError`.
  This is per-process virtual address space, **not aggregate memory, RSS or swap**.
- A 4096-byte `RLIMIT_FSIZE` caps one synthetic regular file; the subsequent write
  reports `EFBIG`. This is **not total output, inode, tmpfs or disk usage control**.
- An explicitly inheritable synthetic pipe is not inherited with `close_fds`.
  This checks that pipe, not all future descriptor types or privileged paths.
- The fixed child's environment contains only `LANG` and `PATH`.
- A 0.2-second deadline kills the owned synthetic process group and reaps its
  leader. The exact observed time varies with scheduling; it is not a hard
  real-time promise. No detached, double-forked, `setsid`, or malicious descendants
  are created. **No hostile descendant or supervisor-death guarantee is tested.**
- A finite 64 KiB synthetic log producer triggers termination after an 8 KiB
  budget. Parent-retained bytes stay at or below 8 KiB. Observation can overshoot
  by one 4 KiB read chunk before termination; kernel pipe buffers and child-side
  allocations are outside this storage limit. Both output pipes are watched,
  although this fixture writes only stdout. This is not a complete log-pump or
  malicious I/O acceptance suite.
- **Required negative control:** the resource-limited, environment-scrubbed child
  reads a sentinel created by this test in its own disposable host temporary
  directory. The report records only the boolean result, never its path or
  contents. This means filesystem isolation is absent. If that observation
  changes, the probe fails for investigation; it does not promote itself to a
  sandbox.

Temporary files are test-owned and cleaned on ordinary completion/error. Leader
cleanup is in `finally` blocks. This does not prove cleanup after supervisor
SIGKILL, machine failure, hostile process behavior, or an unkillable kernel task.
`capture_output` is used only for fixed tiny trusted snippets, never an unbounded
parser. The `preexec_fn` resource setup is single-threaded experimental code; do
not transplant it into a threaded production service.

`observed.json` records one Linux x86_64 run on 2026-11-04. It is a historical
observation, not a transferable capability token. Fourteen normal and fourteen
optimized-Python tests passed for this experiment. Two fault-injection tests cover selector initialization and partial-registration
failures after child startup, asserting leader reaping and pipe/selector cleanup.
No test ran a document parser or converter.

## Isolation blockers observed separately

The existing [read-only strict diagnostics](../linux-sandbox/README.md) remain
separate. Current evidence included no accessible cgroup v2 mount/delegation,
zero effective/permitted capabilities, inherited `NoNewPrivs=1`, and inherited
`Seccomp=2` with an unknown filter policy. Do not credit that unknown filter as
FileForge containment.

A **single prior** document-free probe of installed bubblewrap 0.12.0 attempted
user/PID/network/IPC/UTS isolation, read-only system runtime mounts, a new proc/dev,
private temporary directory, capability dropping and environment cleanup. It
failed before executing its Python payload, with exit 1:

```text
bwrap: loopback: Failed to create NETLINK_ROUTE socket: Operation not permitted
```

The precise source of the denial was not established. The experiment does not
rerun bubblewrap, drop its network isolation, try another launcher route around
the denial, remount a hidden cgroup tree, or change host security settings. Earlier
namespace-creation success does not establish successful confinement setup.
There is intentionally no executable reproduction of the denied setup here.

## Next acceptance boundary

A separately authorized, appropriately provisioned Linux environment and a real
reviewed launcher remain required for aggregate resource enforcement, a minimal
filesystem view, network/IPC isolation, descriptor confinement, seccomp policy,
whole-descendant ownership, parent-death behavior, bounded staging and output
publication. Configure and verify per-job cgroup memory/swap/PID controls before
untrusted input reaches a parser. Resource-setting/placement failure must never
fall back to this diagnostic code.

For PPTX specifically, explicit Impress import/export filters prevent the
observed Writer fallback for one fake PPTX sample, but do not supply type
validation or containment. This experiment intentionally does not launch
LibreOffice or any other parser to test that claim. See the separate
[LibreOffice backend POC](../libreoffice-backend-poc/README.md).

Primary references:

- [Kernel cgroup v2](https://docs.kernel.org/admin-guide/cgroup-v2.html)
- [Kernel seccomp: not a complete sandbox](https://docs.kernel.org/userspace-api/seccomp_filter.html)
- [Bubblewrap's policy-dependent scope](https://github.com/containers/bubblewrap)

## CI scope

`Rust CI` has a separate `synthetic-resource-controls-linux` job on ubuntu-22.04.
It requires the already installed `/usr/bin/python3`, then runs the entire suite
in normal and optimized mode. Any failed test, skipped test, expected failure, or discovery of fewer
than the current fourteen controls fails the job. The CLI's expected refusal
status 78 is checked by the suite, not discarded with an ignored shell error.
The CI job returning zero means its negative controls passed, not that strict
execution became available.

The job performs no installation, elevation, bubblewrap call, namespace or network
setup, real-engine execution, document parsing or artifact upload. It respects
runner restrictions: unsupported observations fail for investigation rather than
being weakened or skipped. This new configuration still needs an exact-commit
hosted run; it does not assert that every GitHub runner supports the observations.
It is not six-platform product acceptance or a production sandbox certification.
