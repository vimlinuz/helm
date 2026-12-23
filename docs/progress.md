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
- [ ] Parallel agents
- [ ] Settings, themes and keyboard shortcuts
- [ ] Linux packaging and distribution

## Live checks

Codex streamed the expected reply and created the requested file. OpenCode
rejected a model listed by its CLI as unsupported. Its HTTP catalog can be empty
during startup, so Helm now waits for a matching enabled model before sending.
This guard is covered by a fixture. A successful live OpenCode edit remains
unverified. Never automatically repeat a live test. Each run sends a billable
request and needs separate authorization.

The ignored test is in crates/helm-provider/tests/live.rs. Select codex or
opencode with HELM_LIVE_PROVIDER and optionally set HELM_LIVE_MODEL before
running cargo test -p helm-provider --test live -- --ignored.
