#!/bin/sh
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
SCRIPT="$HERE/System/boot.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT HUP INT TERM
CONFIG="$TMP/card/Config"
SSH="$TMP/root/.ssh"
KEYS="$SSH/authorized_keys"
MOUNTS="$TMP/mounts"

# macOS has no setsid
if ! command -v setsid > /dev/null 2>&1; then
	mkdir -p "$TMP/bin"
	printf '#!/bin/sh\nexec "$@"\n' > "$TMP/bin/setsid"
	chmod +x "$TMP/bin/setsid"
	PATH="$TMP/bin:$PATH"
fi

# a mount that binds with a link in the folder's place, and notes itself as the kernel does. With
# $TMP/no-mount there it fails
mkdir -p "$TMP/bin"
cat > "$TMP/bin/mount" <<-SH
	#!/bin/sh
	echo "\$*" >> "$TMP/mount.log"
	[ ! -e "$TMP/no-mount" ] || exit 1
	[ "\$1" = --bind ] || exit 1
	mv "\$3" "\$3.image" && ln -s "\$2" "\$3"
	echo "/dev/mmcblk0p6 \$3 ext4 rw,noatime,data=ordered 0 0" >> "$MOUNTS"
SH
chmod +x "$TMP/bin/mount"
PATH="$TMP/bin:$PATH"

fail() {
	echo "$*" >&2
	exit 1
}

setup() {
	if grep -q ' / ext4 rw' "$MOUNTS" 2>/dev/null; then
		[ ! -e "$TMP/mount.log" ] || fail "mounted a home with / writable"
	fi
	rm -rf "$TMP/card" "$TMP/run" "$TMP/root" "$TMP/mount.log"
	mkdir -p "$CONFIG" "$TMP/run" "$TMP/root"
	echo '/dev/root / ext4 rw,relatime,data=ordered 0 0' > "$MOUNTS"
}

boot() {
	OMEGA_ROOT="$TMP/card" AGS_RUN="$TMP/run" AGS_SSH_DIR="$SSH" \
		AGS_MOUNTS="$MOUNTS" sh "$SCRIPT" 2>&1
}

# waits up to five seconds for a file to have something in it
wait_for() {
	n=0
	while [ ! -s "$1" ]; do
		n=$((n + 1))
		[ "$n" -le 50 ] || fail "$2"
		sleep 0.1
	done
}

setup
[ -z "$(boot)" ] || fail "a card with neither file said something"
[ ! -e "$SSH" ] || fail "a card with no keys made an .ssh folder"
[ ! -e "$TMP/run/omega-boot" ] || fail "a card with no boot.sh was noted as having run one"

setup
printf '# laptop\r\nssh-ed25519 AAAA one\r\n\r\nssh-ed25519 BBBB two' > "$CONFIG/authorized_keys"
[ "$(boot)" = "added 2 ssh key(s)" ] || fail "did not say it added two keys"
[ "$(cat "$KEYS")" = "$(printf 'ssh-ed25519 AAAA one\nssh-ed25519 BBBB two')" ] \
	|| fail "wrong keys: [$(cat "$KEYS")]"
# shellcheck disable=SC2012 # stat differs between Linux and macOS
[ "$(ls -ld "$SSH" | cut -c1-10)" = "drwx------" ] || fail ".ssh is open to others"
# shellcheck disable=SC2012
[ "$(ls -l "$KEYS" | cut -c1-10)" = "-rw-------" ] || fail "authorized_keys is open to others"
[ -z "$(boot)" ] || fail "a second start said something"
[ "$(grep -c . "$KEYS")" = 2 ] || fail "a second start added the keys again"

setup
mkdir -p "$SSH"
printf 'ssh-rsa CCCC already here' > "$KEYS"
echo 'ssh-ed25519 AAAA one' > "$CONFIG/authorized_keys"
boot > /dev/null
[ "$(cat "$KEYS")" = "$(printf 'ssh-rsa CCCC already here\nssh-ed25519 AAAA one')" ] \
	|| fail "did not keep the key already there on its own line: [$(cat "$KEYS")]"
: > "$CONFIG/authorized_keys"
boot > /dev/null
[ "$(grep -c . "$KEYS")" = 2 ] || fail "an empty file on the card took keys away"

setup
echo 'ssh-ed25519 AAAA one' > "$CONFIG/authorized_keys"
echo "in the way" > "$SSH"
echo "echo ran > '$TMP/ran'" > "$CONFIG/boot.sh"
boot | grep -q "could not add the ssh keys" || fail "did not say the keys could not be added"
wait_for "$TMP/ran" "a failure with the keys kept boot.sh from running"

