#!/usr/bin/env bash
# Repeatable speed numbers for the app, in mock mode on a private Xvfb display
# (never the real mouse, the real settings or the desktop). About a minute
# once the release build exists.
#
#   scripts/perf.sh [runs] [out-dir]     default: 5 runs, docs/perf
#
# Writes <out-dir>/latest.json and latest.md (git-ignored). baseline.json and
# baseline.md next to them are the committed reference: copy latest.* over
# them when a change is meant to move the numbers.
#
# What is measured, and why:
#   window_ms        launch to a visible window (what a person waits for)
#   state_ms         launch to the mouse fully read (the window shows values)
#   startup_reports  reports sent for that first read; a real mouse costs a
#                    fixed 80 ms each (hidraw.rs), the fake about none
#   poll_reports     reports per 2 s poll while the window is open
#   rss_mb           resident memory once idle (under Xvfb the software GL
#                    renderer is most of it; a real desktop uses less)
#   binary_kb        size of the stripped release binary
# Launch goes through `flatpak run` + `cargo run` (about 0.3 s of the window
# and state times); compare numbers from this script only with each other.
# Needs: flatpak, Xvfb, xdotool.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUNS="${1:-5}"
OUT="$(realpath -m "${2:-${ROOT}/docs/perf}")"
WORK="${ROOT}/target/perf"
BIN="${ROOT}/target/sdk/release/razer-mouse-settings"
REAL_WAIT_MS=80   # hidraw.rs: the pause between sending a report and reading the reply
mkdir -p "${OUT}" "${WORK}"
cd "${ROOT}"

scripts/dev.sh build --release 2>&1 | tail -1

for n in $(seq 80 89); do
    [[ -e /tmp/.X11-unix/X${n} ]] || { DISP=${n}; break; }
done
Xvfb ":${DISP}" -screen 0 1280x1000x24 -nolisten tcp >"${WORK}/xvfb.log" 2>&1 &
XPID=$!
APP=""
cleanup() {
    [[ -n "${APP}" ]] && kill -TERM -- "-${APP}" 2>/dev/null || true
    kill "${XPID}" 2>/dev/null || true
}
trap cleanup EXIT
export DISPLAY=":${DISP}"
unset WAYLAND_DISPLAY
sleep 1

now() { date +%s%3N; }
median() { sort -n | awk '{a[NR]=$1} END {print a[int((NR+1)/2)]}'; }
window() { xdotool search --onlyvisible --name '^Razer Mouse Settings$' 2>/dev/null | head -1 || true; }

WIN=() STATE=() RSS=() STARTUP=0 POLL=0
for i in $(seq "${RUNS}"); do
    log="${WORK}/run-${i}.log"
    rm -f "${log}"
    t0=$(now)
    env GDK_BACKEND=x11 GSK_RENDERER=gl XDG_CURRENT_DESKTOP=GNOME MOUSE_MOCK=1 \
        MOUSE_MOCK_LEVELS=1600,3200 MOUSE_MOCK_ACTIVE=1 "MOUSE_MOCK_LOG=${log}" \
        setsid scripts/dev.sh run --release >"${WORK}/run-${i}.out" 2>&1 &
    APP=$!
    t1=""
    for _ in $(seq 1500); do
        [[ -n "$(window)" ]] && { t1=$(now); break; }
        sleep 0.01
    done
    [[ -n "${t1}" ]] || { echo "perf.sh: no window after 15 s (run ${i})" >&2; exit 1; }
    sleep 3.5   # past one 2 s poll
    # The first read ends where the first gap of more than a second begins
    # (the poll comes 2 s later).
    read -r reports last < <(awk 'NR>1 && $1-prev>1000 {exit} {n++; prev=$1} END {print n, prev}' "${log}")
    polls=$(( $(wc -l <"${log}") - reports ))
    pid=$(pgrep -f "sdk/release/razer-mouse-settings\$" | head -1 || true)
    rss=0
    [[ -n "${pid}" ]] && rss=$(awk '/^VmRSS/ {print int($2/1024)}' "/proc/${pid}/status")
    WIN+=("$(( t1 - t0 ))") STATE+=("$(( last - t0 ))") RSS+=("${rss}")
    STARTUP=${reports} POLL=${polls}
    echo "run ${i}: window $(( t1 - t0 )) ms, state $(( last - t0 )) ms, ${reports} startup reports, ${polls} in one poll, rss ${rss} MB"
    kill -TERM -- "-${APP}" 2>/dev/null || true
    for _ in $(seq 40); do [[ -z "$(window)" ]] && break; sleep 0.1; done
    APP=""
done

win=$(printf '%s\n' "${WIN[@]}" | median)
state=$(printf '%s\n' "${STATE[@]}" | median)
rss=$(printf '%s\n' "${RSS[@]}" | median)
kb=$(( $(stat -c %s "${BIN}") / 1024 ))
commit=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
[[ -z "$(git status --porcelain 2>/dev/null)" ]] || commit="${commit}+changes"

cat >"${OUT}/latest.json" <<EOF
{
  "commit": "${commit}",
  "date": "$(date +%F)",
  "runs": ${RUNS},
  "window_ms": ${win},
  "state_ms": ${state},
  "startup_reports": ${STARTUP},
  "poll_reports": ${POLL},
  "real_mouse_wait_ms_per_report": ${REAL_WAIT_MS},
  "real_mouse_startup_wait_ms": $(( STARTUP * REAL_WAIT_MS )),
  "rss_mb": ${rss},
  "binary_kb": ${kb}
}
EOF
cat >"${OUT}/latest.md" <<EOF
# Speed numbers (${commit}, $(date +%F), median of ${RUNS} runs, mock mouse, Xvfb)

| what | value |
| --- | --- |
| launch to visible window | ${win} ms |
| launch to mouse fully read | ${state} ms |
| reports for the first read | ${STARTUP} |
| the same on a real mouse, fixed waits only (${REAL_WAIT_MS} ms each) | $(( STARTUP * REAL_WAIT_MS )) ms |
| reports per 2 s poll | ${POLL} |
| memory once idle (RSS, software GL) | ${rss} MB |
| release binary | ${kb} kB |

Made by \`scripts/perf.sh\`. Launch includes \`flatpak run\` and \`cargo run\`.
EOF
cat "${OUT}/latest.md"
