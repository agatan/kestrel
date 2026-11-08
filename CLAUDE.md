# ktrs development rules

- Read docs/STATUS.md (current state, numbers, next steps) and docs/ARCHITECTURE.md first.
- Update docs/STATUS.md whenever a milestone lands (numbers, done/next lists), so work can be
  handed over at any time.
- Memory safety of the machine matters: wrap every heavy command in `scripts/heavy.sh`
  (it takes a machine-wide lock): `cargo build --release`, `cargo test --release`,
  conformance runners, `ktrs check`/`ktrs lint` on large projects. Example:
  `scripts/heavy.sh cargo test --release -p ktrs_resolve --test conformance_body -- --ignored`.
  Prefer `KTRS_CONFORMANCE_FILTER=<dir>` subsets while iterating.
- Never run rayon parallel work inside a `OnceLock`/`Once` initializer (deadlocks the pool).
- Commit with explicit paths (`git add <paths>`), never `git add -A`; other agents work in the
  same tree.
- Never swallow errors.
