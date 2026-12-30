#!/bin/sh
# Fetches PawKey, the authenticator, at the version in heavy/pawkey.release
# ("vVERSION SHA256") into OUT (default build/pawkey): the program, its icon,
# its licences and `release`.
# What goes into the image is the Linux build PawKey published for that
# version (github.com/anti-ghostsec/PawKey), and only if it's the very file
# whose SHA-256 is written there. So a release changed after the fact, or a
# download tampered with on the way, is refused.
#
#   tools/heavy/get-pawkey.sh [OUT]
set -eu
cd "$(dirname "$0")/../.."
out=${1:-build/pawkey}
fail() { echo "get-pawkey: $*" >&2; exit 1; }
read -r version sum <heavy/pawkey.release || fail "heavy/pawkey.release can't be read"
printf '%s' "$version" | grep -Eqx 'v[0-9]+\.[0-9]+\.[0-9]+' && printf '%s' "$sum" | grep -Eqx '[0-9a-f]{64}' ||
    fail "heavy/pawkey.release isn't a version and a SHA-256"
name=pawkey-$version-linux-x86_64
releases=${FERRO_PAWKEY_RELEASES:-https://github.com/anti-ghostsec/PawKey/releases/download/$version}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl --proto '=https' --tlsv1.2 -fsSL --retry 2 --connect-timeout 30 --max-time 600 \
    -o "$work/pawkey.tar.gz" "$releases/$name.tar.gz" || fail "couldn't download PawKey $version"
[ "$(sha256sum "$work/pawkey.tar.gz" | cut -d' ' -f1)" = "$sum" ] ||
    fail "the download isn't the PawKey $version written in heavy/pawkey.release"

# Only the files wanted, each by name.
mkdir "$work/new"
for f in pawkey icons/pawkey.svg LICENSE-MIT LICENSE-APACHE; do
    tar -xzf "$work/pawkey.tar.gz" -C "$work/new" --no-same-owner --no-same-permissions "$name/$f" ||
        fail "the release has no $f"
    [ -f "$work/new/$name/$f" ] && [ ! -L "$work/new/$name/$f" ] || fail "$f isn't a plain file"
done
rm -rf "$out"
mkdir -p "$out"
cp "$work/new/$name/pawkey" "$work/new/$name/icons/pawkey.svg" "$work/new/$name/LICENSE-MIT" "$work/new/$name/LICENSE-APACHE" "$out/"
chmod 755 "$out/pawkey"
cp heavy/pawkey.release "$out/release"
echo "get-pawkey: PawKey $version in $out"
