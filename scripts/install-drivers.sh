#!/bin/bash
# Compile selphy_print (backend de Gutenprint) et Gutenprint, sans sudo, dans le dossier donné.
# macOS n'est plus distribué par le projet depuis juillet 2024 : on part des sources, versions et empreintes figées.
# Chaque étape s'annonce par « STEP k n libellé ». Code 3 : outils Apple absents ; 4 : chemin avec espace.
set -euo pipefail

ROOT="$1"
GP_VERSION=5.3.5
GP_SHA=f5a9f47de28530b1ae2069cfbc647a9a641baeeabe809bb0ef2b3ec5b9668d70
GP_URL="https://sourceforge.net/projects/gimp-print/files/gutenprint-5.3/$GP_VERSION/gutenprint-$GP_VERSION.tar.xz/download"
USB_VERSION=1.0.30
USB_SHA=fea36f34f9156400209595e300840767ab1a385ede1dc7ee893015aea9c6dbaf
USB_URL="https://github.com/libusb/libusb/releases/download/v$USB_VERSION/libusb-$USB_VERSION.tar.bz2"
TOTAL=6

step() { echo "STEP $1 $TOTAL $2"; }

# Les Makefile d'autotools ne supportent pas une espace dans le préfixe, qui est compilé en dur dans le filtre.
case "$ROOT" in *" "*) echo "Le dossier d'installation contient une espace : $ROOT" >&2; exit 4 ;; esac

TOOLS=/Library/Developer/CommandLineTools
if [ ! -x "$TOOLS/usr/bin/clang" ]; then
    TOOLS="$(/usr/bin/xcode-select -p 2>/dev/null || true)"
    if [ ! -x "$TOOLS/usr/bin/clang" ] && [ ! -x "$TOOLS/Toolchains/XcodeDefault.xctoolchain/usr/bin/clang" ]; then
        echo "Outils de développement Apple absents" >&2
        exit 3
    fi
fi
# DEVELOPER_DIR sur les outils de ligne de commande : /usr/bin/clang refuse de tourner si la licence Xcode n'est pas acceptée.
export DEVELOPER_DIR="$TOOLS"
SDK="$TOOLS/SDKs/MacOSX.sdk"
[ -d "$SDK" ] && export SDKROOT="$SDK"

BUILD="$ROOT/build"
DEPS="$BUILD/deps"
PREFIX="$ROOT/gutenprint"
JOBS="$(/usr/sbin/sysctl -n hw.ncpu)"
export PATH="$DEPS/bin:$TOOLS/usr/bin:/usr/bin:/bin:/usr/sbin:/sbin"

rm -f "$ROOT/installed.ok"
rm -rf "$BUILD" "$PREFIX" "$ROOT/ppd"
mkdir -p "$BUILD" "$DEPS/bin" "$PREFIX" "$ROOT/ppd"
cd "$BUILD"

fetch() { # url sha fichier
    curl -fsSL --retry 2 --max-time 300 -o "$3" "$1"
    echo "$2  $3" | /usr/bin/shasum -a 256 -c - > /dev/null
}

step 1 "Téléchargement des sources"
fetch "$USB_URL" "$USB_SHA" libusb.tar.bz2
fetch "$GP_URL" "$GP_SHA" gutenprint.tar.xz
tar -xjf libusb.tar.bz2
tar -xJf gutenprint.tar.xz

step 2 "Compilation de libusb"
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

step 3 "Configuration de Gutenprint"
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

step 4 "Compilation de Gutenprint et de selphy_print"
make -j"$JOBS"

step 5 "Installation dans le dossier de l'app"
STAGE="$BUILD/stage"
make install DESTDIR="$STAGE"
cp -R "$STAGE$PREFIX/." "$PREFIX/"
# cups-config vise le dossier système de CUPS : on récupère filtre et backend dans la zone tampon.
mkdir -p "$PREFIX/cups/backend" "$PREFIX/cups/filter"
cp -p "$STAGE"/usr/libexec/cups/backend/gutenprint53+usb "$PREFIX/cups/backend/"
cp -p "$STAGE"/usr/libexec/cups/filter/* "$PREFIX/cups/filter/"

step 6 "Génération des PPD"
"$PREFIX/sbin/cups-genppd.5.3" -Z -p "$ROOT/ppd" canon-cp800 canon-cp810 canon-cp820 canon-cp900 canon-cp910 canon-cp1000 canon-cp1200 canon-cp1300 canon-cp1500
test -s "$ROOT/ppd/stp-canon-cp1300.5.3.ppd"

cd "$ROOT"
rm -rf "$BUILD"
touch "$ROOT/installed.ok"
echo "DONE"
