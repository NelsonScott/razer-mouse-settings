#!/usr/bin/env bash
# Headless QA in mock mode: a private Xvfb display, the real UI against the
# fake mouse, screenshots of every state and checks on what was "sent".
# Never touches the real mouse, the real pointer speed or the live desktop.
#
#   scripts/qa.sh [--installed] [shots-dir]      default dir: target/qa/shots
#
# --installed runs the installed Flatpak (still MOUSE_MOCK=1, always) instead
# of the dev build. XDG_CURRENT_DESKTOP is GNOME unless a scenario says
# otherwise, so the pointer speed row shows (with in-memory settings).
#
# LOOK at every PNG afterwards. Click positions are window coordinates of the
# default 520 px wide layout (two saved speeds 1600 and 3200 unless a
# scenario says otherwise); the dialog follows the window size. The DPI slider's knob runs from x 74 (100 DPI) to x 449
# (20000) at y 172; 1600 is at x 270. Chips are at y 221.
# GSK_RENDERER=gl (llvmpipe): the cairo renderer leaves stale pixels under Xvfb
# when content moves (a ghost "Factory levels" after the error line appears).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INSTALLED=""
if [[ "${1:-}" == "--installed" ]]; then
    INSTALLED=1
    shift
fi
OUT="$(realpath -m "${1:-${ROOT}/target/qa/shots}")"
LOGS="${ROOT}/target/qa"
mkdir -p "${OUT}"
cd "${ROOT}"
if [[ -n "${INSTALLED}" ]]; then
    flatpak info --user xyz.scottnelson.RazerMouseSettings | grep -E 'Commit|Date'
else
    scripts/dev.sh build 2>&1 | tail -1
fi

for n in $(seq 90 99); do
    [[ -e /tmp/.X11-unix/X${n} ]] || { DISP=${n}; break; }
done
Xvfb ":${DISP}" -screen 0 1280x1000x24 -nolisten tcp >"${LOGS}/xvfb.log" 2>&1 &
XPID=$!
APP=""
cleanup() {
    [[ -n "${APP}" ]] && kill -TERM -- "-${APP}" 2>/dev/null || true
    kill "${XPID}" 2>/dev/null || true
}
trap cleanup EXIT
trap 'echo "qa.sh: stopped at line ${LINENO}"' ERR
export DISPLAY=":${DISP}"
unset WAYLAND_DISPLAY
sleep 1

FAIL=0
check() { # check <label> <command...>
    local label=$1; shift
    if "$@"; then echo "ok    ${label}"; else echo "FAIL  ${label}"; FAIL=1; fi
}

