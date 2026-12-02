# AUD-02 Corrective Remediation — Allowlist Rootfs Construction & Mount Topology Verification

**Audit Finding:** `AUD-02` — Root filesystem isolation could silently tolerate mount/umount errors, failed to enforce bounded read-only mount topology (`/`, `/tmp` with `noexec,nosuid,nodev`, `/dev/{null,zero,urandom}`, `/proc/sys` RO mask), and lacked `/proc/self/mountinfo` verification.

---

## 1. Root Cause Eliminated

Host-filesystem leakage or writable escape vectors inside the Linux mount namespace arise when allowlist bind mounts, `/dev` device nodes, `pivot_root` detachment (`umount2("/.pivot_old")`), or read-only remounts ignore kernel return codes or skip post-pivot verification against kernel state.

## 2. Implemented Code Changes

1. **Path Allowlist & `mountinfo` Verifier ([`security_checks.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/security_checks.rs#L98-L195)):**
   - Added `validate_allowlist_path()` rejecting non-absolute paths and traversal components (`ParentDir`/`CurDir`).
   - Added `MountInfoEntry`, `parse_mountinfo()`, and `verify_mountinfo_topology()` verifying:
     - `/.pivot_old` is completely absent from active mounts,
     - `/` is mounted as `tmpfs` with `ro`,
     - `/tmp` is `tmpfs` with `noexec,nosuid,nodev`,
     - `/proc` is mounted `proc` and `/proc/sys` is masked `ro`,
     - requested allowlisted runtime shared objects (`ro_libs`) are mounted cleanly.
2. **Tier 1 Rootfs Setup ([`syntra_sandbox_supervisor.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/bin/syntra_sandbox_supervisor.rs#L401-L555)):**
   - Verifies host `/dev/{null,zero,urandom}` are character devices (`is_char_device()`) before bind-mounting with `MS_BIND | MS_NOSUID | MS_NOEXEC`.
   - Copies the candidate binary to `/candidate/bin` and enforces `chmod 0o555`.
   - Canonicalizes and validates every `ro_lib` path via `validate_allowlist_path()` prior to read-only bind mounting (`MS_BIND | MS_RDONLY | MS_NODEV | MS_NOSUID`).
   - Propagates every error from `pivot_root`, `chdir("/")`, `umount2("/.pivot_old", MNT_DETACH)`, `remove_dir("/.pivot_old")`, `/proc` + RO `/proc/sys` mount, and final `MS_REMOUNT | MS_RDONLY | MS_NOSUID | MS_NODEV` on `/`.
   - Reads `/proc/self/mountinfo` inside the pivoted namespace and enforces `verify_mountinfo_topology(&mountinfo, &ro_refs)` before permitting candidate `execve`.
3. **Failure Propagation ([`linux.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/platform/linux.rs#L329-L331)):**
   - Maps `setup_error=rootfs:` to `fs_mount_isolation` = `VerificationFailed`.

## 3. Verification Status

- **Path Traversal & `mountinfo` Parser/Policy Tests:** **PASS** — `security_checks::tests::test_aud02_mountinfo_topology_validation` verifies rejection of lingering `/.pivot_old`, writable `/`, and non-`noexec` `/tmp`.
- **Native Linux Namespace & `pivot_root` Runtime:** **UNVERIFIED** — Pending execution on a native Linux host with unprivileged user/mount namespaces.
