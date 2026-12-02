# atl

A personal, **unofficial** Rust CLI for named Atlassian Cloud operations. Not an
Atlassian product or affiliated with or endorsed by Atlassian. JSON-first,
noninteractive, direct REST; no MCP, Python runtime, or generic HTTP passthrough.

Currently supports Jira issue reads, transition discovery and simple
screenless/fieldless status changes. Confluence and Bitbucket are not implemented.
The executable is `atl`; the Cargo package remains `atlassian-cli`.

## Install

Requires Git and a stable Rust/Cargo toolchain
([install with rustup](https://rustup.rs/) if needed).

```sh
git clone https://github.com/sy-permana/atlassian-cli.git atl
cd atl
cargo install --path . --locked

atl --version
atl tools list
```

Already cloned? Run `cargo install --path . --locked` from the repository root.
It builds and installs `atl` into Cargo's bin directory (normally `~/.cargo/bin`).
No separate build step or alias is needed. Rerun it after pulling updates.

If `cargo` or `atl` is not found, add this once to your `~/.zshrc` and open a new
terminal:

```sh
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
```

Rust/Cargo is needed to build and install, not to run the installed binary.
Credentials are configured separately below. Coding agents: start with
[AGENTS.md](AGENTS.md).

## Discover before calling

`atl tools list` returns the three product operations. `atl tools describe
<OPERATION>` returns one operation's arguments, defaults, validation rules,
configuration, output shape, errors, safety semantics and synthetic examples.
Both are offline, need no credentials, and work outside this repository.

```sh
atl tools describe jira.issue.get
atl tools describe jira.issue.transitions
atl tools describe jira.issue.transition
```

Use names from the catalog. Unknown names fail with exit 2; discovery does not
check account permissions. Descriptions are the detailed caller reference shipped
with the executable; do not scan source files to learn how to invoke it.

## Credentials and reads

```sh
export ATLASSIAN_SITE=https://example.atlassian.net
export ATLASSIAN_EMAIL=you@example.com
# Supply ATLASSIAN_API_TOKEN through your existing secure environment setup.
atl jira issue get TEST-1
atl jira issue get TEST-1 --fields summary,status,description,assignee
atl jira issue transitions TEST-1
```

Jira calls require all three environment settings; global `--site` and `--email`
override their environment values. Token is environment-only, never a flag or a
persisted CLI setting. Site must be an HTTPS `*.atlassian.net` origin, without
userinfo, nondefault port, query, fragment or a path other than `/`. Issue arguments
are keys or IDs, not browse URLs. Default fields are `summary,status`; `--fields`
replaces that selection. Returned provider fields, canonical keys and nulls are
preserved. Successful output can contain private content: handle it accordingly.

## Safe status changes

Read current status and available transition metadata first. Substitute IDs from
the actual issue; the following IDs are **synthetic**, not workflow defaults:

```sh
atl jira issue transition TEST-1 --transition-id 20 --expect-status-id 10 --to-status-id 30
```

This previews only. With action-specific user approval, repeat the command with
`--execute` to request one POST and a readback. Execution rechecks state; it does
not trust a previous preview. Only a unique available transition with no screen
and exactly empty field metadata is accepted. It sends only the transition ID.

Already at the target returns `mode: "noop"`, `post_attempted: false`, and
`verified: true`, even with a stale expected source. This is observed target state,
not proof that a write worked. Preview is unverified by design. Execution is
verified only if POST is 2xx and readback observes the target. There is no atomic
compare-and-swap; concurrent changes can race with preflight. `--execute` is an
accident guard, not an authorization boundary or organizational policy approval.

## Results and recovery

Normal results are one JSON object and newline on stdout, with no routine stderr.
Explicit help/version are plain text. Envelopes have `ok`, `command`, `data`, and
`error`; errors have `code`, `message`, and nullable `http_status`. The command is
null if parsing did not identify it; failure data is normally null, but attempted
writes retain the complete outcome. Inspect exit status as well as JSON `ok`.

| Exit | Meaning | Action |
| --- | --- | --- |
| 0 | Read, preview, observed-state noop, or verified execution succeeded | Inspect `mode`, `post_attempted`, and `verified` for writes |
| 2 | Invalid arguments/configuration or failed preconditions; no write attempted | Correct input or reread current state |
| 3 | HTTP, transport or malformed-response failure before a write attempt | Inspect the safe error; do not infer an organization-wide API restriction |
| 4 | A write was attempted but not verified | **Never automatically retry**; inspect POST and readback observations separately |

For exit 4 inspect `data.post_http_status`, `post_error`, `after`,
`verification_http_status`, and `verification_error`. A timed-out/failed POST plus
an observed target still reports failure, not a verified write. Read current state
as needed; do not automatically resend, roll back, comment, or edit other fields.
`tools describe jira.issue.transition` includes a complete synthetic exit-4 example.

Each Jira invocation resolves its tenant once without authentication, then sends
Basic authentication only to `https://api.atlassian.com`. TLS verification stays
on; redirects and all automatic retries are disabled; each request times out after
ten seconds. Access success does not establish policy approval; do not bypass a
denial or broaden credentials.

## Development checks

```sh
cargo test --locked --lib
cargo test --locked --test cli
```

Tests use local HTTP fixtures and synthetic credentials, not live Jira writes.
See [AGENTS.md](AGENTS.md) for task-to-file routing and safety constraints.
