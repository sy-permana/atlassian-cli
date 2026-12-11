# atl

A personal, **unofficial** Rust CLI for named Atlassian Cloud operations. Not an
Atlassian product or affiliated with or endorsed by Atlassian. JSON-first,
direct REST; no MCP, Python runtime, or generic HTTP passthrough. Product commands
are noninteractive; credential setup and the optional skill picker are interactive.

Essential automation coverage:

- **Jira:** JQL search; read/create/update/assign issues; project, field and
  assignable-user discovery; read/add/edit comments; guarded status transitions.
- **Bitbucket:** repositories and branches; PR list/details/diff/create/update;
  comments, file/line-anchored inline comments and threaded replies; read-only
  pipeline status, steps and logs.
- **Confluence:** spaces and CQL search; read/create/version-checked page updates;
  footer and inline comments, replies and text-anchored inline comment creation.

No delete, PR approval or merge commands are exposed. This is a focused Rust
implementation, not the upstream MCP server's entire catalog.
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

### Install the agent skill

Install the bundled `atl` skill for one or more agents, at user level across
projects:

```sh
atl skills install --claude-code --codex
atl skills install --antigravity --omp --pi --opencode
atl skills install --agy                 # visible alias for --antigravity
atl skills install --all
atl skills install                      # interactive checkbox picker
```

Target flags are combinable. Without target flags, both stdin and stderr must be
terminals: use arrows to move, Space to toggle, Enter to install, or Esc/q to
cancel. Prompts go to stderr; stdout is one JSON result envelope. Global `--human`
is available for readable results.

