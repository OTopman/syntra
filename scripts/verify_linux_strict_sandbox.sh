#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

EVIDENCE_DIR="$ROOT_DIR/remediation_output/evidence"
EVIDENCE_FILE="$EVIDENCE_DIR/linux_strict_sandbox_acceptance.txt"
mkdir -p "$EVIDENCE_DIR"

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "error: scripts/verify_linux_strict_sandbox.sh must run on Linux." >&2
    exit 1
fi

echo "== Syntra Linux Strict Sandbox Acceptance (FIND-002) ==" | tee "$EVIDENCE_FILE"
{
    echo "Timestamp: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "Kernel: $(uname -a)"
    echo "User: $(id -u):$(id -g) ($(id -un))"
} | tee -a "$EVIDENCE_FILE"

if [[ ! -f /sys/fs/cgroup/cgroup.controllers ]]; then
    echo "error: cgroup v2 unified hierarchy not mounted at /sys/fs/cgroup." | tee -a "$EVIDENCE_FILE" >&2
    exit 1
fi

if ! unshare -Ur true >/dev/null 2>&1; then
    echo "error: unprivileged user namespaces unavailable ('unshare -Ur true' failed)." | tee -a "$EVIDENCE_FILE" >&2
    echo "hint: ensure kernel.unprivileged_userns_clone=1 and AppArmor userns restrictions allow unshare." >&2
    exit 1
fi

CURRENT_CGROUP_REL="$(awk -F: '$1=="0"{print $3}' /proc/self/cgroup || true)"
CGROUP_PATH="/sys/fs/cgroup${CURRENT_CGROUP_REL}"
if [[ ! -w "$CGROUP_PATH" ]]; then
    echo "error: current cgroup path '$CGROUP_PATH' is not writable for cgroup v2 delegation." | tee -a "$EVIDENCE_FILE" >&2
    echo "hint: re-run inside a delegated cgroup scope:" >&2
    echo "  systemd-run --user --scope -p Delegate=yes -- ./scripts/verify_linux_strict_sandbox.sh" >&2
    exit 1
fi

{
    echo "Cgroup v2 path: $CGROUP_PATH (writable)"
    echo "Cgroup controllers: $(cat /sys/fs/cgroup/cgroup.controllers)"
    echo "User namespaces: enabled"
    echo "Seccomp status: $(grep -i '^Seccomp' /proc/self/status || echo unknown)"
} | tee -a "$EVIDENCE_FILE"

echo "Building syntra_sandbox targets..." | tee -a "$EVIDENCE_FILE"
cargo build -p syntra_sandbox --all-targets 2>&1 | tee -a "$EVIDENCE_FILE"

echo "Running Strict mode acceptance tests (SYNTRA_REQUIRE_STRICT_SANDBOX=1)..." | tee -a "$EVIDENCE_FILE"
SYNTRA_REQUIRE_STRICT_SANDBOX=1 cargo test -p syntra_sandbox --all-targets -- --test-threads=1 --nocapture 2>&1 | tee -a "$EVIDENCE_FILE"

echo "PASS: Linux Strict sandbox acceptance verified and recorded to $EVIDENCE_FILE" | tee -a "$EVIDENCE_FILE"

