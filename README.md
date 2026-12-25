# Helm

<p align="center">
  <img src="crates/helm-ui/src/helm.png" alt="Helm logo" width="200">
</p>

Helm is a native Rust desktop workspace for Codex and OpenCode on x86-64 Linux.
Use it to run agents in local projects, review Git changes and work in a terminal.

## Run with Nix

With flakes enabled, launch directly from a checkout.

```sh
nix run .
```

To keep a local build, use `nix build` and start `./result/bin/helm-desktop`.
The package includes an application launcher, an SVG icon, Git, fonts and
graphics libraries. The executable is named `helm-desktop` so it can coexist
with Kubernetes Helm. Use a graphical X11 or Wayland session with a functioning
graphics driver. The first build compiles the Rust workspace.

For a user profile installation, run `nix profile install .` from the checkout.
Your desktop needs to include the Nix profile's share directory in
`XDG_DATA_DIRS` to show Helm in its application menu.

## First conversation

1. Install and authenticate the provider CLI you want to use. Make sure the
   desktop session can find `codex` or `opencode` on its PATH.
2. Open Settings with Ctrl+, and refresh providers. A configured account may
   still lack access to a particular model. In **Providers & models**,
   choose the default provider and model for new threads. OpenCode starts
   with `opencode/big-pickle`. **Remember last model** takes precedence over
   those defaults when there is a recent selection.
3. Press Ctrl+O to open a trusted project and Ctrl+N to start a thread.
   Click the model button or press Ctrl+M. Search across providers, star
   favorites, or open model details to copy an ID or set a default.
   With an empty search, Left and Right switch provider lists. Up and Down
   move through models, Enter selects and Escape cancels. Once a thread has
   messages its provider is locked. For a custom ID, type it in the provider
   tab and click the custom ID action. OpenCode uses `provider/model`.
   Choose **Provider default** to delegate model selection to the CLI.
   The free badge reflects reported zero token rates, not account eligibility.
4. Press Enter to send or Shift+Enter for a newline. Live requests may incur
   charges and modify files. The example conversation runs locally.
5. Review tool requests and changes. Stop interrupts the active turn. Check
   files before repeating an interrupted request. Restore prompt only copies
   text into an empty draft. If OpenCode rejects a model, choose another
   in the composer before restoring and reviewing the prompt. Helm never
   retries the prompt automatically.

Use the shield beside the model picker to set permissions for each thread.
**Ask when needed** is the default. Codex uses its workspace-write sandbox
and asks for escalation. OpenCode uses its own permission rules.

- **Read only** runs Codex in its read-only sandbox without escalation.
- **Auto approve** runs Codex unattended inside its workspace-write sandbox.
  Actions that need escalation are denied.
- **Full access** disables the Codex sandbox and approval prompts. Commands
  can change files outside the project and use the network.
- **Approve all** automatically answers each OpenCode request with Allow once.
  This can include access outside the project. OpenCode rules still apply.
  Interactive forms are unsupported.

Full access and Approve all require confirmation. Running turns keep their
original permissions. Changing modes clears unattended access on queued
prompts, and selecting Read only also restricts the queue. Restarting Helm
or forking a thread resets unattended modes to Ask when needed.
See the [validation notes](docs/progress.md) for the live test results.

Scroll up to read earlier messages while a reply streams. Click **Latest**
to return to the newest message and follow incoming replies.

In Settings (Ctrl+,), adjust **Chat font** from 12 to 24 px. Click the size to reset it to 15 px.

Use **UI zoom** in Settings or Ctrl+= and Ctrl+- to scale the interface from 80% to 130%. Ctrl+0 resets zoom. Terminal cells keep their fixed size.

Press Ctrl+K to search commands. The palette shows keyboard shortcuts beside
bound actions and promotes up to five recently selected commands for this
window. It excludes search queries, file paths and terminal input from recents.
Type letters in order, such as `opstg` for Open settings. Use ↑ and ↓ to select a result, Page Up and Page Down to move eight rows,
Ctrl+Home and Ctrl+End to jump to the first and last results, and Enter to
run a command. Escape clears the search, then closes the palette.
Search across workspaces, project paths and thread titles, including archived
threads. Select a file from the active Git repository to preview it in Files.
The palette shows up to 100 results from the last Git refresh. Narrow the query
to find more matches or refresh Changes after external edits.

To restore a Helm export, open the destination project and choose **Ctrl+K →
Import conversations from JSON**. Select a Helm JSON export up to 16 MiB.
Each conversation becomes a new thread with its original title, provider and
transcript. The last imported thread opens automatically. The next prompt
starts a fresh provider session. Imported history stays local.

Ctrl+K also lists available models for the selected thread, light and dark
themes, and Git actions. Search for Git to refresh changes, stage or unstage
the selected file, or prepare a commit in the Changes panel.

Choose **Run terminal command** to run one line with `/bin/sh` in the project
directory. The command uses a separate terminal and can modify files. Close
its output to return to your previous shell. Each project can run one palette
command at a time.

Press Ctrl+O for the five most recently used projects in this workspace. Opening a thread also updates the list.

