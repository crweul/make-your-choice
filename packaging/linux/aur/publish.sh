#!/bin/bash
# Publishes the package build.sh left in dist/aur to the AUR, as the next version of
# make-your-choice. Nothing is pushed when the AUR already has the same files.
#
# Needs AUR_SSH_KEY: the private half of an SSH key added to the AUR account that maintains the
# package.
#
# Usage, as root in an archlinux:base-devel container, from the repository: publish.sh <version>
set -euo pipefail

version="$1"
files="$PWD/dist/aur"
[ -n "${AUR_SSH_KEY:-}" ] || {
    echo "::error::The AUR_SSH_KEY secret isn't set." >&2
    exit 1
}

pacman -S --noconfirm --needed git openssh

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# A key saved from Windows can carry CRLF line ends, which ssh rejects.
printf '%s\n' "$AUR_SSH_KEY" | tr -d '\r' >"$tmp/key"
chmod 600 "$tmp/key"

# The AUR's host key, checked against the fingerprint the AUR publishes on aur.archlinux.org.
ssh-keyscan -t ed25519 aur.archlinux.org >"$tmp/known_hosts" 2>/dev/null
fingerprint=$(ssh-keygen -lf "$tmp/known_hosts" | awk '{print $2}')
if [ "$fingerprint" != "SHA256:RFzBCUItH9LZS0cKB5UE6ceAYhBD5C8GeOBip8Z11+4" ]; then
    echo "::error::The AUR's SSH host key ($fingerprint) doesn't match the fingerprint it publishes." >&2
    exit 1
fi
export GIT_SSH_COMMAND="ssh -i $tmp/key -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$tmp/known_hosts"

git clone ssh://aur@aur.archlinux.org/make-your-choice.git "$tmp/aur"
cp "$files/PKGBUILD" "$files/.SRCINFO" "$files/make-your-choice.install" "$tmp/aur/"
cd "$tmp/aur"
git add PKGBUILD .SRCINFO make-your-choice.install
if git diff --cached --quiet; then
    echo "The AUR already has $version."
    exit 0
fi
git -c user.name=Kaii -c user.email=109703063+crweul@users.noreply.github.com commit -q -m "Update to $version"
git push origin HEAD:master
