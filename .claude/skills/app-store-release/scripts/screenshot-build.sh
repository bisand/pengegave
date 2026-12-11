#!/bin/zsh
# A throwaway iOS simulator build of native/ that talks to the local demo server instead of
# pengegave.eu, and takes its start page from PG_START (pass it with SIMCTL_CHILD_PG_START=...
# to `xcrun simctl launch`). The source change is reverted when the build ends; never commit it.
# Prints the .app path. Run from the repo root.
set -euo pipefail
LIB=native/src/lib.rs
if ! git diff --quiet -- $LIB; then echo "$LIB has uncommitted changes; commit or stash them first" >&2; exit 1; fi
trap 'git checkout -q -- '$LIB EXIT
python3 - $LIB <<'PY'
import sys
p = sys.argv[1]; s = open(p).read()
base = 'const BASE: &str = "https://pengegave.eu";'
start = 'let start = Url::parse(BASE)?.join("/app")?;'
assert base in s and start in s, "native/src/lib.rs changed shape: update screenshot-build.sh"
s = s.replace(base, 'const BASE: &str = "http://127.0.0.1:3077";')
s = s.replace(start, 'let start = Url::parse(BASE)?.join(&std::env::var("PG_START").unwrap_or("/app".into()))?;')
open(p, "w").write(s)
PY
(cd native && cargo tauri ios build --debug --target aarch64-sim >&2)
echo "$PWD/native/gen/apple/build/arm64-sim/Pengegave.app"
