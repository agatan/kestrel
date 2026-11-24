# ktrs development rules

- Read docs/STATUS.md (current state, numbers, next steps) and docs/ARCHITECTURE.md first.
  Setup, measuring levers and multi-agent rules: docs/DEVELOPMENT.md; usage: README.md.
- Update docs/STATUS.md whenever a milestone lands (replace the metrics row, adjust the plan), so
  work can be handed over at any time. It stays a single snapshot of at most 200 lines; dated
  logs go to docs/HISTORY.md.
- Memory safety of the machine matters: wrap every heavy command in `scripts/heavy.sh`
  (it takes a machine-wide lock): `cargo build --release`, `cargo test --release`,
  conformance runners, `ktrs check`/`ktrs lint` on large projects. Example:
  `scripts/heavy.sh cargo test --release -p ktrs_resolve --test conformance_body -- --ignored`.
  Prefer `KTRS_CONFORMANCE_FILTER=<dir>` subsets while iterating.
- Never run rayon parallel work inside a `OnceLock`/`Once` initializer (deadlocks the pool).
- Commit with explicit paths (`git add <paths>`), never `git add -A`; other agents work in the
  same tree.
- Never swallow errors.
