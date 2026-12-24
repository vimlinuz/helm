# Helm development roadmap

Helm targets Linux desktops with Rust, GPUI Kit, Codex and OpenCode.
The phases below follow the proposed implementation order. Estimates apply
to each phase as a whole. Check existing behavior before starting each item.
Some proposals extend beyond the T3 Code reference.

## Current baseline

See the [delivery log](progress.md) for validation and the [README](../README.md)
for usage and limitations.

- Rust workspace, Nix development shell and Linux packaging
- SQLite persistence, session recovery and saved preferences
- Codex and OpenCode, health checks, model selection, favorites and defaults
- Streaming, cancellation, one-time approvals and reported token usage and cost
- Composer V2 with file mentions, images, slash commands, history and queues
- Thread menus, duplication, forking, archiving and conversation export
- Message and code copying, timestamps and syntax-highlighted Markdown
- Git worktrees, parallel agents, staging, commits and fast-forward merges
- Syntax-highlighted diffs, file previews and an integrated terminal
- Light and dark themes, settings and a keyboard shortcut guide

## Delivery plan

Use separate feature worktrees, verify changes with isolated data and update
this checklist as work lands. Keep live provider tests within explicit approval.


## 1. Quick improvements

Estimated difficulty — Easy

- [x] Copy tool output
- [x] Copy relative file paths from diffs
- [x] Search the current conversation with Ctrl+F
- [x] Jump to the previous or next match
- [x] Scroll to the latest message
- [x] Desktop notifications
- [x] Unread thread indicators
- [x] Adjustable font size
- [x] UI zoom controls
- [x] Recent projects menu
- [x] Open a project in an external editor
- [x] Reveal a file in the system file manager
- [x] Improve empty states
- [x] Toast notifications

## 2. Command palette

Estimated difficulty — Medium

- [x] Open the palette with Ctrl+K
- [x] Fuzzy command search
- [x] Switch projects and workspaces
- [x] Switch threads
- [x] Search files
- [x] Switch providers and models
- [x] Run Git commands
- [x] Run terminal commands
- [x] Switch themes
- [x] Recent commands
- [x] Shortcut hints
- [x] Full keyboard navigation

## 3. Chat and conversation experience

Estimated difficulty — Medium

- [x] Edit previous messages
- [x] Regenerate responses
- [x] Confirm retries of failed requests
- [x] Reply to messages
- [x] Quote selections
- [x] Fork directly from messages
- [x] Bookmark messages
- [x] Navigate the conversation timeline
- [x] Group consecutive tool calls
- [x] Expand or collapse grouped tool details
- [x] Display provider-supplied reasoning summaries (Codex)
- [x] Show tool execution duration
- [x] Show tokens per turn
- [x] Show costs per turn
- [x] Improve streaming indicators
- [ ] Optimize long conversations
- [x] Import conversations from Helm JSON exports

## 4. Composer improvements

Estimated difficulty — Medium

- [ ] Context manager popup
- [ ] Toggle individual context items
- [ ] Estimate context tokens
- [ ] Persist pasted images across restarts
- [ ] Warn about missing or invalid attachments
- [ ] Improve the drop overlay
- [ ] Preview file contents
- [ ] Custom slash commands
- [ ] Reusable prompt templates
- [ ] Discover and select skills
- [ ] Recover interrupted queues
- [ ] Send a queued item immediately
- [ ] Improve narrow layouts
- [ ] Context compaction controls

## 5. Provider integration and reliability

Estimated difficulty — Hard

### Codex

- [ ] Complete supported approval flows
- [ ] Interactive questions
- [ ] Configurable sandbox policies
- [ ] Plan mode
- [ ] Supported reasoning controls
- [ ] Account usage and rate limits
- [ ] Session compaction
- [ ] Reconnection handling

### OpenCode

- [ ] Interactive question forms
- [ ] Provider-specific permission controls
- [ ] Agent selection
- [ ] Model variants
- [ ] Model availability detection
- [ ] Authentication error guidance
- [ ] Session reconnection
- [ ] Provider configuration management

### Shared

- [ ] Recover from provider crashes
- [ ] Connection indicators
- [ ] Request timeouts
- [ ] Explicit retry controls
- [ ] Provider diagnostic logs
- [ ] Recover interrupted turns
- [ ] Detect provider capabilities
- [ ] Validate Composer V2 with approved live requests

## 6. File explorer

Estimated difficulty — Medium

- [x] Project directory tree
- [x] Expand and collapse folders
- [ ] File type icons
- [ ] Git status decorations
- [ ] Hidden file visibility
- [x] Respect .gitignore
- [ ] Live filesystem updates
- [x] File search
- [x] Read-only previews in the explorer
- [ ] Image previews
- [ ] Markdown previews
- [ ] Create, rename and delete files
- [ ] Attach files to the composer
- [ ] Open files in an external editor

