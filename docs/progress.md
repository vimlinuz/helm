# Helm delivery log

Work proceeds on separate feature branches in the following order. Merge each
verified step into main and push before the next step. Use isolated test data.

- [x] Provider health — local version, startup and account checks with refresh
- [x] Model discovery and saved choices
- [x] Live validation attempted once per provider in disposable repositories
- [x] Token usage and reported cost
- [x] Session recovery
- [x] Integrated terminal
- [x] Git worktree management
- [x] Parallel agents
- [x] Settings, themes and keyboard shortcuts
- [x] Linux packaging and distribution via Nix

## Live checks

Codex streamed the expected reply and created the requested file. OpenCode
rejected a model listed by its CLI as unsupported. Its HTTP catalog can be empty
during startup, so Helm now waits for a matching enabled model before sending.
A second check reached GitHub Copilot, which rejected the enabled default
with HTTP 400 and `model_not_supported`. The CLI catalog alone cannot establish
account access. Helm now passes the resolved model explicitly, supports a
saved choice for new OpenCode threads, and identifies rejected models.
Local fixtures cover session creation, model changes on resume and failure
messages. Copilot also rejected an explicit GPT-6 Luna request. A separate
OpenCode test with `opencode/big-pickle` passed in a disposable Git repository.
Helm received the streamed confirmation and verified the exact file contents.

Never automatically repeat a live test. Each run sends a potentially billable
request. Stay within the user’s approved request budget.

The ignored test is in crates/helm-provider/tests/live.rs. Select codex or
opencode with HELM_LIVE_PROVIDER and optionally set HELM_LIVE_MODEL before
running cargo test -p helm-provider --test live -- --ignored.

## Release verification

The x86-64 Linux Nix package builds from Cargo.lock. The release passed 15
automated tests and desktop entry validation. An isolated X11 launch outside
the development shell restored a project and light mode and ran commands in
that project's terminal. The desktop workflow also exercised parallel approval
requests, independent cancellation and a confirmed fast-forward in a disposable
repository. The live checks above are separate from normal builds.

## Syntax highlighting

The review panel and assistant Markdown fences share Tree-sitter grammars and
light/dark token colors. Files and both Git diff layouts use GPUI Kit detection
plus an explicit Nix mapping. Unknown extensions stay plain. Diff highlighting
runs per hunk in the background and skips coloring lines over 1,000 bytes.
The existing 2 MiB preview limit still applies.

## Thread sidebar

Click a thread to open it. Double-click or press F2 to rename inline, then
press Enter to save or Escape to cancel. Right-click or use the overflow button
to act on a thread without switching conversations. Ctrl-click toggles a
selection and Shift-click selects a visible range. The selection bar supports
archive, restore, move and confirmed local deletion.

Pinned threads sort first within a project. Expand Archived or search to find
archived conversations. Threads keep their IDs when moved. A duplicate includes
the draft. A fork copies local entries through the chosen checkpoint and can
create an isolated Git worktree from HEAD. Both start independent provider
sessions without sending the old conversation automatically. Detached windows
show a read-only snapshot. Exports include transcript content and tool output,
excluding unsent drafts and provider session IDs. Choose a new filename.

Running and approval-pending threads cannot be archived, moved or deleted.
Deletion removes local history from the saved session and leaves repository
files, Git worktrees and provider-side data intact.
