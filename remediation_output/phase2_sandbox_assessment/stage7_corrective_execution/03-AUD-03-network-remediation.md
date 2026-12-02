# AUD-03 Corrective Remediation — Pure Netlink Namespace Audit (Replacing `/sys/class/net`)

**Audit Finding:** `AUD-03` — Stage 7 checked network namespace isolation by inspecting `/sys/class/net` (which failed open if `/sys` was unmounted or obscured after `pivot_root`) rather than querying kernel network state via Netlink.

---

## 1. Root Cause Eliminated

Checking filesystem paths under `/sys/class/net` after or independently of rootfs setup cannot reliably prove kernel network namespace emptiness. An unmounted `/sys` could trivially appear empty while non-loopback interfaces or active routes persisted in the child's network namespace.

## 2. Implemented Code Changes

1. **Netlink Request Builders & Strict Wire Parsers ([`security_checks.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/security_checks.rs)):**
   - Implemented `build_netlink_getlink_request()`, `build_netlink_getroute_request()`, `parse_netlink_links()`, `parse_netlink_routes()`, and `verify_netlink_isolation()`.
   - Both parsers require an explicit `NLMSG_DONE` trailer, reject `NLMSG_ERROR` messages, and verify that zero non-loopback interfaces and zero active routes exist.
2. **Kernel `AF_NETLINK` Audit Before Seccomp ([`syntra_sandbox_supervisor.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/bin/syntra_sandbox_supervisor.rs#L557-L660)):**
   - Replaced `/sys/class/net` checks with `probe_netlink_isolation()` opening `socket(AF_NETLINK, SOCK_RAW | SOCK_CLOEXEC, NETLINK_ROUTE)`, binding `sockaddr_nl`, running `RTM_GETLINK` and `RTM_GETROUTE` dump exchanges via `netlink_dump_exchange()`, enforcing `links_done && routes_done`, closing `nl_fd`, and validating `verify_netlink_isolation(&links, &routes)` before installing Seccomp-BPF.
3. **Failure Propagation ([`linux.rs`](file:///Users/Topman/Documents/Projects/aether/crates/sandbox/src/platform/linux.rs#L332-L334)):**
   - Maps `setup_error=netlink:` to `net_egress_isolation` = `VerificationFailed`.

## 3. Verification Status

- **Netlink Request Encoding, Wire Parsing & Non-Loopback/Route Rejection:** **PASS** — `security_checks::tests::test_aud03_netlink_wire_parsing_and_fail_closed_checks` passed locally.
- **Native Linux `CLONE_NEWNET` Socket Dump Exchange:** **UNVERIFIED** — Pending execution on a native Linux host.
