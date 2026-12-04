#!/usr/bin/env bash
# Prints an id for the sources rmlc is compiled from, as committed in the checkout $1 (default: this
# one). Fails if they were changed since: then no program compiled from the commit is theirs.
set -euo pipefail
cd "${1:-"$(dirname "${BASH_SOURCE[0]}")/.."}"
PARTS=(src data Cargo.toml Cargo.lock)
[[ -z "$(git status --porcelain -- "${PARTS[@]}")" ]] || exit 1
git rev-parse "${PARTS[@]/#/HEAD:}" | sha1sum | cut -c1-16
