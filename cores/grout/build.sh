#!/bin/sh
# Builds libgrout, the RomM client library omega-zero loads from System/, by Grout's own
# docker build. It runs on the host, not in the device box: it needs git, task, jq and docker
# with buildx (and qemu for arm64 on any other machine).
set -eu

url="https://github.com/rommapp/grout"

usage() {
	echo "usage: $0 stamp COMMIT | build COMMIT WORKDIR OUT" >&2
	exit 2
}

stamp() {
	echo "commit=$1"
	echo "source=$url/tree/$1"
	echo "recipe=task libgrout:linux-arm64"
}

# fetch leaves WORKDIR/grout at COMMIT with its submodules, reusing what is already there
fetch() {
	commit="$1" src="$2/grout"

	mkdir -p "$src"
	# its own repository, so no git command below reaches the checkout this runs in
	[ -d "$src/.git" ] || git init -q "$src"
	git -C "$src" cat-file -e "$commit^{commit}" 2>/dev/null ||
		git -C "$src" fetch -q --depth 1 "$url.git" "$commit"
	git -C "$src" checkout -q --force --detach "$commit"
	git -C "$src" clean -q -ffdx
	git -C "$src" submodule --quiet sync --recursive
	git -C "$src" submodule --quiet update --init --recursive --force --depth 1
}

build() {
	commit="$1" work="$2" out="$3"
	src="$work/grout"

	for tool in git task jq docker; do
		command -v "$tool" >/dev/null 2>&1 || {
			echo "building libgrout needs $tool" >&2
			exit 1
		}
	done

	fetch "$commit" "$work"
	task -d "$src" libgrout:linux-arm64

	mkdir -p "$(dirname "$out")"
	cp "$src/build/libgrout/linux-arm64/libgrout.so" "$out"
	stamp "$commit" >"$out.meta"
}

case "${1:-}" in
stamp)
	[ $# -eq 2 ] && [ -n "$2" ] || usage
	stamp "$2"
	;;
build)
	[ $# -eq 4 ] && [ -n "$2" ] && [ -n "$3" ] && [ -n "$4" ] || usage
	build "$2" "$3" "$4"
	;;
*)
	usage
	;;
esac
