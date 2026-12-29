#!/bin/sh
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
SCRIPT="$HERE/System/launch_frontend.sh"

# The script sets the kernel's core_pattern, which root on a desktop would really change.
if [ "$(id -u)" = 0 ]; then
	echo "launch: skipped, not to be run as root"
	exit 0
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT HUP INT TERM
SYS="$TMP/card/System"
RUN="$TMP/run"
mkdir -p "$SYS" "$RUN"

fail() {
	echo "$*" >&2
	exit 1
}

# Notes whether the hold was there when the light was first set.
cat > "$SYS/led.sh" <<-SH
	#!/bin/sh
	[ ! -e "$RUN/omega-led.hold" ] || echo "\$1" >> "$TMP/held"
	echo "\$1" >> "$TMP/led.log"
SH
printf '#!/bin/sh\n' > "$SYS/boot.sh"

# There is no omega-zero in this card's System, so the exec at the script's end always fails.
launch() {
	OMEGA_ROOT="$TMP/card" AGS_RUN="$RUN" sh "$SCRIPT" > /dev/null 2>&1 || true
}

: > "$RUN/omega-led.hold"
launch
[ ! -e "$RUN/omega-led.hold" ] || fail "a hold left by a dead frontend outlived the next start"
grep -q once "$TMP/led.log" || fail "the light was not set at the start"
[ ! -e "$TMP/held" ] || fail "the light was set while the stale hold was still there"

# led.sh outlives a frontend that dies, and the next start then leaves it alone.
echo $$ > "$RUN/omega-led.pid"
: > "$RUN/omega-led.hold"
launch
[ ! -e "$RUN/omega-led.hold" ] || fail "a hold outlived the start beside a led.sh still running"

echo "launch: all passed"
