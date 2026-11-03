#!/bin/bash
# Prépare une version dans dist/ : l'app signée et notarisée, son archive et son empreinte, ce que l'app lit pour se mettre à jour.
# La version vient de Cargo.toml. `--publish` pousse le dépôt et publie ce qui est prêt dans dist/ (tag vX.Y.Z).
# Il faut un certificat « Developer ID Application » au trousseau et un profil `notarytool store-credentials` (NOTARY_PROFILE).
set -euo pipefail
cd "$(dirname "$0")/.."
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Library/Developer/CommandLineTools}"
export PATH="$DEVELOPER_DIR/usr/bin:$PATH"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
NAME="SelphyTirage-$VERSION-macos-arm64.zip"

if [ "${1:-}" = "--publish" ]; then
    test -s "dist/$NAME" && test -s "dist/$NAME.sha256" || { echo "Rien de prêt pour la $VERSION : lance d'abord scripts/release.sh." >&2; exit 1; }
    git diff --quiet HEAD || { echo "Le dépôt a des changements non validés." >&2; exit 1; }
    git push origin main
    gh release create "v$VERSION" "dist/$NAME" "dist/$NAME.sha256" --title "$VERSION" --target main --notes "${NOTES:-Version $VERSION.}"
    exit 0
fi

IDENTITY="$(/usr/bin/security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application:.*\)"/\1/p' | head -1)"
test -n "$IDENTITY" || { echo "Aucun certificat Developer ID Application au trousseau." >&2; exit 1; }
PROFILE="${NOTARY_PROFILE:-open-negative-initiative}"

./build-app.sh > /dev/null
APP="$(dirname "$PWD")/Selphy Tirage.app"

# Aucun chemin de cette machine dans ce qui part ; le nom du certificat, lui, est public par nature.
if /usr/bin/grep -aq "$HOME\|$(id -un)" "$APP/Contents/MacOS/Selphy Tirage"; then
    echo "Le binaire contient un chemin de cette machine : version refusée." >&2
    exit 1
fi

# Le runtime renforcé et l'horodatage sont exigés par la notarisation.
/usr/bin/codesign --force --options runtime --timestamp --sign "$IDENTITY" "$APP"
/usr/bin/codesign --verify --deep --strict "$APP"

mkdir -p dist
rm -f "dist/$NAME" "dist/$NAME.sha256"
SEND="$(mktemp -d)/envoi.zip"
/usr/bin/ditto -c -k --norsrc --noextattr --keepParent "$APP" "$SEND"
/usr/bin/xcrun notarytool submit "$SEND" --keychain-profile "$PROFILE" --wait --timeout 20m --output-format json | tee "$SEND.json" | /usr/bin/grep -q '"status":"Accepted"' || {
    echo "Notarisation refusée :" >&2
    cat "$SEND.json" >&2
    exit 1
}
/usr/bin/xcrun stapler staple "$APP" > /dev/null
/usr/bin/xcrun stapler validate "$APP" > /dev/null
/usr/sbin/spctl --assess --type execute "$APP"

/usr/bin/ditto -c -k --norsrc --noextattr --keepParent "$APP" "dist/$NAME"
(cd dist && /usr/bin/shasum -a 256 "$NAME" > "$NAME.sha256")
echo "dist/$NAME"
echo "Pour publier : scripts/release.sh --publish"
