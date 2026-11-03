#!/bin/bash
# Construit les pilotes que l'app télécharge : selphy_print (backend de Gutenprint) et le filtre de Gutenprint, compilés une fois
# pour toutes, signés et notarisés, avec leurs sources à côté (GPL). macOS n'est plus distribué par le projet depuis juillet 2024 :
# on part des sources, versions et empreintes figées. À relancer seulement pour changer de version de Gutenprint.
# Sortie dans dist/. L'empreinte affichée à la fin va dans DRIVERS_SHA256 de src/drivers.rs.
set -euo pipefail

# Un dossier neutre : ce chemin reste écrit dans les binaires, qui trouvent leurs données par STP_DATA_PATH.
ROOT=/private/tmp/selphy-drivers
HERE="$(cd "$(dirname "$0")/.." && pwd)"
GP_VERSION=5.3.5
GP_SHA=f5a9f47de28530b1ae2069cfbc647a9a641baeeabe809bb0ef2b3ec5b9668d70
GP_URL="https://sourceforge.net/projects/gimp-print/files/gutenprint-5.3/$GP_VERSION/gutenprint-$GP_VERSION.tar.xz/download"
USB_VERSION=1.0.30
USB_SHA=fea36f34f9156400209595e300840767ab1a385ede1dc7ee893015aea9c6dbaf
USB_URL="https://github.com/libusb/libusb/releases/download/v$USB_VERSION/libusb-$USB_VERSION.tar.bz2"
# Les outils se prennent à la source, sans passer par les raccourcis de /usr/bin : ceux-ci exigent la licence Xcode, et échouent
# sinon en « C compiler cannot create executables », sans dire pourquoi. Le premier candidat qui compile vraiment l'emporte.
CLT=/Library/Developer/CommandLineTools
XCODE="$(DEVELOPER_DIR= /usr/bin/xcode-select -p 2>/dev/null || true)"
[ -x "$XCODE/Toolchains/XcodeDefault.xctoolchain/usr/bin/clang" ] || XCODE=/Applications/Xcode.app/Contents/Developer

PROBE="$(/usr/bin/mktemp -d)"
trap '/bin/rm -rf "$PROBE"' EXIT
printf '#include <stdio.h>\nint main(void) { return 0; }\n' > "$PROBE/probe.c"
TOOLS=""
works() { # dossier des outils, dossier du compilateur, SDK
    [ -x "$2/clang" ] || return 1
    [ -d "$3" ] || { echo "Outils Apple $1 : pas de SDK dans $3" >&2; return 1; }
    DEVELOPER_DIR="$1" SDKROOT="$3" PATH="$2:$1/usr/bin:/usr/bin:/bin" clang "$PROBE/probe.c" -o "$PROBE/probe" >&2 && "$PROBE/probe"
}
if works "$CLT" "$CLT/usr/bin" "$CLT/SDKs/MacOSX.sdk"; then
    TOOLS="$CLT"; BIN="$CLT/usr/bin"; SDK="$CLT/SDKs/MacOSX.sdk"
elif works "$XCODE" "$XCODE/Toolchains/XcodeDefault.xctoolchain/usr/bin" "$XCODE/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk"; then
    TOOLS="$XCODE"; BIN="$XCODE/Toolchains/XcodeDefault.xctoolchain/usr/bin"; SDK="$XCODE/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk"
fi
[ -n "$TOOLS" ] || { echo "Aucun outil Apple ne compile." >&2; exit 1; }
export DEVELOPER_DIR="$TOOLS"
export SDKROOT="$SDK"
# Les binaires doivent tourner sur tout macOS que l'app accepte, pas seulement sur celui qui les compile.
export MACOSX_DEPLOYMENT_TARGET=13.0

BUILD="$ROOT/build"
DEPS="$BUILD/deps"
PREFIX="$ROOT/gutenprint"
JOBS="$(/usr/sbin/sysctl -n hw.ncpu)"
export PATH="$DEPS/bin:$BIN:$TOOLS/usr/bin:/usr/bin:/bin:/usr/sbin:/sbin"

rm -rf "$ROOT"
mkdir -p "$BUILD" "$DEPS/bin" "$PREFIX"
cd "$BUILD"

fetch() { # url sha fichier
    curl -fsSL --retry 2 --max-time 300 -o "$3" "$1"
    echo "$2  $3" | /usr/bin/shasum -a 256 -c - > /dev/null
}

fetch "$USB_URL" "$USB_SHA" libusb.tar.bz2
fetch "$GP_URL" "$GP_SHA" gutenprint.tar.xz
tar -xjf libusb.tar.bz2
tar -xJf gutenprint.tar.xz

(cd "libusb-$USB_VERSION" && ./configure --prefix="$DEPS" --enable-static --disable-shared --disable-udev && make -j"$JOBS" && make install)

# Le configure de Gutenprint exige pkg-config ; libusb lui est passé par LIBUSB_CFLAGS et LIBUSB_LIBS.
cat > "$DEPS/bin/pkg-config" <<'EOF'
#!/bin/sh
case "$1" in
  --version) echo 0.29.2; exit 0;;
  --atleast-pkgconfig-version) exit 0;;
  *) exit 1;;
esac
EOF
chmod +x "$DEPS/bin/pkg-config"

