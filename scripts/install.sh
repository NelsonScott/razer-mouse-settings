#!/usr/bin/env bash
# Builds Razer Mouse Settings as a Flatpak from this checkout and installs it
# for the current user (no root). The app then shows up in the GNOME launcher like any other.
#
#   scripts/install.sh                  build + install (or reinstall)
#   scripts/install.sh --host-settings  the same, plus the GNOME pointer speed
#                                       row (local use only, see below)
#   scripts/install.sh --uninstall      remove it again
#
# Needs `flatpak` (and `jq` for --host-settings). The GNOME SDK, the Rust SDK
# extension and flatpak-builder (as the org.flatpak.Builder app, unless a
# host flatpak-builder exists) are installed per-user from Flathub on first
# run.
#
# --host-settings merges packaging/flatpak/host-settings.json into the
# manifest: it builds dconf's GIO module and adds the legacy direct-dconf
# permissions, so the sandboxed app can change the desktop's pointer speed.
# Off by default and never shipped: the public build hides that row.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_ID="xyz.scottnelson.RazerMouseSettings"
MANIFEST="${ROOT}/packaging/flatpak/${APP_ID}.json"
WORK="${XDG_CACHE_HOME:-${HOME}/.cache}/razer-mouse-settings-dev"

command -v flatpak >/dev/null || { echo "install.sh: flatpak is not installed" >&2; exit 1; }

case "${1:-}" in
    --uninstall)
        flatpak uninstall --user -y --noninteractive "${APP_ID}"
        exit 0
        ;;
    --host-settings)
        command -v jq >/dev/null || { echo "install.sh: --host-settings needs jq" >&2; exit 1; }
        # Next to the public manifest, so its relative paths still work
        # (git-ignored).
        LOCAL="${ROOT}/packaging/flatpak/.${APP_ID}.host-settings.json"
        jq --slurpfile extra "${ROOT}/packaging/flatpak/host-settings.json" '
            ."finish-args" += $extra[0]."finish-args"
            | .modules = $extra[0]."modules-before" + .modules
        ' "${MANIFEST}" >"${LOCAL}"
        MANIFEST="${LOCAL}"
        echo "local build with host settings: ${MANIFEST}"
        ;;
    "") ;;
    *)
        echo "usage: scripts/install.sh [--host-settings | --uninstall]" >&2
        exit 2
        ;;
esac

flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo

if command -v flatpak-builder >/dev/null; then
    builder=(flatpak-builder)
else
    if ! flatpak info org.flatpak.Builder >/dev/null 2>&1; then
        flatpak install --user -y --noninteractive flathub org.flatpak.Builder
    fi
    builder=(flatpak run org.flatpak.Builder)
fi

mkdir -p "${WORK}"
"${builder[@]}" --user --install-deps-from=flathub --force-clean \
    --state-dir="${WORK}/flatpak-state" --repo="${WORK}/flatpak-repo" \
    "${WORK}/flatpak-build" "${MANIFEST}"

flatpak install --user -y --noninteractive --reinstall "${WORK}/flatpak-repo" "${APP_ID}"

echo
echo "installed ${APP_ID} (user). Launch it from the app grid, or: flatpak run ${APP_ID}"
