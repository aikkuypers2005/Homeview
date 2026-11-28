#!/usr/bin/env bash
# Stages files from outside os/ into os/.stage/ so Rugix Bakery can consume them
# without copying or modifying deploy/ or crates/.
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/.." && pwd)"
stage_dir="$script_dir/.stage"

homeview_bin="${1:-${HOMEVIEW_BIN:-$repo_root/target/release/homeview}}"
if [ ! -f "$homeview_bin" ]; then
    echo "Error: Homeview binary not found at $homeview_bin" >&2
    echo "Build it first with: HOMEVIEW_UPDATE_REPOSITORY=aikkuypers2005/Homeview cargo build --release --locked -p homeview-ui" >&2
    exit 1
fi

version="$(sed -n '/^\[workspace\.package\]/,/^\[workspace\.dependencies\]/s/^version *= *"\(.*\)"/\1/p' "$repo_root/Cargo.toml")"
if [ -z "$version" ]; then
    echo "Error: Could not read workspace version from $repo_root/Cargo.toml" >&2
    exit 1
fi

commit="$(git -C "$repo_root" rev-parse --short=7 HEAD 2>/dev/null || echo "unknown")"
build_time="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
image_tag="${version}-${commit}"
full_version="${version}+${commit} (built ${build_time})"

rm -rf "$stage_dir"
mkdir -p "$stage_dir/bin" "$stage_dir/polkit" "$stage_dir/udev"

cp "$homeview_bin" "$stage_dir/bin/homeview"
chmod 755 "$stage_dir/bin/homeview"

printf '%s\n' "$full_version" > "$stage_dir/homeos-version"
printf '%s\n' "$image_tag" > "$stage_dir/homeos-image-tag"

# Adapt the polkit rules from deploy/ at build time so the user name ("homeview")
# never drifts from the upstream deploy/ files (which target user "pi").
for rule in 50-homeview-network.rules 50-homeview-power.rules 50-homeview-time.rules; do
    out_rule="$stage_dir/polkit/$rule"
    sed 's/subject\.user === "pi"/subject.user === "homeview"/g' \
        "$repo_root/deploy/$rule" > "$out_rule"
    if ! grep -q 'subject\.user === "homeview"' "$out_rule" || grep -q 'subject\.user === "pi"' "$out_rule"; then
        echo "Error: $out_rule does not target user 'homeview' after adapting deploy/$rule" >&2
        exit 1
    fi
done

cp "$repo_root/deploy/99-backlight.rules" "$stage_dir/udev/99-backlight.rules"

echo "Staged HomeOS build inputs ($full_version) into $stage_dir"