cd "gutenprint-$GP_VERSION"
# macOS : libusb compte tout user client (sentineld, Wacom…) comme un pilote, et détacher exige root.
# On ignore ce refus : le claim qui suit décide.
/usr/bin/patch -p0 <<'EOF'
--- src/cups/backend_common.c
+++ src/cups/backend_common.c
@@ -1500,7 +1500,8 @@
 	/* Detach the kernel driver */
 	if (libusb_kernel_driver_active(conn.dev, conn.iface)) {
 		ret = libusb_detach_kernel_driver(conn.dev, conn.iface);
-		if (ret && (ret != LIBUSB_ERROR_NOT_SUPPORTED)) {
+		/* macOS : libusb compte tout user client comme un pilote, et detacher exige root. On laisse claim trancher. */
+		if (ret && (ret != LIBUSB_ERROR_NOT_SUPPORTED) && (ret != LIBUSB_ERROR_ACCESS)) {
 			ERROR("Printer open failure (Could not detach printer from kernel) (%d)\n", ret);
 			ret = CUPS_BACKEND_RETRY_CURRENT;
 			goto done_close;
EOF
./configure --prefix="$PREFIX" --with-cups="$PREFIX" --with-cups-config=/usr/bin/cups-config \
    --without-gimp2 --disable-libgutenprintui2 --disable-nls --without-readline \
    --disable-test --disable-testpattern --disable-translated-cups-ppds --disable-globalized-cups-ppds \
    --disable-cups-ppds --disable-shared --enable-static \
    LIBUSB_CFLAGS="-I$DEPS/include/libusb-1.0" \
    LIBUSB_LIBS="$DEPS/lib/libusb-1.0.a -lobjc -Wl,-framework,IOKit -Wl,-framework,CoreFoundation -Wl,-framework,Security" \
    CFLAGS="-O2 -D_DARWIN_C_SOURCE"

make -j"$JOBS"

STAGE="$BUILD/stage"
make install DESTDIR="$STAGE"
cp -R "$STAGE$PREFIX/." "$PREFIX/"
# cups-config vise le dossier système de CUPS : on récupère filtre et backend dans la zone tampon.
mkdir -p "$PREFIX/cups/backend" "$PREFIX/cups/filter"
cp -p "$STAGE"/usr/libexec/cups/backend/gutenprint53+usb "$PREFIX/cups/backend/"
cp -p "$STAGE"/usr/libexec/cups/filter/* "$PREFIX/cups/filter/"

# Seul ce dont l'app se sert part : le filtre, le backend, leurs données XML, les PPD, et la licence.
PACK="$BUILD/pack"
mkdir -p "$PACK/ppd" "$PACK/gutenprint/cups/filter" "$PACK/gutenprint/cups/backend" "$PACK/gutenprint/share/gutenprint/5.3"
"$PREFIX/sbin/cups-genppd.5.3" -Z -p "$PACK/ppd" canon-cp800 canon-cp810 canon-cp820 canon-cp900 canon-cp910 canon-cp1000 canon-cp1200 canon-cp1300 canon-cp1500
test -s "$PACK/ppd/stp-canon-cp1300.5.3.ppd"
cp -p "$PREFIX/cups/filter/rastertogutenprint.5.3" "$PACK/gutenprint/cups/filter/"
cp -p "$PREFIX/cups/backend/gutenprint53+usb" "$PACK/gutenprint/cups/backend/"
cp -R "$PREFIX/share/gutenprint/5.3/xml" "$PACK/gutenprint/share/gutenprint/5.3/"
cp -p "$PREFIX/share/gutenprint/doc/COPYING" "$PACK/gutenprint/COPYING"

IDENTITY="$(/usr/bin/security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application:.*\)"/\1/p' | head -1)"
test -n "$IDENTITY" || { echo "Aucun certificat Developer ID Application au trousseau." >&2; exit 1; }
for tool in "$PACK/gutenprint/cups/filter/rastertogutenprint.5.3" "$PACK/gutenprint/cups/backend/gutenprint53+usb"; do
    /usr/bin/codesign --force --options runtime --timestamp --sign "$IDENTITY" "$tool"
done

NAME="SelphyDrivers-$GP_VERSION-macos-arm64.zip"
mkdir -p "$HERE/dist"
rm -f "$HERE/dist/$NAME"
(cd "$PACK" && /usr/bin/ditto -c -k --norsrc --noextattr . "$HERE/dist/$NAME")
/usr/bin/xcrun notarytool submit "$HERE/dist/$NAME" --keychain-profile "${NOTARY_PROFILE:-open-negative-initiative}" --wait --timeout 20m --output-format json | /usr/bin/grep -q '"status":"Accepted"' || { echo "Notarisation refusée." >&2; exit 1; }

# Les sources correspondantes, exigées par la GPL : les archives d'origine et ce script, qui porte le correctif.
cp "$BUILD/gutenprint.tar.xz" "$HERE/dist/gutenprint-$GP_VERSION.tar.xz"
cp "$BUILD/libusb.tar.bz2" "$HERE/dist/libusb-$USB_VERSION.tar.bz2"
cp "$HERE/scripts/build-drivers.sh" "$HERE/dist/build-drivers.sh"

cd "$HERE/dist"
/usr/bin/shasum -a 256 "$NAME"
