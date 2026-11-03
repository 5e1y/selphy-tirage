#!/bin/bash
# Construit « Selphy Tirage.app » à côté du dossier app/. Sans sudo ; signature locale (ad hoc).
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:/Library/Developer/CommandLineTools/usr/bin:$PATH"
export DEVELOPER_DIR=/Library/Developer/CommandLineTools
export SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk
export CARGO_TARGET_DIR="$PWD/target.noindex"
# Aucun chemin de cette machine dans le binaire : il part sur Internet.
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
cargo build --release

APP="$(dirname "$PWD")/Selphy Tirage.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$CARGO_TARGET_DIR/release/selphy-tirage" "$APP/Contents/MacOS/Selphy Tirage"
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Selphy Tirage</string>
    <key>NSRequiresAquaSystemAppearance</key><true/>
    <key>CFBundleDisplayName</key><string>Selphy Tirage</string>
    <key>CFBundleExecutable</key><string>Selphy Tirage</string>
    <key>CFBundleIdentifier</key><string>io.github.selphy-tirage</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

# L'icône : une carte postale sur le gris du capuchon, un ruban cyan, magenta, jaune.
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
"${PYTHON:-/usr/local/bin/python3}" - "$WORK/icon.iconset" <<'EOF'
import sys
from pathlib import Path
from PIL import Image, ImageDraw
folder = Path(sys.argv[1]); folder.mkdir()
S = 1024
base = Image.new("RGBA", (S, S), (0, 0, 0, 0))
draw = ImageDraw.Draw(base)
draw.rounded_rectangle((100, 100, S - 100, S - 100), 180, fill=(49, 49, 49, 255))
draw.rounded_rectangle((312, 196, S - 312, S - 196), 28, fill=(244, 244, 242, 255))
draw.rectangle((344, 232, S - 344, 650), fill=(32, 32, 32, 255))
for i, colour in enumerate(((0, 174, 214), (222, 40, 130), (250, 214, 40))):
    x = 344 + i * (S - 688) / 3
    draw.rectangle((x, 688, x + (S - 688) / 3, 780), fill=colour)
for size in (16, 32, 64, 128, 256, 512):
    base.resize((size, size), Image.LANCZOS).save(folder / f"icon_{size}x{size}.png")
    base.resize((size * 2, size * 2), Image.LANCZOS).save(folder / f"icon_{size}x{size}@2x.png")
EOF
/usr/bin/iconutil -c icns -o "$APP/Contents/Resources/icon.icns" "$WORK/icon.iconset"
/usr/bin/codesign --force --deep --sign - "$APP"
echo "$APP"
