#!/bin/bash
# Run against isolated data directories. Never install over a user's application.
set -euo pipefail
usage() {
    echo "Usage: scripts/verify-macos.sh [--clients] [--browser] [--package] [--previous-bin DIR]"
}
package=0
clients=0
browser=0
previous=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --clients) clients=1 ;;
        --browser) browser=1 ;;
        --package) package=1 ;;
        --previous-bin)
            [[ $# -ge 2 && -d "$2" ]] || { usage >&2; exit 2; }
            previous=$(cd "$2" && pwd -P)
            package=1
            shift
            ;;
        --help|-h) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
    shift
done

cd "$(dirname "$0")/.."
bundle="项目一览.app"
if [[ -n "$previous" && "$previous" == "$PWD/dist/$bundle/Contents/MacOS" ]]; then
    echo "Use a copy of the previous bundle outside dist before packaging." >&2
    exit 2
fi
if [[ "$(uname -s)/$(uname -m)" != Darwin/arm64 ]]; then
    echo "Use an Apple Silicon Mac with an active graphical session." >&2
    exit 1
fi

export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_TARGET_DIR="$PWD/target"
export PEEK_TEST_BIN="$CARGO_TARGET_DIR/debug"
export PYTHONPYCACHEPREFIX="$CARGO_TARGET_DIR/pycache"
export PYTHONUTF8=1
unset GPUI_KIT_DRIVER PEEK_TEST_BROWSER PROJECT_PEEK_HOME PYTHONOPTIMIZE CARGO_BUILD_TARGET
logs="$CARGO_TARGET_DIR/acceptance-macos"
mkdir -p "$logs"
log="$logs/$(date '+%Y%m%d-%H%M%S').log"
exec > >(tee "$log") 2>&1
date -u
sw_vers
sysctl hw.model hw.ncpu hw.memsize
rustc -Vv
cargo --version
xcodebuild -version
python3 --version
node --version
npm --version
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --features project-peek-desktop/ui-driver -- -D warnings
cargo test --workspace --locked -- --include-ignored
cargo build --workspace --locked --features project-peek-desktop/ui-driver
for test in e2e recovery ui_smoke ui_live; do
    python3 "scripts/$test.py"
done
if (( browser )); then
    python3 scripts/ui_stress.py --browser
else
    python3 scripts/ui_stress.py
fi
if (( clients )); then
    python3 scripts/client_check.py
    python3 scripts/client_race.py
fi

if (( package )); then
    scripts/package-macos.sh
    version=$(plutil -extract CFBundleShortVersionString raw "dist/$bundle/Contents/Info.plist")
    dmg="Project-Peek-$version-macOS-arm64.dmg"
    (cd dist && shasum -a 256 -c "$dmg.sha256")
    volume=$(mktemp -d "$CARGO_TARGET_DIR/preview-XXXXXX")
    hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$volume" "dist/$dmg"
    trap 'hdiutil detach "$volume" && { [[ ! -d "$volume" ]] || rmdir "$volume"; }' EXIT
    export PEEK_TEST_BIN="$volume/$bundle/Contents/MacOS"
    codesign --verify --strict --deep "$volume/$bundle"
    for key in CFBundleName CFBundleDisplayName; do
        test "$(plutil -extract "$key" raw "$volume/$bundle/Contents/Info.plist")" = "项目一览"
    done
    test "$(plutil -extract CFBundleIdentifier raw "$volume/$bundle/Contents/Info.plist")" = app.projectpeek.desktop
    test "$(readlink "$volume/Applications")" = /Applications
    for name in desktop daemon mcp; do
        cmp "$PEEK_TEST_BIN/project-peek-$name" "dist/$bundle/Contents/MacOS/project-peek-$name"
    done
    if [[ -n "$previous" ]]; then
        python3 scripts/verify_install.py --previous-bin "$previous"
    else
        python3 scripts/verify_install.py
    fi
    python3 scripts/e2e.py
    python3 scripts/recovery.py
    if (( clients )); then
        python3 scripts/client_check.py
    fi
    hdiutil detach "$volume"
    trap - EXIT
    [[ ! -d "$volume" ]] || rmdir "$volume"
fi
printf 'Automated macOS checks passed. Log %s\n' "$log"
