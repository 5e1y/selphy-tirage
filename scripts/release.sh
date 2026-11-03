#!/bin/bash
# Prépare une version dans dist/ : l'archive et son empreinte, ce que l'app lit pour se mettre à jour.
# La version vient de Cargo.toml. Avec --publish, la publie sur GitHub (tag vX.Y.Z), sinon dit comment.
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
./build-app.sh > /dev/null
APP="$(dirname "$PWD")/Selphy Tirage.app"

# Aucune trace de cette machine dans ce qui part.
if /usr/bin/grep -aq "$HOME\|$(id -un)" "$APP/Contents/MacOS/Selphy Tirage"; then
    echo "Le binaire contient un chemin de cette machine : version refusée." >&2
    exit 1
fi

NAME="SelphyTirage-$VERSION-macos-arm64.zip"
mkdir -p dist
rm -f "dist/$NAME" "dist/$NAME.sha256"
/usr/bin/ditto -c -k --norsrc --noextattr --keepParent "$APP" "dist/$NAME"
(cd dist && /usr/bin/shasum -a 256 "$NAME" > "$NAME.sha256")
echo "dist/$NAME"

if [ "${1:-}" = "--publish" ]; then
    gh release create "v$VERSION" "dist/$NAME" "dist/$NAME.sha256" --title "$VERSION" --generate-notes
else
    echo "Pour publier : scripts/release.sh --publish"
fi
