#!/bin/sh
# Run a memory-heavy command (release builds of the resolver, conformance suites, real-project
# checks) under a machine-wide lock so that concurrent agents/developers never run two at once.
# Usage: scripts/heavy.sh <command> [args...]
# The conformance suites can need 15-30 GB; running several at the same time exhausted memory
# and crashed macOS (2026-11-08).
exec lockf -t 7200 /tmp/ktrs-heavy.lock "$@"
