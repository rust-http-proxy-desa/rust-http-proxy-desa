#!/usr/bin/env sh
# Quality gates (constitution principles III and V).
set -eu
cd "$(dirname "$0")/.."

cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

if cargo tree -p proxy-core --prefix none | grep -E '^(eframe|egui)( |$)'; then
    echo "proxy-core must not depend on the GUI (principle III)" >&2
    exit 1
fi
echo "all checks passed"
