#!/bin/bash
# Builds the AUR package of a release in a clean Arch Linux container, the way an AUR helper
# would, installs it, and leaves PKGBUILD, .SRCINFO and the install script in dist/aur.
#
# The binary decides the library dependencies: every library it links or loads at runtime,
# mapped to the Arch package that holds it by Arch's own file lists.
#
# Usage, as root in an archlinux:base-devel container, from the repository: build.sh <version>
set -euo pipefail

version="$1"
here="$(cd "$(dirname "$0")" && pwd)"
out="$PWD/dist/aur"

fail() {
    echo "::error::$1" >&2
    exit 1
}

pacman -Syu --noconfirm --needed git
pacman -Fy --noconfirm >/dev/null

# makepkg refuses to run as root.
useradd -m builder
echo 'builder ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/builder
work=/home/builder/package
mkdir -p "$work"
cp "$here/PKGBUILD" "$here/make-your-choice.install" "$work/"
sed -i "s/^pkgver=.*/pkgver=$version/" "$work/PKGBUILD"
chown -R builder: "$work"
cd "$work"
as_builder() { sudo -u builder "$@"; }

# Fetches, builds, tests and packages it, installing what the build needs.
as_builder makepkg --syncdeps --noconfirm

bin=pkg/make-your-choice/usr/bin/make-your-choice
libs=$(grep -aoE 'lib[A-Za-z0-9_+-]+\.so\.[0-9]+' "$bin" | sort -u)
[ -n "$libs" ] || fail "Found no library names in the binary."
deps=$(bash -c 'source ./PKGBUILD && printf "%s\n" "${depends[@]}"')
for lib in $libs; do
    owners=$(pacman -Fq "/usr/lib/$lib" 2>/dev/null | sed 's|.*/||' | sort -u || true)
    count=$(printf '%s' "$owners" | grep -c . || true)
    [ "$count" = 1 ] || fail "$count Arch packages hold /usr/lib/$lib: ${owners//$'\n'/ }"
    echo "$lib: $owners"
    deps+=$'\n'"$owners"
done
deps=$(printf '%s\n' "$deps" | sort -u | sed "s/.*/'&'/" | paste -sd ' ')
sed -i "s/^depends=.*/depends=($deps)/" PKGBUILD
grep '^depends=' PKGBUILD

# Packages it again with those dependencies, then installs it as a user would, which installs them.
as_builder makepkg --repackage --force --nodeps
package=$(as_builder makepkg --packagelist | grep -v -- '-debug-' | head -n 1)
pacman -U --noconfirm "$package"
for lib in $libs; do
    [ -e "/usr/lib/$lib" ] || fail "/usr/lib/$lib is missing after installing the package."
done

as_builder makepkg --printsrcinfo >.SRCINFO
mkdir -p "$out"
cp PKGBUILD .SRCINFO make-your-choice.install "$out/"
cat "$out/.SRCINFO"
