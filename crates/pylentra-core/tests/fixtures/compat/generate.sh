#!/usr/bin/env bash
# Usage: generate.sh <tag>...
# Writes <tag>/ next to this script with the files that release writes. Builds outside the
# repository, in $COMPAT_WORK or a new temporary folder.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(git -C "$here" rev-parse --show-toplevel)
work=${COMPAT_WORK:-$(mktemp -d)}
for tag in "$@"; do
    dir=$work/$tag
    core=$dir/src/crates/pylentra-core
    mkdir -p "$dir/src" "$dir/out"
    git -C "$root" archive "$tag" | tar -x -C "$dir/src"
    mkdir -p "$core/examples"
    cp "$here/generate.rs" "$core/examples/generate.rs"
    flags=
    if grep -q '^pub mod snippets;' "$core/src/lib.rs"; then flags+=' --cfg has_snippets'; fi
    if grep -q '^pub mod export;' "$core/src/lib.rs"; then flags+=' --cfg has_export'; fi
    if grep -q 'Result<(String, u32)' "$core/src/export.rs" 2>/dev/null; then flags+=' --cfg export_counts'; fi
    if grep -q 'pub extra: toml::Table' "$core/src/model.rs"; then flags+=' --cfg has_extra'; fi
    (cd "$dir/src" && RUSTFLAGS=$flags CARGO_TARGET_DIR=$dir/target CARGO_INCREMENTAL=0 \
        cargo run --locked -p pylentra-core --example generate -- "$dir/out")
    rm -rf "${here:?}/$tag"
    cp -r "$dir/out" "$here/$tag"
    rm -rf "$dir"
    echo "done $tag"
done