## 7. Terminal improvements

Estimated difficulty — Medium

- [ ] Multiple terminal tabs
- [ ] Horizontal and vertical splits
- [ ] Rename tabs
- [ ] Search terminal output
- [ ] Configure the shell
- [ ] Configure terminal fonts
- [ ] Configure scrollback
- [ ] Clickable paths and URLs
- [ ] Send selected output to the composer
- [ ] Restore terminal sessions
- [ ] Process exit indicators
- [ ] Maximize terminal

## 8. Git management

Estimated difficulty — Hard

- [ ] Branch picker and toolbar
- [ ] Create and switch branches
- [ ] Fetch, pull and push
- [ ] Remote tracking information
- [ ] Ahead and behind indicators
- [ ] Commit history
- [ ] Commit details
- [ ] Stash management
- [ ] AI-generated commit messages
- [ ] Amend commits
- [ ] Compare branches
- [ ] Merge divergent branches
- [ ] Rebase
- [ ] Resolve conflicts
- [ ] Remove and clean up worktrees
- [ ] Worktree status dashboard

## 9. Interactive code review

Estimated difficulty — Hard

- [ ] Stage individual hunks
- [ ] Discard individual hunks
- [ ] Select changed lines
- [ ] Inline review comments
- [ ] Send comments to an agent
- [ ] Review comments in batches
- [ ] Accept or reject agent changes
- [ ] Compare agent turns
- [ ] Per-turn file checkpoints
- [ ] Restore previous file versions
- [ ] Handle binary files
- [ ] Optimize large diffs
- [ ] Search diffs
- [ ] Expand unchanged lines

## 10. Advanced parallel agents

Estimated difficulty — Hard

- [ ] Detailed progress dashboard
- [ ] Manage background tasks
- [ ] Agent completion notifications
- [ ] Configure concurrency limits
- [ ] Task dependencies
- [ ] Agent handoffs
- [ ] Create worktrees automatically per task
- [ ] Detect shared-file conflicts
- [ ] Monitor resource usage
- [ ] Cancel tasks in batches
- [ ] Review combined changes
- [ ] Guided merges
- [ ] Optional automatic cleanup

## 11. Settings and customization

Estimated difficulty — Medium

- [ ] Dedicated settings interface
- [ ] Appearance settings
- [ ] Custom themes
- [ ] Font family selection
- [ ] UI density
- [ ] Custom keyboard shortcuts
- [ ] Shortcut conflict detection
- [ ] Notification preferences
- [ ] Git preferences
- [ ] Terminal preferences
- [ ] Provider settings
- [ ] Default workspace behavior
- [ ] Manage stored data
- [ ] Import and export settings

## 12. Usage and cost dashboard

Estimated difficulty — Medium

- [ ] Daily, weekly and monthly usage
- [ ] Provider breakdown
- [ ] Model breakdown
- [ ] Project breakdown
- [ ] Thread usage
- [ ] Input and output token breakdown
- [ ] Cached token statistics
- [ ] Cost history
- [ ] Spending alerts
- [ ] Usage export
- [ ] Rate limit indicators

## 13. GitHub integration

Estimated difficulty — Hard

- [ ] Authenticate with gh
- [ ] Repository information
- [ ] Create pull requests
- [ ] View pull requests
- [ ] Review comments
- [ ] CI and check status
- [ ] Check out pull requests
- [ ] Merge pull requests
- [ ] Browse issues
- [ ] Create threads from issues
- [ ] Agent-assisted reviews

## 14. Project automation and extensions

Estimated difficulty — Hard

- [ ] Project-specific instructions
- [ ] Manage AGENTS.md
- [ ] Browse skills
- [ ] Install and remove skills
- [ ] Manage MCP servers
- [ ] Custom project commands
- [ ] Build and test runner
- [ ] Project initialization scripts
- [ ] Worktree setup scripts
- [ ] Scheduled tasks

## 15. Production readiness

Estimated difficulty — Hard

- [ ] Database migrations and backups
- [ ] Opt-in crash reporting
- [ ] Structured logging
- [ ] Sensitive data redaction
- [ ] Large repository tests
- [ ] Memory profiling
- [ ] Startup optimization
- [ ] Accessibility improvements
- [ ] Wayland and X11 compatibility tests
- [ ] Automated UI regression tests
- [ ] Continuous integration
- [ ] Automated release builds
- [ ] AppImage distribution
- [ ] Flatpak distribution
- [ ] Release documentation
