#!/bin/bash
# Pilote l'app de test. Usage : ui.sh start | click X Y | dblclick X Y | move X Y | drag X0 Y0 X1 Y1 | wheel X Y DY | type TEXTE
#   | key return|tab|escape|backspace | drop CHEMIN | shot | wait SECONDES | tirage | stop
# Chaque action rend une capture de l'écran (1280 x 820, les coordonnées d'un clic se lisent dessus).
: "${UI_DIR:?UI_DIR manquant}"
BIN="${SELPHY_BIN:-$(cd "$(dirname "$0")/../.." && pwd)/Selphy Tirage.app/Contents/MacOS/Selphy Tirage}"
HOME_DIR="$UI_DIR/selphy"; R="$UI_DIR/r"; N_FILE="$UI_DIR/n"
send() { rm -f "$R/out"; printf '%s' "$1" > "$R/cmd.tmp"; mv "$R/cmd.tmp" "$R/cmd"; for _ in $(seq 1 300); do [ -f "$R/out" ] && break; /bin/sleep 0.05; done; cat "$R/out" 2>/dev/null; }
shot() { /bin/sleep "${1:-0.7}"; n=$(( $(cat "$N_FILE" 2>/dev/null || echo 0) + 1 )); echo $n > "$N_FILE"; f="$UI_DIR/ecran_$n.png"; send "shot $f" > /dev/null; echo "écran : $f"; }
case "$1" in
  start)
    mkdir -p "$HOME_DIR" "$R"; rm -f "$R"/*
    SELPHY_HOME="$HOME_DIR" SELPHY_FAKE="${SELPHY_FAKE_SOURCE:?}" nohup "$BIN" --remote "$R" > "$UI_DIR/app.log" 2>&1 &
    echo $! > "$UI_DIR/pid"; /bin/sleep 2.5; shot 0.5 ;;
  stop) send quit > /dev/null; /bin/sleep 0.5; kill "$(cat "$UI_DIR/pid")" 2>/dev/null; echo arrêté ;;
  shot) shot 0.1 ;;
  wait) /bin/sleep "$2"; shot 0.1 ;;
  tirage) ls -t "$HOME_DIR/papier"/*.png 2>/dev/null | head -1 ;;
  click|dblclick|down|up|move|drag|wheel|type|key|drop|size) shift_cmd="$*"; send "$shift_cmd" > /dev/null; shot ;;
  *) echo "commande inconnue : $1"; exit 1 ;;
esac