| Agent (official skill documentation) | Default user-level file |
| --- | --- |
| [Claude Code](https://code.claude.com/docs/en/skills) | `~/.claude/skills/atl/SKILL.md` |
| [Codex](https://learn.chatgpt.com/docs/build-skills) | `~/.agents/skills/atl/SKILL.md` |
| [Antigravity](https://antigravity.google/docs/skills) | `~/.gemini/config/skills/atl/SKILL.md` |
| [OMP](https://github.com/can1357/oh-my-pi/blob/main/docs/skills.md) | `~/.omp/agent/skills/atl/SKILL.md` |
| [Pi](https://github.com/badlogic/pi-mono/blob/main/packages/coding-agent/docs/skills.md) | `~/.pi/agent/skills/atl/SKILL.md` |
| [OpenCode](https://opencode.ai/docs/skills/) | `~/.config/opencode/skills/atl/SKILL.md` |

The installer honors `CLAUDE_CONFIG_DIR` for Claude Code and
`PI_CODING_AGENT_DIR` for Pi as their configuration roots, and `XDG_CONFIG_HOME`
for OpenCode (adding `opencode/skills`). OMP targets the default profile's root;
custom profiles or custom skill directories may require a manual installation.

Codex uses the shared `~/.agents/skills` directory. Other agents that discover
compatible skill directories may also see the skill; target selection controls
where files are written, not which agents are permitted to load them.

Installation is offline: `skills/atl/SKILL.md` is embedded in the binary, with no
authentication, network requests, or dependency downloads. The skill follows the
installed binary's version; rerun the installer after upgrading `atl`.
An identical existing file is unchanged. A different regular `SKILL.md` conflicts
unless you add `--force`, which replaces that file only. Symlinked configuration
or skill directories and `SKILL.md` files are rejected, even with `--force`;
neighboring files are never deleted. All selected destinations are preflighted before writes;
an I/O failure during installation can still leave partial results, reported in
the output.

This command installs instructions, not an agent or permission grant. It does not
launch agents automatically. Local installer tests verify installation behavior,
not that each agent actually discovered or loaded the skill; check that in your
agent's own skill interface.

## Discover before calling

`atl tools list` returns implemented product operations. `atl tools describe
<OPERATION>` returns one operation's arguments, defaults, validation rules,
configuration, output shape, errors, safety semantics and synthetic examples.
Both are offline, need no credentials, and work outside this repository.

```sh
atl tools describe jira.issue.get
atl tools describe jira.issue.transitions
atl tools describe jira.issue.transition
atl tools describe bitbucket.pr.get
atl tools describe bitbucket.pr.create
atl tools describe bitbucket.pr.reply
atl tools describe jira.issue.create
atl tools describe bitbucket.pr.update
atl tools describe confluence.page.update
```

Use names from the catalog. Unknown names fail with exit 2; discovery does not
check account permissions. Descriptions are the detailed caller reference shipped
with the executable; do not scan source files to learn how to invoke it.

## Credentials and reads

For Jira and Confluence, run once in your terminal:

```sh
atl auth login
```

Enter your HTTPS Atlassian site, account email and API token. Token input is hidden.
Login saves configuration locally; it **does not verify remote access**. Then:

```sh
atl auth status
atl jira issue get TEST-1
atl jira issue get TEST-1 --fields summary,status,description,assignee
atl jira issue transitions TEST-1
```

No credential exports or shell startup edits are needed. Agents can use the same
saved configuration from any working directory. `auth status` reports the effective
site/email, credentials path and token source, never the token. Add `--bitbucket`
to login/status for separate Bitbucket credentials; its status omits the site.
Both auth commands are local-only. Login requires a terminal and replaces saved
credentials only after all inputs pass local validation; rerun it to rotate
credentials.

### Saved credentials

On **macOS**, `atl auth login` stores the API token in your login **Keychain**
(service `atl`, account = the credentials file path). The credentials file keeps
only site and email plus a marker line such as `ATLASSIAN_API_TOKEN_STORE=keychain`.
On Linux and Windows, site, email and token remain in **plaintext** `credentials.env`:

| Platform | Default location |
| --- | --- |
| macOS | `~/Library/Application Support/atl/credentials.env` |
| Linux | `${XDG_CONFIG_HOME:-$HOME/.config}/atl/credentials.env` |
| Windows | `%APPDATA%\\atl\\credentials.env` |

`ATL_CONFIG_DIR` can select a different absolute directory. On Unix, login creates
the directory with mode `0700` and the file with mode `0600`; insecure existing
permissions and symlink directories/files are rejected, not silently repaired.
On Windows, storage inherits the user configuration directory's ACLs; protect it
accordingly. Updates replace the file atomically, without truncating old credentials
on a failed write.

`credentials.env` uses literal `KEY=value` lines with keys `ATLASSIAN_SITE`,
`ATLASSIAN_EMAIL` and `ATLASSIAN_API_TOKEN` for shared unscoped fallback.
Product-scoped credentials live in separate files in the same directory:
`jira-credentials.env` (`JIRA_SITE`, `JIRA_EMAIL`, `JIRA_API_TOKEN`),
`confluence-credentials.env` (`CONFLUENCE_SITE`, `CONFLUENCE_EMAIL`, `CONFLUENCE_API_TOKEN`),
and `bitbucket-credentials.env` (`BITBUCKET_EMAIL`, `BITBUCKET_API_TOKEN`),
with the same storage and security rules.

`auth status` reports `token_storage`: `keychain`, `file` (a plaintext token line),
or `null` when the token comes from the environment. The Keychain is read only when
no environment variable supplies the token, so CI never touches it. A marker whose
Keychain item is missing, locked or denied fails closed; rerun the matching
`atl auth login` command.

Login replaces any existing Keychain item rather than updating it in place, so a
pre-created item's access settings never carry over. Deleting a credentials file
does not delete its Keychain item; remove it with
`security delete-generic-password -s atl -a "<credentials file path>"`.

Keychain access is tied to the `atl` binary's code signature. After each rebuild or
reinstall, macOS shows an access dialog on the next read; choose **Always Allow**.
A command waits until the dialog is answered, including under an agent.

**Migrating older plaintext files (macOS).** Plaintext token lines keep working and
report `token_storage: "file"`. To migrate, rotate each API token in your Atlassian
account settings, rerun `atl auth login` (with `--jira`, `--confluence` or
`--bitbucket` for scoped files), and confirm `atl auth status` shows
`token_storage: "keychain"`. Rotation matters because older copies of plaintext
files may survive in backups or snapshots.
Blank lines and `#` comment lines are allowed; values are not evaluated or expanded,
quotes are literal, and duplicate or unknown keys are rejected.
Do not source these files, share them, or commit them.
The CLI never searches the current directory or automatically loads a repository
`.env`.

For CI or temporary overrides, environment variables still work. Resolution is
per setting: **flags → product environment → product saved file → ATLASSIAN_* environment → credentials.env**.
Only site/email accept flags; the token never does.
A present but invalid override fails rather than falling back. Each saved
file is read only when some setting is missing from higher-precedence sources; a
malformed, unreadable or insecure saved file fails closed.

Site must be an HTTPS `*.atlassian.net` origin, without userinfo, nondefault port,
query, fragment or a path other than `/`. Issue arguments are keys or IDs, not browse
URLs. Default fields are `summary,status`; `--fields` replaces that selection.
Returned provider fields, canonical keys and nulls are preserved. Successful output
can contain private content: handle it accordingly.

Bitbucket does not require, validate or use `ATLASSIAN_SITE`/`--site`, and does not
perform Jira tenant discovery. When `BITBUCKET_*` / `bitbucket-credentials.env`
are unset, it falls back to `ATLASSIAN_EMAIL`/`ATLASSIAN_API_TOKEN` and `credentials.env`
(ignoring `ATLASSIAN_SITE`). There is no app-password fallback or automatic scope escalation.

## Jira issue automation

Discover the project, issue type and create-field metadata before constructing
an issue. Required fields and custom fields vary by project. Field and assignable
user lookups provide the provider identifiers needed for updates and assignments;
do not guess account IDs from display names.

Create/update commands accept explicit JSON field files. Follow the selected
operation's `tools describe` contract for the file shape. Jira rich text remains
native Atlassian Document Format (ADF), including rich comment bodies; it is not
flattened into Markdown. Status changes use the separate guarded transition
operation, not issue field updates.

Writes preview the exact body after fresh context reads. Updates and comment
edits bind subsequent requests to the observed resource identity. Preflight is
not an atomic compare-and-swap. JQL search uses the enhanced search endpoint and
its explicit page token; list commands return one page, never all pages silently.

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

## Bitbucket pull requests

Configure separate scoped API tokens per product (or use `atl auth login` for a shared unscoped token):

```sh
atl auth login --jira
atl auth login --confluence
atl auth login --bitbucket
atl auth status --bitbucket
```

Login prompts only for email and token and saves `bitbucket-credentials.env`.
Status is offline and never verifies remote access.

Pass workspace, repository slug and numeric PR ID separately, not a browser URL:

```sh
atl --human bitbucket pr get example-workspace example-repo 42
atl --human bitbucket pr comments example-workspace example-repo 42
atl bitbucket pr comments example-workspace example-repo 42 --page 2 --pagelen 100
```

PR reads preserve the full provider object, including Markdown description,
state, author, source/destination branches and reviewers. Comments include root
and inline comments, replies, parent IDs, file/line context and deleted entries.
Each call returns **one page**, defaulting to page 1 with page size 100 (maximum
100). JSON preserves pagination metadata; human output warns when `next` exists.
Request subsequent pages explicitly with `--page`; returned links are never followed.

Create a same-repository PR, preview first:

```sh
atl --human bitbucket pr create example-workspace example-repo \
  --source feature/example --destination main --title "Example change" \
  --description-file pr-description.md --reviewer '{reviewer-uuid}' --draft
```

Use an actual reviewer UUID from PR/repository context, or omit `--reviewer`; repeat
it for multiple reviewers. `--description TEXT` is an alternative to the UTF-8
Markdown file. Both branches must exist and differ. Fork PRs are not supported.
`--close-source-branch` explicitly requests source-branch deletion on merge;
the default is false. Preview reads branch tips but does not atomically pin them.

Reply to a comment ID returned by `comments`, not to the PR ID:

```sh
atl --human bitbucket pr reply example-workspace example-repo 42 \
  --parent-id 7 --content-file reply.md
```

Use exactly one of `--content TEXT` or `--content-file PATH`. The parent must exist
in that PR and not be deleted; replies inherit their parent's thread/inline
context. File contents are read as UTF-8 once before network access, never executed.

Both commands above are **read-only previews**. After approval for the exact
target and content, repeat with `--execute`. Execution rechecks branches or
PR/parent state, sends exactly one POST, and verifies the returned resource ID with
one GET. Verified success requires HTTP 201 plus matching readback content.
If a timeout or malformed response leaves the created ID unknown, there is no
safe readback: exit 4 retains the observations and never searches, retries or
deletes anything automatically. Reconcile with the repository/PR before retrying.

API token scopes: PR reads and replies use `read:pullrequest:bitbucket`; PR
creation additionally needs `write:pullrequest:bitbucket` and
`read:repository:bitbucket` for branch preflight. These follow the documented
[PR endpoints](https://developer.atlassian.com/cloud/bitbucket/rest/api-group-pullrequests/)
and [branch endpoint](https://developer.atlassian.com/cloud/bitbucket/rest/api-group-refs/#api-repositories-workspace-repo-slug-refs-branches-name-get).
Respect account and organizational restrictions; do not broaden credentials to
bypass a denial.

### Repository context and pipelines

Repository and branch discovery, PR listing and PR diffs provide context before
writing. PR updates and comment creation/edits use the same preview-first workflow
as existing creation/replies. Omitted editable fields are left unchanged.

Add a top-level PR comment, or anchor it to a file line with `--path`:

```sh
atl --human bitbucket pr comment add example-workspace example-repo 42 \
  --content "Consider extracting this." --path src/example.rs --to 12
```

`--path` is the repository-relative file path, as shown by `pr diff` (no leading
slash or `./`). `--to` is a line in the new version of the file; `--from` is a line
in the old version, for removed lines. `--path` requires exactly one of them, and
lines must be positive.
Without these flags the request is a plain top-level comment, unchanged. The
preview shows the exact `inline` anchor; after `--execute`, readback must return
the same path and the sent line. Multi-line ranges are not supported; reply to an
inline comment with `pr reply`.

PR diffs are constructed from freshly observed source/destination commit hashes
using the repository diff API. This avoids the redirecting PR diff endpoint and
also requires repository read access.

Pipeline commands are **read-only**: list runs, inspect a run and its steps, and
request a step's log. Logs accept an explicit `--range` byte range for bounded
context, for example `bytes=-65536`; partial-response metadata is preserved.
Without it, logs are not silently truncated. If Bitbucket redirects a log to
storage, the CLI reports the HTTP failure instead of following the redirect or
sending credentials to another origin. No pipeline trigger or stop is exposed.

## Confluence pages and comments

Use space lookup and CQL search to find the exact page before editing. Native
`storage` or `atlas_doc_format` bodies are supplied explicitly; the CLI does not
pretend Markdown is Confluence storage format. Use UTF-8 files for substantial
page or comment content, following the operation's body-file contract.

Page updates require `--expect-version`. A fresh read must match that version;
the update requests the next version and verifies its contents with a readback.
Stale versions fail before a write. There is no force-overwrite or automatic retry.

Comment operations distinguish footer and inline comments. You can read existing
threads, add page comments, reply to either type, and create a new inline comment
with an explicit text selection and occurrence metadata. The CLI does not
silently guess which occurrence to anchor. Replies preserve their parent's type
and page context.

## Results and recovery

JSON remains the default in terminals and pipes. Add global `--human` before or
after subcommands for readable results and errors:

```sh
atl --human auth login
atl --human auth status
atl --human jira issue get TEST-1
atl jira issue transitions TEST-1 --human
```

The human view summarizes selected issue/PR fields and omits API metadata. It
shows comment threads, inline locations, pagination and independent write/readback
outcomes, including uncertain writes. Diffs and logs retain readable lines;
provider-supplied terminal controls are escaped. Authentication values are excluded
from diagnostics and auth status; requested provider content can itself be sensitive.
It is a display format, not a stable machine contract: agents should use default
JSON. The flag changes neither API requests, write safeguards nor exit codes.

Default results are one JSON object and newline on stdout, with no routine stderr.
`--human` writes text to stdout instead. Interactive `auth login` prompts use the
terminal, not stdout; explicit help/version are plain text. JSON envelopes have
`ok`, `command`, `data`, and `error`; errors have `code`, `message`, and nullable
`http_status`. The command is null if parsing did not identify it; failure data is
normally null, but attempted writes retain the complete outcome. Inspect exit
status as well as JSON `ok` or the human error.

| Exit | Meaning | Action |
| --- | --- | --- |
| 0 | Command succeeded, including skill installation or picker cancellation | For product writes, inspect `mode`, `write_attempted`/`post_attempted`, and `verified` |
| 1 | Output or local skill-installation I/O failure | Inspect any reported partial installation; completed files are not rolled back |
| 2 | Invalid arguments/configuration or failed preconditions; no remote write attempted | Correct input or reread current state |
| 3 | HTTP, transport or malformed-response failure before a write attempt | Inspect the safe error; do not infer an organization-wide API restriction |
| 4 | A write was attempted but not verified | **Never automatically retry**; inspect write and readback observations separately |

New write operations report `write_attempted`, `write_http_status`, and
`write_error`; existing Jira transitions and Bitbucket PR create/reply retain
`post_attempted`, `post_http_status`, and `post_error`. Both retain `after`,
`verification_http_status`, `verification_error`, and `verified`.
A timed-out/failed write plus an observed target still reports failure, not a
verified write. Known-ID updates read back once even after a failed write.
Creations only read back when a confirmed successful response supplies a usable
new ID; an unknown ID is not searched for or retried. Read current state as needed;
do not automatically resend, roll back, comment, or edit other fields.
`tools describe jira.issue.transition` includes a synthetic exit-4 example.

Each Jira or Confluence invocation resolves its tenant once without authentication,
then sends Basic authentication only to `https://api.atlassian.com`. Bitbucket sends Basic
authentication only to `https://api.bitbucket.org`, without tenant discovery.
Both keep TLS verification on, disable redirects and all automatic retries, and
time out each request after ten seconds. Access success does not establish policy
approval; do not bypass a denial or broaden credentials.

## Development checks

```sh
cargo test --locked --lib
cargo test --locked --test cli
cargo test --locked --test auth
```

Tests use local HTTP fixtures and synthetic credentials, not live provider writes.
See [AGENTS.md](AGENTS.md) for task-to-file routing and safety constraints.

## Upstream attribution

Jira and Confluence coverage references the MIT-licensed
[mcp-atlassian](https://github.com/sooperset/mcp-atlassian) project.
See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for the retained notice.
