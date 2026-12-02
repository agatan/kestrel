# ktrs development rules

- Read docs/STATUS.md (current state, numbers, next steps) and docs/ARCHITECTURE.md first.
  Setup, measuring levers and multi-agent rules: docs/DEVELOPMENT.md; usage: README.md.
- Update docs/STATUS.md whenever a milestone lands (replace the metrics row, adjust the plan), so
  work can be handed over at any time. It stays a single snapshot of at most 200 lines; dated
  logs go to docs/HISTORY.md.
- Memory safety of the machine matters: wrap every heavy command in `scripts/heavy.sh`
  (it takes a machine-wide lock): `go test ./...`, the conformance suite, `ktrs check`/`ktrs lint`
  on large projects. Example:
  `KTRS_CONFORMANCE=1 scripts/heavy.sh go test ./internal/conformance -run '^TestCheckersConformance$'`.
  Prefer `KTRS_CONFORMANCE_FILTER=<dir>` subsets while iterating.
- Never wait for other goroutines' work inside a `sync.Once`/`sync.OnceValue` initializer when
  that work can need the same initializer (deadlock).
- Commit with explicit paths (`git add <paths>`), never `git add -A`; other agents work in the
  same tree.
- Never swallow errors.
