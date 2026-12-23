# Helm

Helm is a Linux desktop workspace for running Codex and OpenCode against local
projects. The repository uses Rust 2024, Cargo resolver 3 and the MIT license.
Keep the application small and native. The Nix shell targets x86_64 Linux.

## Current state

The native GPUI Kit shell supports multiple workspaces. Use the title
bar to create or switch workspaces, Ctrl+O to add a directory, Ctrl+N to name
a thread and Ctrl+Shift+F to search. Enter selects the first match. Ctrl+B
toggles projects, Ctrl+Shift+B toggles changes, Ctrl+, opens settings and Ctrl+Q
quits. The core navigation model uses
stable indices while the app runs. Removed threads are omitted from saved snapshots.
Enter sends a prompt to the selected
provider and Shift+Enter inserts a newline. Drafts stay with each thread.
Use an empty thread’s example conversation to try Deny and Allow once. The
example has a separate draft and never runs commands. File and directory
references use paths. Image attachments send content. Test clipboard, image
and queued requests with disposable data and local provider fixtures. Queues
start paused after a restart or interrupted turn. Choose a provider before the first prompt. The
provider uses its own local authentication and can edit the project. Only open
trusted projects. The CLI must be installed on PATH and configured separately.

- Codex uses App Server over stdio (tested with 0.177.4), workspace-write and
  on-request approvals. Helm supports command and file-change decisions.
- OpenCode uses the 2.5 HTTP API (tested with 2.5.1), an authenticated local
  server on an ephemeral loopback port and SSE. Enter a model as provider/model
  or leave it blank. Its own permission configuration applies. Interactive forms
  are unsupported.

Each turn launches a process and resumes the saved provider session when
available. Stop requests interruption. Check changes before retrying after
an error or unexpected shutdown. Helm never replays pending prompts automatically.
Old simulated history remains visible and is not sent to a new provider session.

The review panel uses the Git CLI on the selected repository. Refresh after
external edits. Stage, Unstage, Commit staged and confirmed Discard affect the
real repository, even during an example conversation. Use disposable
repositories for testing. Source and patch previews are limited to 2 MiB.

SQLite stores a versioned session snapshot in `$XDG_DATA_HOME/helm/session.sqlite3`
(default `~/.local/share/helm/session.sqlite3`). Workspace selection, projects,
threads, providers, session IDs, history and drafts survive restart. Use a temporary
XDG_DATA_HOME for UI tests. The example conversation stays in memory.

Verify a complete conversation after provider changes. Open a project, create a
thread, send a prompt, stream a reply, then reopen the saved thread after restart.
Use a fake provider to exercise this flow before relying on live agents.

## Setup and verification

Run commands from the repository root. Enter `nix develop` or prefix an
individual command with `nix develop -c`. The shell supplies Rust, native Linux
libraries, formatters and the Skills CLI. On a fresh checkout, run
`skills install` inside the shell to restore the project skills.

```sh
cargo run --locked
cargo check --workspace --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
nix fmt
nix fmt -- --ci
```

Cargo defaults to the binary. Use `--workspace` for full checks or
`cargo test -p helm-provider` for a focused run. Run `nix flake check` after
flake changes. Inspect the diff after formatting, including after `--ci`,
which can rewrite files and report failure. Use `cargo run` for local launches
because a system command named `helm` may be the Kubernetes package manager.

## Crate boundaries

| Crate | Owns |
| --- | --- |
| `crates/helm` | Entry point, runtime startup, dependency wiring and shutdown |
| `crates/helm-core` | Domain types, commands, events, session lifecycle and interfaces |
| `crates/helm-provider` | Codex and OpenCode process management and protocol adapters |
| `crates/helm-db` | SQLite connections, migrations and persistence |
| `crates/helm-ui` | GPUI views, interactions, presentation state and theme |

The binary wires the libraries together. UI, provider and DB each depend on
core. Keep core independent of its sibling crates and external protocol types.
Prefer modules inside these crates. Share versions through
`[workspace.dependencies]` and inherit workspace lints. Unsafe code is forbidden.
Keep `Cargo.lock` tracked.

## Design for implementation

- A workspace groups projects. A project points to a local directory and can
  have multiple threads. Each thread selects a provider and holds a history of
  turns. A live session can end while its thread persists.
- Keep the desktop app in one process. GPUI owns the foreground. Use Tokio for
  background work and bounded typed channels for commands and events. Keep
  blocking database, process and filesystem calls off the UI thread.
- Give each active session one owner. Route messages by thread and turn ID.
  Batch text deltas for rendering. Preserve ordering and deliver approvals,
  errors, interruptions and completion reliably.
- Plan for Codex App Server over stdio and OpenCode over local HTTP and SSE.
  Verify protocol details against the installed provider version. Keep wire
  formats inside adapters. Preserve provider approval prompts and cancellation.
  Never log credentials or commit local session data.
- Use SQLite for durable history. Save pending turns before dispatch. After a
  crash, reconcile uncertain outcomes before retrying a request that could
  repeat a tool action. Test restart and interruption with temporary databases.
- Test provider behavior with fixtures or fake processes. Keep normal tests
  independent of paid accounts, live agents and personal repositories.

## Skills and Git

- Use `skills list` to inspect local skills. Use `find-skills` for discovery,
  `rust-best-practices` for Rust reviews and `rust-async-patterns` for Tokio.
  Consult `gpui-kit` and `gpui-kit-design-guides` when using that library.
  Check examples against the selected crate versions.
- Track `skills-lock.json`. Keep downloaded skills in the ignored
  `.agents/skills/` or `.skills/` directories.
- Entering the shell enables `.githooks/pre-commit` when no hooks path is
  configured. It runs treefmt and restages formatted files. It stops on partially
  staged supported files. Preserve unrelated edits when resolving this.
- For commits, follow `.agents/skills/git-commit/SKILL.md`. Inspect the staged
  diff, group related changes and use Conventional Commits with an imperative
  summary of at most 72 characters, e.g. `feat(provider): stream Codex replies`.
  Report checks run and any limitations. Push only when requested.

Ctrl+` toggles the terminal for the selected project. Each project keeps its
own shell while hidden. End shell terminates it. Use Page Up and Page Down for
scrollback and Ctrl+Shift+V for paste. Terminal history is kept in memory.

Use Trees beside a project to open a linked checkout or create a new branch
from its HEAD in a sibling directory. Confirm a fast-forward only after reviewing
the source commit. Both directories must be clean. Helm leaves the branch and
worktree on disk after the merge.

Run concurrent prompts in different project directories or worktrees. The
Agents button lists running turns and approvals across all workspaces. Open a
turn to review a request, or stop that turn independently. Helm blocks another
turn in the same canonical project directory until the current one finishes.

Ctrl+Shift+A opens active agents, Ctrl+Shift+W opens worktrees, Ctrl+Shift+L
switches light/dark mode and Ctrl+, shows settings and the keyboard guide.
Theme and timestamp preferences persist in SQLite.

Build the x86-64 Linux package with `nix build`. Run the resulting
`./result/bin/helm-desktop` in a graphical session. The packaged application
expects provider CLIs on the desktop user's PATH. Keep release packaging
and launcher assets in `packaging/`.