start() { # start <name> [ENV=VAL...]
    local name=$1; shift
    rm -f "${LOGS}/${name}.log"
    local vars=(GDK_BACKEND=x11 GSK_RENDERER=gl XDG_CURRENT_DESKTOP=GNOME MOUSE_MOCK=1 "MOUSE_MOCK_LOG=${LOGS}/${name}.log" "$@")
    if [[ -n "${INSTALLED}" ]]; then
        local args=(--nosocket=wayland --socket=x11 "--filesystem=${LOGS}")
        for v in "${vars[@]}"; do args+=("--env=${v}"); done
        # MOUSE_MOCK=1 last, so nothing above can turn it off.
        setsid flatpak run "${args[@]}" --env=MOUSE_MOCK=1 xyz.scottnelson.RazerMouseSettings >"${LOGS}/${name}.out" 2>&1 &
    else
        env "${vars[@]}" MOUSE_MOCK=1 setsid scripts/dev.sh run >"${LOGS}/${name}.out" 2>&1 &
    fi
    APP=$!
    # Poll rather than `search --sync`, which errors out (and set -e quits)
    # when it races a window that is being destroyed.
    WID=""
    for _ in $(seq 240); do
        WID=$(xdotool search --onlyvisible --name '^Razer Mouse Settings$' 2>/dev/null | head -1 || true)
        [[ -n "${WID}" ]] && break
        sleep 0.25
    done
    [[ -n "${WID}" ]] || { echo "FAIL  ${name}: no window after 60 s"; exit 1; }
    sleep 2
    WID=$(xdotool search --onlyvisible --name '^Razer Mouse Settings$' 2>/dev/null | head -1 || true)
}
stop() {
    kill -TERM -- "-${APP}" 2>/dev/null || true
    for _ in $(seq 40); do
        xdotool search --onlyvisible --name '^Razer Mouse Settings$' >/dev/null 2>&1 || break
        sleep 0.25
    done
    APP=""
}
shot() { import -window "${WID}" "${OUT}/$1.png"; }
click() { xdotool mousemove --window "${WID}" "$1" "$2" click 1; }
park() { xdotool mousemove --window "${WID}" 260 90; }
geom() { xdotool getwindowgeometry "${WID}" | sed -n 's/.*Geometry: \([0-9]*x[0-9]*\)/\1/p'; }
width() { geom | cut -dx -f1; }
height() { geom | cut -dx -f2; }
# The confirm dialog's Restore button follows the window size.
restore_btn() { click "$(( $(width) / 2 + 83 ))" "$(( $(height) / 2 + 58 ))"; }
more() { click 250 419; sleep 1.2; }
drag() { # drag <from-x> <to-x> on the DPI slider, in small steps
    xdotool mousemove --window "${WID}" "$1" 172 mousedown 1
    for x in $(seq "$1" 8 "$2"); do xdotool mousemove --window "${WID}" "${x}" 172; sleep 0.05; done
    xdotool mousemove --window "${WID}" "$2" 172; xdotool mouseup 1
}
# DPI values of the set-DPI writes, in order.
dpis() { grep -oE '04/05 \[01 [0-9a-f]{2} [0-9a-f]{2}' "${LOGS}/$1.log" | awk '{printf "%d ", strtonum("0x"$3$4)}' | sed 's/ $//'; }
# The writes the fake received, one "cc/ii [args]" per line.
writes() { grep -E ' (04/06|04/05|00/05) ' "${LOGS}/$1.log" 2>/dev/null | cut -d' ' -f2- || true; }
# Expected set levels: args padded with zeros to the report's 38 bytes.
levels() { local a=($1); while (( ${#a[@]} < 38 )); do a+=(00); done; echo "04/06 [${a[*]}]"; }
# Colour of one pixel of a shot, as "r g b" 0..255.
pixel() { magick "${OUT}/$1.png" -format '%[fx:int(255*p{'"$2"','"$3"'}.r)] %[fx:int(255*p{'"$2"','"$3"'}.g)] %[fx:int(255*p{'"$2"','"$3"'}.b)]' info:; }

TWO=(MOUSE_MOCK_LEVELS=1600,3200 MOUSE_MOCK_ACTIVE=1)
DARK=ADW_DEBUG_COLOR_SCHEME=prefer-dark
LIGHT=ADW_DEBUG_COLOR_SCHEME=prefer-light
FACTORY="$(levels '01 02 05 01 03 20 03 20 00 00 02 07 08 07 08 00 00 03 0f a0 0f a0 00 00 04 23 28 23 28 00 00 05 4e 20 4e 20 00 00')
04/05 [01 07 08 07 08 00 00]"

start full-dark "${DARK}" "${TWO[@]}"
shot full-dark
check "default size is 520 wide ($(geom))" test "$(width)" -eq 520
check "full view reads only" test -z "$(writes full-dark)"
FULL_H=$(height)
stop

start full-light "${LIGHT}" "${TWO[@]}"
shot full-light
stop

start one "${DARK}" MOUSE_MOCK_LEVELS=1600
shot one-speed
check "one saved speed reads only" test -z "$(writes one)"
stop

start five "${LIGHT}"
shot five-speeds
stop

start more "${DARK}" "${TWO[@]}"
h1=$(height); more; h2=$(height)
shot more-open
check "More opens and the window grows to fit, ${h1}px -> ${h2}px" test "${h2}" -gt "$((h1 + 100))"
click 382 464; sleep 1.5
check "More: report rate 500 Hz sent" test "$(writes more)" = "00/05 [02]"
more; h3=$(height)
check "More closes and the window shrinks back (${h3}px)" test "${h3}" -eq "${h1}"
stop

start empty "${DARK}" MOUSE_MOCK_UNPLUGGED=1
shot empty
check "empty state is short ($(height)px)" test "$(height)" -lt 400
stop

start no-access "${DARK}" MOUSE_MOCK_NO_ACCESS=1
shot no-access
check "no access: nothing sent" test ! -s "${LOGS}/no-access.log"
stop

start not-gnome "${DARK}" "${TWO[@]}" XDG_CURRENT_DESKTOP=KDE
shot not-gnome
check "not GNOME: pointer speed row hidden, shorter window ($(height) < ${FULL_H})" test "$(height)" -lt "$((FULL_H - 40))"
check "not GNOME: logged why" grep -q "pointer speed hidden" "${LOGS}/not-gnome.out"
stop

# Another Razer model: read, shown, never written. Copy report reads again.
start untested "${LIGHT}" MOUSE_MOCK_PRODUCT=008a "MOUSE_MOCK_NAME=Razer Razer Viper Mini"
shot untested-light
n=$(grep -c ' 04/86 ' "${LOGS}/untested.log")
click 104 212; sleep 1.5; park
shot untested-copied
check "untested: Copy report read every value once more" test "$(grep -c ' 04/86 ' "${LOGS}/untested.log")" -eq "$((n + 1))"
check "untested: report copied (9 lines)" grep -q "Copy report: 9 lines copied" "${LOGS}/untested.out"
for xy in "100 330" "260 330" "450 220"; do click ${xy}; sleep 0.5; done
xdotool key Right Right; sleep 1.5
check "untested: clicks, keys and the slider send nothing" test -z "$(writes untested)"
stop
start untested-dark "${DARK}" MOUSE_MOCK_PRODUCT=008a "MOUSE_MOCK_NAME=Razer Razer Viper Mini"
shot untested-dark
stop

start no-profile "${DARK}" "${TWO[@]}" MOUSE_MOCK_NO_PROFILE=1
shot no-profile
check "unknown profile: the levels were still read" grep -q ' 04/86 ' "${LOGS}/no-profile.log"
stop

start unreadable "${DARK}" "${TWO[@]}" MOUSE_MOCK_FAIL_READS=3
sleep 3
shot unreadable
check "refused reads: not 'No supported mouse found'" bash -c "! grep -q 'looking for the mouse again' '${LOGS}/unreadable.out'"
stop

start busy "${DARK}" "${TWO[@]}" MOUSE_MOCK_BUSY=2
click 162 221; sleep 2; park
shot busy-switch
check "busy replies: switch still sends each write once" test "$(writes busy | wc -l)" -eq 2
stop

start two-mice "${DARK}" "${TWO[@]}" MOUSE_MOCK_COUNT=2
shot two-mice
stop

start lost "${DARK}" "${TWO[@]}" MOUSE_MOCK_PANIC_AFTER_MS=3500
sleep 4
click 162 221; sleep 1.5
shot lost-contact
check "lost contact: the worker stopped" grep -q "the mouse worker stopped" "${LOGS}/lost.out"
check "lost contact: nothing sent after" test -z "$(writes lost)"
stop

# The slider cannot give the lit speed another speed's value.
start duplicate "${DARK}" "${TWO[@]}"
click 405 124; sleep 0.5
xdotool key ctrl+a; xdotool type --delay 80 3200; xdotool key Return; sleep 1.5; park
shot duplicate
check "duplicate: typing 3200 onto 1600 sends nothing" test -z "$(writes duplicate)"
stop

start switch "${DARK}" "${TWO[@]}"
click 162 221; sleep 1.5; park
shot after-switch
check "switch: chip 3200 sends set levels (active 2 of 2) then set DPI 3200" test "$(writes switch)" = "$(levels '01 02 02 01 06 40 06 40 00 00 02 0c 80 0c 80 00 00')
04/05 [01 0c 80 0c 80 00 00]"
stop

start add "${DARK}" "${TWO[@]}"
click 310 221; sleep 1.5; park
shot after-add
check "add: 3200 exists, so half: 800 1600 3200 with 800 active" test "$(writes add)" = "$(levels '01 01 03 01 03 20 03 20 00 00 02 06 40 06 40 00 00 03 0c 80 0c 80 00 00')
04/05 [01 03 20 03 20 00 00]"
stop

start add-five "${DARK}" MOUSE_MOCK_LEVELS=800,1600,3200,6400 MOUSE_MOCK_ACTIVE=2
click 120 267; sleep 1.5; park
shot after-add-fifth
check "add: the fifth speed is written with count 5" grep -q ' 04/06 \[01 0[1-5] 05 ' "${LOGS}/add-five.log"
stop

start remove "${DARK}" "${TWO[@]}"
click 102 221; sleep 1.5; park
shot after-remove
check "remove the lit 1600: one stage, 3200 active" test "$(writes remove)" = "$(levels '01 01 01 01 0c 80 0c 80 00 00')
04/05 [01 0c 80 0c 80 00 00]"
stop

start keeps-five "${DARK}" MOUSE_MOCK_FIXED_COUNT=1
click 90 221; sleep 1.5; park
shot refused-count
check "refused count: four stages sent, the mouse kept five" grep -q ' 04/06 \[01 04 04 ' "${LOGS}/keeps-five.log"
stop

start refused "${DARK}" "${TWO[@]}" MOUSE_MOCK_REFUSE=3
click 162 221; sleep 1.5; park
shot refused
check "refused: stops after set levels" test "$(writes refused | wc -l)" -eq 1
stop

start drag "${LIGHT}" "${TWO[@]}"
drag 270 330; sleep 1.5; park
shot after-drag
check "slider: one write after the drag" test "$(writes drag | wc -l)" -eq 2
d=$(dpis drag)
check "slider: ${d} DPI is on the 50 step" test "$(( ${d:-1} % 50 ))" -eq 0
check "slider: 1600 dragged past 3200 is written sorted, active 2" grep -q ' 04/06 \[01 02 02 01 0c 80 0c 80 ' "${LOGS}/drag.log"
click 405 124; sleep 0.5
xdotool key ctrl+a; xdotool type --delay 80 12000; xdotool key Return; sleep 1.5; park
shot after-entry-12000
check "number field: 12000 written" grep -q '04/05 \[01 2e e0 2e e0 00 00\]' "${LOGS}/drag.log"
n=$(writes drag | wc -l)
click 405 124; sleep 0.5
xdotool key ctrl+a; xdotool type --delay 80 500; xdotool key Escape; sleep 1.5; park
shot after-entry-escape
check "number field: Esc sends nothing" test "$(writes drag | wc -l)" -eq "${n}"
stop

start slider-end "${DARK}" "${TWO[@]}"
drag 270 460; sleep 1; park
shot slider-at-20000
check "slider: the right end is 20000" test "$(dpis slider-end)" = "20000"
xdotool mousemove --window "${WID}" 300 172; xdotool key Home; sleep 1
xdotool click 4; sleep 1
xdotool key Right; sleep 1
check "slider: Home, wheel up, Right give 100, 150, 200 ($(dpis slider-end))" test "$(dpis slider-end)" = "20000 100 150 200"
stop

start unsaved "${DARK}" MOUSE_MOCK_LEVELS=800,3200 MOUSE_MOCK_DPI=1750
shot unsaved
drag 275 290; sleep 1.5; park
check "unsaved: the slider sends set DPI only" test "$(writes unsaved | cut -c1-5)" = "04/05"
click 455 266; sleep 1.5; park
shot after-save
check "unsaved: Save writes three stages, the new one active" grep -q ' 04/06 \[01 02 03 ' "${LOGS}/unsaved.log"
stop

start factory "${DARK}" "${TWO[@]}"
more; click 446 570; sleep 1.5; park
shot factory-confirm
xdotool key Escape; sleep 1
check "factory: cancel sends nothing" test -z "$(writes factory)"
click 446 570; sleep 1.5; restore_btn; sleep 2; park
shot after-factory
check "factory: 800/1800/4000/9000/20000, 1800 active" test "$(writes factory)" = "${FACTORY}"
stop

start plug "${DARK}" "${TWO[@]}" MOUSE_MOCK_PLUG_AFTER_MS=3000
h1=$(height); sleep 4; h2=$(height)
shot plugged-in-later
check "plugged in later: window grows to fit, ${h1}px -> ${h2}px" test "${h2}" -gt "$((h1 + 100))"
stop

start press "${DARK}" "${TWO[@]}" MOUSE_MOCK_PRESS_AFTER_MS=2500
sleep 4
shot dpi-button-pressed
check "poll sees the DPI button (reads only)" test -z "$(writes press)"
stop

start wide "${DARK}" "${TWO[@]}"
xdotool windowsize "${WID}" 1000 900; sleep 1.5
shot resized-wide
check "resized to 1000x900 ($(geom))" test "$(geom)" = "1000x900"
# The column is 640 wide and centred: empty margins left and right of it.
check "wide: column centred, empty margins ($(pixel resized-wide 120 221))" test "$(pixel resized-wide 120 221)" = "$(pixel resized-wide 990 221)"
xdotool windowsize "${WID}" 400 300; sleep 1.5
shot resized-small
check "resized to the minimum 400x300 ($(geom))" test "$(geom)" = "400x300"
stop

rm -rf "${LOGS}/state"
start remember "${DARK}" "${TWO[@]}" "MOUSE_STATE_DIR=${LOGS}/state"
xdotool windowsize "${WID}" 700 640; sleep 1.5
more; park; xdotool key ctrl+w; sleep 2
check "Ctrl+W closes the window" bash -c "! xdotool search --onlyvisible --name '^Razer Mouse Settings$' >/dev/null 2>&1"
stop
check "size and More saved ($(cat "${LOGS}/state/window-size" 2>/dev/null))" test "$(cat "${LOGS}/state/window-size" 2>/dev/null)" = "700 640 1"
start remember2 "${DARK}" "${TWO[@]}" "MOUSE_STATE_DIR=${LOGS}/state"
shot restored
check "size restored on the next run ($(geom))" test "$(geom)" = "700x640"
check "More restored open" grep -q "More open" "${LOGS}/remember2.out"
stop

# README / AppStream screenshots (copied to data/screenshots/ by hand).
SHOT=(MOUSE_MOCK_LEVELS=800,1600,3200 MOUSE_MOCK_ACTIVE=2)
for scheme in light dark; do
    start "readme-${scheme}" "ADW_DEBUG_COLOR_SCHEME=prefer-${scheme}" "${SHOT[@]}"
    park; sleep 0.5
    shot "screenshot-main-${scheme}"
    more; park; sleep 0.5
    shot "screenshot-more-${scheme}"
    stop
    start "readme-untested-${scheme}" "ADW_DEBUG_COLOR_SCHEME=prefer-${scheme}" "${SHOT[@]}" \
        MOUSE_MOCK_PRODUCT=008a "MOUSE_MOCK_NAME=Razer Razer Viper Mini"
    park; sleep 0.5
    shot "screenshot-untested-${scheme}"
    stop
done
check "screenshots read only" test -z "$(cat "${LOGS}"/readme-*.log | grep -E ' (04/06|04/05|00/05) ' || true)"

echo "screenshots in ${OUT}"
exit "${FAIL}"