# BaseOS with a read-only /: root's home is a copy in RAM, with what the image keeps in it
read_only() {
	rm -rf "$TMP/root" "$TMP/root.image" "$TMP/run"
	mkdir -p "$TMP/root" "$TMP/run"
	ln -s /data/cache "$TMP/root/.cache"
	printf '%s\n' 'rootfs / rootfs rw 0 0' '/dev/root / ext4 ro,relatime,data=ordered 0 0' \
		'/dev/mmcblk0p6 /data ext4 rw,noatime,data=ordered 0 0' > "$MOUNTS"
}
setup
read_only
[ -z "$(boot)" ] || fail "a read-only / with no keys said something"
[ ! -e "$TMP/mount.log" ] || fail "a card with no keys had a home mounted"
echo 'ssh-ed25519 AAAA one' > "$CONFIG/authorized_keys"
[ "$(boot)" = "added 1 ssh key(s)" ] || fail "did not add a key with / read-only"
[ "$(cat "$TMP/mount.log")" = "--bind $TMP/run/omega-root $TMP/root" ] \
	|| fail "wrong mount: [$(cat "$TMP/mount.log")]"
[ "$(cat "$KEYS")" = "ssh-ed25519 AAAA one" ] || fail "the key is not in root's home"
[ ! -e "$TMP/root.image/.ssh" ] || fail "wrote to the read-only home"
[ "$(readlink "$TMP/root/.cache")" = /data/cache ] || fail "lost what the image keeps in /root"
[ -z "$(boot)" ] || fail "a second start with / read-only said something"
[ "$(grep -c . "$TMP/mount.log")" = 1 ] || fail "a second start mounted the home again"

# a key changed on the card is the only one after the next boot
read_only
echo 'ssh-ed25519 BBBB two' > "$CONFIG/authorized_keys"
[ "$(boot)" = "added 1 ssh key(s)" ] || fail "the next boot did not add the key"
[ "$(cat "$KEYS")" = "ssh-ed25519 BBBB two" ] || fail "a key taken off the card came back"

setup
read_only
echo 'ssh-ed25519 AAAA one' > "$CONFIG/authorized_keys"
echo "echo ran > '$TMP/ran'" > "$CONFIG/boot.sh"
rm -f "$TMP/ran"
: > "$TMP/no-mount"
boot | grep -q "could not add the ssh keys" || fail "did not say the home could not be mounted"
wait_for "$TMP/ran" "a failed mount kept boot.sh from running"
rm -f "$TMP/no-mount" "$TMP/run/omega-root/.cache"
[ "$(boot)" = "added 1 ssh key(s)" ] || fail "a start after a failed mount did not add the key"
[ "$(readlink "$TMP/root/.cache")" = /data/cache ] || fail "a failed mount left a bad copy"

# a daemon that never ends must not hold up the start, and a crash must not start a second one
setup
rm -f "$TMP/ran"
cat > "$CONFIG/boot.sh" <<-SH
	echo "\$\$ \$PWD" >> "$TMP/ran"
	echo hello
	exec sleep 20
SH
before="$(date +%s)"
[ "$(boot)" = "started Config/boot.sh" ] || fail "did not say it started boot.sh"
[ $(($(date +%s) - before)) -lt 10 ] || fail "the start waited for boot.sh"
wait_for "$TMP/ran" "boot.sh did not run"
wait_for "$TMP/run/omega-boot/log" "boot.sh's output was not kept"
read -r pid dir < "$TMP/ran"
kill -0 "$pid" 2>/dev/null || fail "boot.sh did not outlive the start"
[ "$dir" = "/" ] || fail "boot.sh ran in $dir, which it holds"
[ -z "$(boot)" ] || fail "a second start in the same boot started boot.sh again"
sleep 0.3
[ "$(grep -c . "$TMP/ran")" = 1 ] || fail "boot.sh ran twice in one boot"
kill "$pid"

# a script that waits for its daemon holds nothing on the card, and Windows line endings are fine
setup
rm -f "$TMP/ran"
# shellcheck disable=SC2016 # boot.sh's own $$ and $0
printf 'echo "$$ $0" > "%s"\r\nsleep 1\r\necho done\r\n' "$TMP/ran" > "$CONFIG/boot.sh"
boot > /dev/null
wait_for "$TMP/ran" "a boot.sh with Windows line endings did not run"
read -r pid script < "$TMP/ran"
case "$script" in
"$TMP/run/"*) ;;
*) fail "boot.sh ran from $script, which it holds open" ;;
esac
wait_for "$TMP/run/omega-boot/log" "boot.sh did not run to its end"
[ "$(cat "$TMP/run/omega-boot/log")" = "done" ] \
	|| fail "boot.sh said: [$(cat "$TMP/run/omega-boot/log")]"

echo "boot: ok"
