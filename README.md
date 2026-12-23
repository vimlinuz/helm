# Helm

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
   still lack access to a particular model.
3. Press Ctrl+O and select a trusted project directory. Press Ctrl+N to start a
   thread, then select the provider and model. Leave the model blank to use the
   provider default. OpenCode model IDs use `provider/model`.
4. Press Enter to send or Shift+Enter for a newline. Live requests may incur
   charges and modify files. The example conversation runs locally.
5. Review tool requests and changes. Stop interrupts the active turn. Check
   files before repeating an interrupted request. Restore prompt only copies
   text into an empty draft.

Codex uses App Server with workspace-write and on-request approvals. OpenCode
uses its 2.5 API and its configured permission policy. Helm supports one-time
permission decisions. Interactive OpenCode forms are currently unsupported.
See the [validation notes](docs/progress.md) for the live test results.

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

```sh
nix develop
cargo run --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
nix fmt -- --ci
```

Normal tests use fixtures and disposable repositories. See [AGENTS.md](AGENTS.md)
for crate boundaries and the development workflow.
