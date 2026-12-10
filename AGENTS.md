# Working on atl

Unofficial personal Atlassian Cloud CLI, written in Rust. Start here; read only
files relevant to the task, not the entire repository. For usage, see
[README.md](README.md). For a caller contract, run `atl tools list`, then
`atl tools describe <OPERATION>`; both work offline without credentials.

## Task routing

| Task | Read/change | Focused tests |
| --- | --- | --- |
| Arguments, help, executable identity | `Cargo.toml`, `src/cli.rs`, product `cli.rs` modules, `src/main.rs` | `tests/cli.rs` |
| Catalog, operation contracts, examples | `src/discovery.rs`, product `discovery.rs` and CLI modules | `tests/cli.rs` |
| Configuration, saved credentials, login or input validation | `src/config.rs`, `src/credentials.rs`, `src/auth.rs`, `src/input.rs`, product `prepare`, runner ordering in `src/lib.rs` | Inline config/storage/input tests, `tests/auth.rs`, affected product tests |
| HTTP, authentication, tenant discovery | `src/http.rs`; Bitbucket transport in `src/bitbucket.rs` | Affected product tests and `src/tests/mod.rs` |
| Jira issues, metadata, comments or transitions | `src/jira.rs`, `src/jira/` | `cargo test --locked --lib jira::`, legacy callers in `src/tests/mod.rs` |
| Bitbucket repositories, branches, PRs, comments or pipelines | `src/bitbucket.rs`, `src/bitbucket/` | `cargo test --locked --lib bitbucket::` |
| Confluence spaces, search, pages or comments | `src/confluence.rs`, `src/confluence/` | `cargo test --locked --lib confluence::` |
| JSON envelopes, human rendering or failure semantics | `src/output.rs`, `src/human.rs`, affected workflows | Inline renderer tests, `tests/cli.rs`, affected product tests |

## Boundaries

- Implemented product operations cover essential Jira issues/search/metadata/users/
  comments/transitions; Bitbucket repositories/branches/PRs/comments and read-only
  pipelines; Confluence spaces/search/pages/footer and inline comments.
  No delete/approve/merge commands, Jira Agile management, fork PR creation,
  pipeline trigger/stop, generic HTTP passthrough, or screen/field transition support.
  Do not advertise placeholders.
- Product command enums and extended operation contracts live with their product,
  not in the root CLI. Discovery lists only implemented product operations;
  `tools describe` uses catalog names and is not a live permission check.
- Keep catalog summaries shared with describe. When changing a contract, update
  its metadata, affected callers and existing assertions.
- `main` parses and prints; `lib::run` handles discovery before configuration or
  HTTP construction. Product `prepare` validates and caches explicit files once
  before credential resolution/network. Never reread a file while executing.
- Preserve native Jira ADF and Confluence storage/ADF. Do not silently convert
  Markdown into a native rich-text representation. Field/create metadata, account
  identifiers, comment parent/type and version expectations are caller-visible.

## Safety invariants

- Default: one JSON object plus newline on stdout, regardless of TTY. Global
  `--human` selects readable stdout without changing behavior or exit codes.
  Interactive `auth login` prompts use the terminal; help/version are plain text.
  Human errors retain attempted-write observations and never imply an uncertain
  POST was verified. Escape untrusted terminal controls in human output.
  Do not echo submitted arguments or provider error bodies in errors; tokens and
  Authorization values must never enter diagnostics or auth status output.
- Credential precedence: flags (site/email), product environment
  (`JIRA_*`/`CONFLUENCE_*`/`BITBUCKET_*`), product saved file
  (`jira-credentials.env`/`confluence-credentials.env`/`bitbucket-credentials.env`),
  falling back to shared `ATLASSIAN_*` and `credentials.env` when unset.
  No cwd `.env` loading or shell execution.
  On macOS, login stores tokens in the login Keychain (service `atl`, account =
  absolute credentials file path) and the file holds a `<TOKEN_KEY>_STORE=keychain`
  marker instead of the token. A Keychain token fills the saved-file slot; it is
  read only when no higher-precedence token exists (never under complete env),
  and a missing, locked or denied item fails closed. Legacy plaintext token lines
  still load and report `token_storage:"file"`; reads never migrate. Other
  platforms keep plaintext tokens. Files: Unix directory 0700/file 0600, no
  symlinks. Unit tests use a `cfg(test)` in-memory keychain; integration tests
  must never reach the real Keychain.
  Login is local-only, terminal-only and atomically replaces validated credentials.
  Bitbucket resolves email/token without requiring or validating the Jira site.
  It uses Basic auth only on individual api.bitbucket.org requests; Jira and
  Confluence auth remain scoped to api.atlassian.com.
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
- New writes use method-neutral write_* observations; existing transition and PR
  creation/reply contracts retain post_*. Exactly one POST/PUT; no delete methods.
  Known-ID updates get one readback even after failed/uncertain writes, but an
  observed match after a failed write is not verified success. New-resource writes
  require a documented successful response with a usable ID before readback.
- Confluence page updates require a fresh matching expected version and request
  version+1; never force, retry, silently move a page or change its space. Inline
  comment creation requires explicit selection/occurrence metadata. Replies bind
  to their observed footer/inline parent and page.
- PR diffs use constructed repository hash-comparison endpoints, not redirecting
  PR links. Pipeline logs may use an explicit byte range and preserve partial
  metadata. Redirecting logs fail closed; do not fetch signed/storage response URLs.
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
