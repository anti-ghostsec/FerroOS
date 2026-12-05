#!/bin/sh
# pq-sign.sh KEY KIND RELEASE TIME FILE...: FerroOS's second signature
# (SLH-DSA-SHA2-256s, FIPS 205) of each FILE, as FILE.pqsig, beside
# minisign's. Needs OpenSSL 3.5 or newer. KEY is the secret key's PEM file.
#
# FILE.pqsig is two lines: what's signed, "ferroos-pq-v1 KIND RELEASE TIME
# SHA512" (KIND RELEASE TIME as in minisign's trusted comment, and the
# file's SHA-512), then the signature in base64. ferro-update checks it.
set -eu
[ $# -ge 5 ] || { echo "usage: pq-sign.sh KEY KIND RELEASE TIME FILE..." >&2; exit 2; }
key=$1 kind=$2 release=$3 when=$4
shift 4
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for f in "$@"; do
    sum=$(sha512sum "$f" | cut -d' ' -f1)
    printf 'ferroos-pq-v1 %s %s %s %s' "$kind" "$release" "$when" "$sum" >"$tmp/statement"
    openssl pkeyutl -sign -inkey "$key" -rawin -in "$tmp/statement" -out "$tmp/sig"
    { cat "$tmp/statement"; echo; base64 -w0 "$tmp/sig"; echo; } >"$f.pqsig"
done
