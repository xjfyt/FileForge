#!/usr/bin/env bash
set -euo pipefail

job_labels=()
if [[ -n "${CI_JOB_ID:-}" ]]; then
  [[ "$CI_PROJECT_ID" =~ ^[0-9]+$ && "$CI_JOB_ID" =~ ^[0-9]+$ ]]
  job_labels+=("org.fileforge.project=$CI_PROJECT_ID" "org.fileforge.job=$CI_JOB_ID")
fi

if [[ "${1:-}" == cleanup ]]; then
  [[ -n "${CI_JOB_ID:-}" ]]
  containers=$(docker ps -aq --filter "label=${job_labels[0]}" --filter "label=${job_labels[1]}")
  if [[ -n "$containers" ]]; then
    while IFS= read -r container; do
      docker rm -f "$container"
    done <<< "$containers"
  fi
  printf 'FileForge job %s container cleanup complete\n' "$CI_JOB_ID"
  exit
fi

docker_args=(--rm --platform "$FILEFORGE_LINUX_PLATFORM"
  --cpus=4 --memory=8g --memory-swap=8g --pids-limit=512)
if [[ -n "${CI_JOB_ID:-}" ]]; then
  docker_args+=(--label "${job_labels[0]}" --label "${job_labels[1]}")
fi
if [[ -n "${CI_SERVER_TLS_CA_FILE:-}" ]]; then
  docker_args+=(--mount "type=bind,source=$CI_SERVER_TLS_CA_FILE,target=/run/gitlab-ca.pem,readonly"
    -e CI_SERVER_TLS_CA_FILE=/run/gitlab-ca.pem)
fi

# Keep checkouts and Cargo output separate from MiWork's persistent containers.
docker run "${docker_args[@]}" \
  --user "$(id -u):$(id -g)" --volume "$CI_PROJECT_DIR:/work" --workdir /work \
  --tmpfs /tmp:rw,exec,nosuid,nodev,size=2g,mode=1777 \
  -e CI_COMMIT_TAG -e CI_COMMIT_SHA -e CI_JOB_ID -e CI_JOB_TOKEN \
  -e CI_API_V4_URL -e CI_PROJECT_ID -e CI_COMMIT_REF_PROTECTED \
  -e CORE_BUILD_TARGET -e CORE_SIGNING -e CORE_WINDOWS_SIGNING -e CORE_CREATE_GITLAB_RELEASE \
  -e FILEFORGE_RUST_VERSION -e FILEFORGE_PLATFORM -e FILEFORGE_LINUX_IMAGE -e CARGO_BUILD_JOBS -e RUST_TEST_THREADS \
  -e CARGO_HOME=/work/target/gitlab-ci/cargo -e RUSTUP_HOME=/work/target/gitlab-ci/rustup \
  -e TMPDIR=/tmp -e FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1 \
  "$FILEFORGE_LINUX_IMAGE" bash -euo pipefail -c '
    test "$(stat -f -c %T "$TMPDIR")" = tmpfs
    mkdir -p "$CARGO_HOME" "$RUSTUP_HOME"
    export PATH="$CARGO_HOME/bin:/opt/python/cp312-cp312/bin:$PATH"
    if [ "$1" != release ] && ! command -v rustup >/dev/null; then
      curl --proto "=https" --tlsv1.2 -fsS https://sh.rustup.rs -o /tmp/fileforge-rustup.sh
      sh /tmp/fileforge-rustup.sh -y --no-modify-path --profile minimal --default-toolchain none
    fi
    exec python -B scripts/gitlab_build.py "$1"
  ' bash "${FILEFORGE_TASK:-package}"
