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
| Configuration, saved credentials, login or input validation | `src/config.rs`, `src/credentials.rs`, `src/auth.rs`, runner ordering in `src/lib.rs` | Inline config/storage tests, `src/tests/mod.rs`, `tests/auth.rs` |
| HTTP, authentication, tenant discovery | `src/http.rs` | `src/tests/mod.rs` |
| Jira reads or transition workflow | `src/jira.rs` | `src/tests/mod.rs` |
| Bitbucket PR reads, comments, create or reply | `src/bitbucket.rs`, `src/bitbucket/tests.rs`, `src/cli.rs`, account resolution in `src/config.rs` | `cargo test --locked --lib bitbucket::`, `tests/cli.rs` |
| JSON envelopes, human rendering or failure semantics | `src/output.rs`, `src/human.rs`, `src/main.rs`, callers in `src/jira.rs` and `src/bitbucket.rs` | Inline renderer tests, `tests/cli.rs`, `tests/auth.rs`, affected workflow tests |

## Boundaries

- Implemented product operations: Jira issue get, transitions and simple status
  changes; Bitbucket Cloud PR get, paginated comments, same-repository PR creation
  and replies to existing comments. No Confluence, Jira issue create/edit/comment,
  fork PRs, generic HTTP passthrough, or screen/field transition support.
  Do not advertise placeholders.
- Discovery lists only product operations. `tools describe` accepts names from
  that catalog and returns the selected contract, not a live permission check.
- Keep operation summaries in `src/discovery.rs` shared by list and describe.
  When changing a contract, update its metadata, affected callers and assertions.
- `main` parses and prints; `lib::run` routes discovery before configuration or
  HTTP construction. Product argument validation happens before credentials/network.

## Safety invariants

- Default: one JSON object plus newline on stdout, regardless of TTY. Global
  `--human` selects readable stdout without changing behavior or exit codes.
  Interactive `auth login` prompts use the terminal; help/version are plain text.
  Human errors retain attempted-write observations and never imply an uncertain
  POST was verified. Escape untrusted terminal controls in human output.
  Do not echo submitted arguments or provider error bodies in errors; tokens and
  Authorization values must never enter diagnostics or auth status output.
- Credential precedence: flags (site/email), environment, saved `credentials.env`
  in the user configuration directory. No cwd `.env` loading or shell execution.
  Tokens are plaintext on disk: Unix directory 0700/file 0600, no symlinks.
  Login is local-only, terminal-only and atomically replaces validated credentials.
  Bitbucket resolves email/token without requiring or validating the Jira site.
  It uses Basic auth only on individual api.bitbucket.org requests; Jira auth
  remains scoped to api.atlassian.com. No app-password or broader-token fallback.
- HTTPS, certificate verification, origin-scoped per-request authentication,
  no redirects, no retries, ten-second request timeout. Loopback origins and
  shorter timeouts are test-only, not production overrides.
- Preview is the write default. Jira execution freshly checks issue state and
  exactly one available, screenless, fieldless transition, then posts once to
  immutable issue ID. Attempted Jira POSTs always get one readback, even after
  transport failure. Already-at-target is observed state, not proof of a write.
- Bitbucket creation freshly reads both branches; replies read the PR and exact
  nondeleted parent. Send at most one POST. Only confirmed HTTP 201 with a usable
  resource ID permits one constructed readback GET; never follow Location or
  provider links. Unknown created IDs stay unreconciled, never searched/retried.
  Success requires matching contents, not just an observed resource.
- Comment reads return one page, preserving provider pagination/thread/deletion
  metadata. Never silently imply all pages were fetched or follow response links.
- Exit 4 preserves independent POST/readback observations: never auto-retry,
  delete or roll back. Preflight checks are not atomic compare-and-swap.
- `--execute` does not grant user authorization. Live writes need exact separate
  approval. Never change real issues, create PRs or publish comments for test cases.

## Verification

After edits, run the affected target(s):

```sh
cargo test --locked --lib
cargo test --locked --test cli
cargo test --locked --test auth
cargo build --release --locked
./target/release/atl tools list
./target/release/atl tools describe jira.issue.transition
```

Tests use synthetic credentials and loopback HTTP/socket fixtures; no real token
or process-global environment mutation. These tests are not live-write evidence.
Keep examples synthetic. Do not add session logs, private issue payloads, or secrets
as documentation. Preserve unrelated work; no installed-command or PATH changes.
