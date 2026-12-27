#!/bin/sh
# What the card's owner adds to the boot. It lives in Config/, which outlives both an update of
# omega-zero, which replaces System/, and one of BaseOS, which replaces the root filesystem:
#   Config/authorized_keys  SSH keys root may log in with, one a line
#   Config/boot.sh          a script run in the background, as root, once a boot
set -u

CONFIG="${OMEGA_ROOT:-/mnt/sdcard}/Config"
RUN="${AGS_RUN:-/run}"
SSH_DIR="${AGS_SSH_DIR:-/root/.ssh}"

# Adds the keys root does not have yet. It never takes one away, so an empty file or a lost
# card locks nobody out.
add_keys() {
	keys="$SSH_DIR/authorized_keys"
	mkdir -p "$SSH_DIR" && touch "$keys" || return 1
	# dropbear ignores keys that others may write
	chmod 700 "$SSH_DIR" && chmod 600 "$keys" || return 1
	added=0
	cr="$(printf '\r')"
	while IFS= read -r key || [ -n "$key" ]; do
		key="${key%"$cr"}"
		case "$key" in
		'' | '#'*) continue ;;
		esac
		grep -qxF -e "$key" "$keys" && continue
		# a last line with no newline would run into the new key
		[ -z "$(tail -c 1 "$keys")" ] || echo >> "$keys" || return 1
		printf '%s\n' "$key" >> "$keys" || return 1
		added=$((added + 1))
	done < "$CONFIG/authorized_keys"
	[ "$added" -eq 0 ] || echo "added $added ssh key(s)"
}

if [ -f "$CONFIG/authorized_keys" ]; then
	add_keys || echo "could not add the ssh keys to $SSH_DIR"
fi

# Once a boot, not once a start: omega-zero starts again after a crash. /run is in RAM.
if [ -f "$CONFIG/boot.sh" ] && mkdir "$RUN/omega-boot" 2>/dev/null; then
	# a copy in RAM, run from / with its output in RAM: a shell keeps its script open, and would
	# hold the card for as long as anything it waits for runs. Windows line endings come off
	tr -d '\r' < "$CONFIG/boot.sh" > "$RUN/omega-boot/boot.sh"
	(cd / && exec setsid sh "$RUN/omega-boot/boot.sh") \
		< /dev/null > "$RUN/omega-boot/log" 2>&1 &
	echo "started Config/boot.sh"
fi
exit 0
