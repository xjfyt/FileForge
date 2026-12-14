#!/usr/bin/env bash
set -euo pipefail

job_owner=""
if [[ -n "${CI_JOB_ID:-}" ]]; then
  [[ "${CI_PROJECT_ID:-}" =~ ^[0-9]+$ && "$CI_JOB_ID" =~ ^[0-9]+$ ]] || exit 1
  job_owner="org.fileforge.owner=$CI_PROJECT_ID/$CI_JOB_ID"
fi

if [[ "${1:-}" == cleanup ]]; then
  [[ -n "$job_owner" ]] || exit 1
  containers=$(timeout --kill-after=5s 15s docker ps -aq --no-trunc --filter "label=$job_owner")
  if [[ -n "$containers" ]]; then
    while IFS= read -r container; do
      [[ "$container" =~ ^[a-f0-9]{64}$ ]] || exit 1
      timeout --kill-after=5s 45s docker rm -f "$container"
    done <<< "$containers"
  fi
  printf 'FileForge job %s container cleanup complete\n' "$CI_JOB_ID"
  exit
fi

if [[ "$(uname -s)" != Linux ]]; then
  echo 'FileForge Linux jobs must run on a Linux host' >&2
  exit 1
fi

image_id=$(docker image inspect --format '{{.Id}}' "$FILEFORGE_LINUX_IMAGE")
[[ "$image_id" =~ ^sha256:[a-f0-9]{64}$ ]] || exit 1
docker_args=(--rm --init --pull=never --platform "$FILEFORGE_LINUX_PLATFORM"
  --cpus=4 --memory=8g --memory-swap=8g --pids-limit=512)
if [[ -n "$job_owner" ]]; then
  docker_args+=(--label "$job_owner")
fi
if [[ -n "${CI_SERVER_TLS_CA_FILE:-}" ]]; then
  docker_args+=(--mount "type=bind,source=$CI_SERVER_TLS_CA_FILE,target=/run/gitlab-ca.pem,readonly"
    -e CI_SERVER_TLS_CA_FILE=/run/gitlab-ca.pem)
fi

# Keep checkouts and Cargo output separate from MiWork's persistent containers.
if [[ -n "$job_owner" ]]; then
  trap 'bash "$0" cleanup || echo "FileForge owned container cleanup did not finish" >&2; exit 143' TERM INT
fi
docker run "${docker_args[@]}" \
  --user "$(id -u):$(id -g)" --volume "$CI_PROJECT_DIR:/work" --workdir /work \
  --tmpfs /tmp:rw,exec,nosuid,nodev,size=2g,mode=1777 \
  -e CI_COMMIT_TAG -e CI_COMMIT_SHA -e CI_JOB_ID -e CI_JOB_TOKEN \
  -e CI_API_V4_URL -e CI_PROJECT_ID -e CI_COMMIT_REF_PROTECTED \
  -e CORE_BUILD_TARGET -e CORE_SIGNING -e CORE_WINDOWS_SIGNING -e CORE_CREATE_GITLAB_RELEASE \
  -e FILEFORGE_PLATFORM -e FILEFORGE_LINUX_IMAGE -e CARGO_BUILD_JOBS -e RUST_TEST_THREADS \
  -e CARGO_HOME=/work/target/gitlab-ci/cargo -e FILEFORGE_LINUX_IMAGE_ID="$image_id" \
  -e FILEFORGE_PREPARED_RUST=1 \
  -e TMPDIR=/tmp -e FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1 \
  "$image_id" bash -eo pipefail -c '
    test "$(stat -f -c %T "$TMPDIR")" = tmpfs
    test "$(getconf GNU_LIBC_VERSION)" = "glibc 2.28"
    source /opt/miwork-build/environment.sh
    export PATH="/opt/python/cp312-cp312/bin:$PATH"
    exec python -B scripts/gitlab_build.py "$1"
  ' bash "${FILEFORGE_TASK:-package}" &
wait "$!"
