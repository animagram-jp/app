#!/bin/sh
set -e
cd "$(dirname "$0")/.."

VERSION="0.1.14"
SHA256="b5e49a52349ec2f06fdeecb748bafa6f72a8d20b3c2bbf9debf8256e025558d3"
TARGET="distribution/css/animagram_css.css"

if echo "$SHA256  $TARGET" | sha256sum -c --status 2>/dev/null; then
    exit 0
fi

TEMPORARY="$(mktemp)"
trap 'rm -f "$TEMPORARY"' EXIT
curl -fsSL -o "$TEMPORARY" "https://github.com/animagram-jp/css/releases/download/$VERSION/animagram_css.css"
echo "$SHA256  $TEMPORARY" | sha256sum -c --status
mv "$TEMPORARY" "$TARGET"
chmod 644 "$TARGET"
