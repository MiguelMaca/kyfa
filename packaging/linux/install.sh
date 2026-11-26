#!/bin/sh
# Instala Kyfa para el usuario actual (sin sudo) en ~/.local.
# Uso: ./install.sh            (instalar)
#      ./install.sh --uninstall (desinstalar)
set -e
DIR="$(cd "$(dirname "$0")" && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
BIN="$PREFIX/bin"
APPS="$PREFIX/share/applications"
ICONS="$PREFIX/share/icons/hicolor/scalable/apps"

if [ "$1" = "--uninstall" ]; then
    rm -f "$BIN/kyfa" "$APPS/kyfa.desktop" "$ICONS/kyfa.svg"
    echo "Kyfa se desinstaló. Tu configuración sigue en ~/.config/kyfa"
    exit 0
fi

mkdir -p "$BIN" "$APPS" "$ICONS"
install -m 755 "$DIR/kyfa" "$BIN/kyfa"
install -m 644 "$DIR/kyfa.desktop" "$APPS/kyfa.desktop"
install -m 644 "$DIR/kyfa.svg" "$ICONS/kyfa.svg"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS" >/dev/null 2>&1 || true

echo "Kyfa instalado en $BIN/kyfa (búscalo en el menú de aplicaciones)."
missing=""
for p in pactl pacat ffmpeg xrandr; do
    command -v "$p" >/dev/null 2>&1 || missing="$missing $p"
done
if [ -n "$missing" ]; then
    echo
    echo "Faltan programas que Kyfa usa:$missing"
    echo "  Debian/Ubuntu: sudo apt install pulseaudio-utils ffmpeg x11-xserver-utils zenity"
    echo "  Fedora:        sudo dnf install pulseaudio-utils ffmpeg xrandr zenity"
    echo "  Arch:          sudo pacman -S libpulse ffmpeg xorg-xrandr zenity"
fi
case ":$PATH:" in
    *":$BIN:"*) ;;
    *) echo; echo "Nota: $BIN no está en tu PATH; ábrelo desde el menú o agrega esa carpeta al PATH." ;;
esac
