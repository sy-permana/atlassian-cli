# Working on atl

Unofficial personal Atlassian Cloud CLI, written in Rust. Start here; read only
files relevant to the task, not the entire repository. For usage, see
[README.md](README.md). For a caller contract, run `atl tools list`, then
`atl tools describe <OPERATION>`; both work offline without credentials.

## Task routing

| Task | Read/change | Focused tests |
| --- | --- | --- |
| Arguments, help, executable identity | `Cargo.toml`, `src/cli.rs`, `src/main.rs` | `tests/cli.rs` |
| Catalog, operation contracts, examples | `src/discovery.rs`, `src/cli.rs`, `src/lib.rs` | `tests/cli.rs`, `src/tests/mod.rs` |
| Configuration or input validation | `src/config.rs`, runner ordering in `src/lib.rs` | Inline config tests, `src/tests/mod.rs` |
| HTTP, authentication, tenant discovery | `src/http.rs` | `src/tests/mod.rs` |
| Jira reads or transition workflow | `src/jira.rs` | `src/tests/mod.rs` |
| JSON envelopes or failure semantics | `src/output.rs`, `src/main.rs`, callers in `src/jira.rs` | Both test targets |

## Boundaries

- Implemented product operations: issue get, transitions list, simple status
  transition. No Confluence, Bitbucket, issue create/edit/comment, generic HTTP
  passthrough, or screen/field transition support. Do not advertise placeholders.
- Discovery lists only product operations. `tools describe` accepts names from
  that catalog and returns the selected contract, not a live permission check.
- Keep operation summaries in `src/discovery.rs` shared by list and describe.
  When changing a contract, update its metadata, affected callers and assertions.
- `main` parses and prints; `lib::run` routes discovery before configuration or
  HTTP construction. Jira argument validation happens before credentials/network.

## Safety invariants

- One JSON object plus newline on stdout; no routine stderr. Help/version are
  plain-text exceptions. Do not echo submitted arguments or provider error bodies
  in errors; token and Authorization values must never enter diagnostics.
- Token is environment-only. HTTPS, certificate verification, origin-scoped
  per-request authentication, no redirects, no retries, ten-second request timeout.
  Loopback origins and shorter timeouts are test-only, not production overrides.
- Preview is the write default. Execution freshly checks issue state and exactly
  one available, screenless, fieldless transition, then posts once to immutable
  issue ID. Attempted POSTs always get one readback, even after transport failure.
- Already-at-target is a successful observed-state noop, not proof of a write.
  Exit 4 preserves independent POST/readback observations: never auto-retry it.
  This workflow is not an atomic compare-and-swap.
- `--execute` does not grant user authorization. Live writes need exact separate
  approval. Never change real issues to manufacture test cases.

## Verification

After edits, run the affected target(s):

```sh
cargo test --locked --lib
cargo test --locked --test cli
cargo build --release --locked
./target/release/atl tools list
./target/release/atl tools describe jira.issue.transition
```

Tests use synthetic credentials and loopback HTTP/socket fixtures; no real token
or process-global environment mutation. These tests are not live-write evidence.
Keep examples synthetic. Do not add session logs, private issue payloads, or secrets
as documentation. Preserve unrelated work; no installed-command or PATH changes.
