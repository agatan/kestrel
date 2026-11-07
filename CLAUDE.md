# ktrs development rules

- Read docs/ARCHITECTURE.md first.
- Memory safety of the machine matters: wrap every heavy command in `scripts/heavy.sh`
  (it takes a machine-wide lock): `cargo build --release`, `cargo test --release`,
  conformance runners, `ktrs check`/`ktrs lint` on large projects. Example:
  `scripts/heavy.sh cargo test --release -p ktrs_resolve --test conformance_body -- --ignored`.
  Prefer `KTRS_CONFORMANCE_FILTER=<dir>` subsets while iterating.
- Never run rayon parallel work inside a `OnceLock`/`Once` initializer (deadlocks the pool).
- Commit with explicit paths (`git add <paths>`), never `git add -A`; other agents work in the
  same tree.
- Never swallow errors.