Use the title bar’s external editor button or Ctrl+Shift+E to open the current
project. Set `HELM_EDITOR` to a GUI editor executable name or absolute path
without arguments. By default Helm tries `code`, `codium`, `zed` and `cursor`
on PATH in that order. It passes the project directory as one argument.

An unread dot appears beside the thread status. Project and workspace counts
exclude archived threads. Open a thread to mark it read, or use its context menu.

Helm sends Linux desktop notifications when a background turn finishes,
fails or needs approval. Notifications show the provider and status only.
The active conversation and manually stopped turns stay quiet. Delivery
requires a desktop notification service on the session bus.

## Compose a prompt

After a failure, **Retry** previews the last prompt before sending. Sending
the same text from the composer also asks for confirmation. Check the project
for partial changes first. Cancel leaves your draft and history alone.

Use **Regenerate** on the latest completed response to resend the prompt in
the current session with current settings. Confirming adds a turn and keeps
your draft. Finish queued work first. For images, edit and reattach instead.

Consecutive tool calls share a header with call and failure counts. Click an
individual call to inspect its output or jump to it from search.

Hover over a prompt to see token counts and the turn cost in USD when reported.
Helm subtracts the previous session total and skips missing or reset counters.

Each tick on the left edge of the chat represents one prompt. Hover to preview
the prompt and its final reply, or click to jump to the prompt. Gold ticks mark
turns with bookmarks. Scroll the rail for longer histories.
Use **Ctrl+K → Search conversation timeline** to search the
previews by text, type an entry number such as `#12`, or search `bookmarks`
for starred messages. Use the arrow keys and Enter to jump.

Click the star beside a prompt or response to toggle a bookmark. Bookmarks
are saved per thread and copied through the selected checkpoint when forking.

Click the fork icon on a prompt or response to copy local history through
that message. Review the checkpoint and optionally create a Git worktree.
The next send starts a fresh provider session without replaying history.

Choose **Reply** on your message or an agent response to add an editable
Markdown quote above your draft. To quote only part of a message, highlight
the text and press Ctrl+Shift+R. Nothing is sent until you submit it.

Click the pencil next to one of your messages to edit its text in an empty
composer. Sending creates a new turn in the current thread and leaves the
original exchange intact. Reattach images or files as needed.

Use the expand icon for longer drafts. Enter inserts a newline in the expanded
editor, Ctrl+Enter submits, and Escape collapses it. The compact editor uses
Enter to submit and Shift+Enter for a newline.

- Type `@` for repository files and folders or `/` at the start of a draft for
  commands. Use the arrows and Enter or Tab to select. Prompt templates such
  as `/review` insert editable text. Review it before sending.
- Press Up in an empty editor or use `/history` to search this thread’s prompts.
  Clearing the history list leaves the original transcript intact.
- Use **+** to add context from the Git panel or visible terminal. Check for
  secrets before sending. Drag files onto the composer or paste an image.
  File and folder references send paths. PNG, JPEG, WebP and GIF attachments
  send image content to the provider, up to 16 MiB total. Clipboard images use
  temporary files and must be pasted again after restart.
- During a turn, Enter queues a follow-up for that thread. Drag to reorder or
  use the up arrow. Editing moves a queued prompt into the empty composer and
  pauses the queue. Queued prompts retain their model, effort and access mode.
  Each runs after the previous turn succeeds. Stopping, failure or restart
  pauses dispatch until you choose **Resume**. Resuming can incur charges.
- Click the context ring or choose **+ → Context usage** for provider-reported
  token and cost data when available.

## Work on multiple tasks

Use **Trees** beside a project to create a branch and sibling checkout from
HEAD. Each checkout has its own threads and shell. Send prompts in different
directories, then use **Agents** to find running turns and pending approvals
across workspaces. Commit the reviewed changes, open Trees on the destination,
and confirm the fast-forward. Helm keeps the source checkout and branch.
Resolve divergent branches with Git in the terminal.

| Shortcut | Action |
| --- | --- |
| Ctrl+Shift+A | Active agents |
| Ctrl+Shift+W | Project worktrees |
| Ctrl+F | Find in conversation. Enter and Shift+Enter cycle matching rows. Esc closes search. |
| Ctrl+Shift+F | Find a thread |
| Ctrl+B / Ctrl+Shift+B | Toggle projects / changes |
| Ctrl+` | Toggle the project terminal |
| Ctrl+Shift+L | Switch light and dark themes |
| Ctrl+, | Settings and full shortcut guide |

Helm stores local conversation history, drafts, preferences and provider IDs in
`$XDG_DATA_HOME/helm/session.sqlite3`, normally `~/.local/share/helm/session.sqlite3`.
The database may contain prompts and tool output. Keep it private. Each provider
also maintains its own account and session data.

## Development

See the [development roadmap](docs/roadmap.md) for the phased feature checklist.

```sh
nix develop
cargo run --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
nix fmt -- --ci
```

Normal tests use fixtures and disposable repositories. See [AGENTS.md](AGENTS.md)
for crate boundaries and the development workflow.
