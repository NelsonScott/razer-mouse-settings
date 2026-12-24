#!/usr/bin/env bash
# The one entry point for tests, by cost.
#
#   scripts/test.sh small     unit + integration tests (cargo test): no display,
#                             no mouse, no network. Under a second once built.
#                             Run before every commit.
#   scripts/test.sh medium    fmt --check, clippy -D warnings, the data file
#                             checks CI runs, and the headless UI QA
#                             (scripts/qa.sh: mock mouse on a private Xvfb).
#                             About 3.5 minutes. Run before merging.
#   scripts/test.sh heavy     the installed Flatpak through the same UI QA,
#                             then the one step that needs a person and a real
#                             mouse. Run before a release.
#   scripts/test.sh all       small, then medium, then heavy; stops at the
#                             first failure.
#
# Needs: flatpak (everything runs in the GNOME SDK through scripts/dev.sh).
# medium and heavy also need Xvfb, xdotool and ImageMagick on the host; heavy
# needs the app installed (scripts/install.sh). Nothing here ever writes to a
# real mouse or to the real desktop settings.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${ROOT}"
APP_ID=xyz.scottnelson.RazerMouseSettings

step() { # step <label> <command...>: run it, print how long it took
    local label=$1 t0=${SECONDS}
    shift
    echo "== ${label}"
    "$@"
    echo "== ${label}: ok ($(( SECONDS - t0 )) s)"
}

need() { # need <tier> <tool...>: stop with a clear message if one is missing
    local tier=$1 missing=()
    shift
    for tool in "$@"; do
        command -v "${tool}" >/dev/null 2>&1 || missing+=("${tool}")
    done
    if (( ${#missing[@]} )); then
        echo "test.sh ${tier}: missing on this machine: ${missing[*]}" >&2
        exit 1
    fi
}

# A data file check CI always runs; here it runs when its tool is installed
# and says so when it is not (never a silent skip).
data_check() { # data_check <tool> <args...>
    if command -v "$1" >/dev/null 2>&1; then
        step "$1" "$@"
    else
        echo "== $1: NOT RUN (not installed here; CI runs it)"
    fi
}

small() {
    step "cargo test" scripts/dev.sh test
}

medium() {
    need medium Xvfb xdotool import magick
    step "cargo fmt --check" scripts/dev.sh fmt --check
    step "cargo clippy" scripts/dev.sh clippy --all-targets -- -D warnings
    data_check desktop-file-validate "data/${APP_ID}.desktop"
    data_check appstreamcli validate --no-net "data/${APP_ID}.metainfo.xml"
    data_check udevadm verify data/70-razer-mouse.rules
    step "headless UI QA (mock mouse)" scripts/qa.sh
    echo "Look at the screenshots in target/qa/shots."
}

heavy() {
    need heavy Xvfb xdotool import magick
    if ! flatpak info --user "${APP_ID}" >/dev/null 2>&1; then
        echo "test.sh heavy: the Flatpak is not installed; run scripts/install.sh first" >&2
        exit 1
    fi
    step "headless UI QA of the installed Flatpak (mock mouse)" \
        scripts/qa.sh --installed "${ROOT}/target/qa/shots-installed"
    cat <<'EOF'
Look at the screenshots in target/qa/shots-installed.
By hand, with a real mouse plugged in (read-only: every write is refused):
    MOUSE_READONLY=1 flatpak run xyz.scottnelson.RazerMouseSettings
EOF
}

case "${1:-}" in
    small) small ;;
    medium) medium ;;
    heavy) heavy ;;
    all) small; medium; heavy ;;
    *) echo "usage: scripts/test.sh small|medium|heavy|all" >&2; exit 2 ;;
esac
