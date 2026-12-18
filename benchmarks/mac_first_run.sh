#!/bin/bash
# Run only from a new disposable macOS account. Keep quarantine attributes.
set -eu
test "$(/usr/bin/uname -s)" = Darwin
test "${DISPOSABLE_ACCOUNT:-}" = yes
zip="$1"
test "$(shasum -a 256 "$zip" | cut -d' ' -f1)" = "$(awk 'NR==1 {print $1}' "$zip.sha256")"
base=$(mktemp -d)
ditto -x -k "$zip" "$base/中文 路径"
app="$base/中文 路径/FolioTrail.app"
codesign -dv --verbose=4 "$app" || echo "Signature inspection failed"
spctl -a -vv "$app" || echo "Gatekeeper assessment failed"
mkdir "$HOME/临时测试"
echo sample > "$HOME/临时测试/报告.txt"
echo "Record any prompts. Rename 报告.txt to new.txt in 临时测试, then quit."
open -W "$app"
grep -qx sample "$HOME/临时测试/new.txt"
open -W "$app"
