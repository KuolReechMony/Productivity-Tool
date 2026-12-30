#!/bin/sh
# Puts Idazmahai and its icon in the app menu, for this user only. Your data isn't touched.
set -eu
cd "$(dirname "$0")"
share="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
install -Dm755 idazmahai "$bin/idazmahai"
install -Dm644 idazmahai.svg "$share/icons/hicolor/scalable/apps/idazmahai.svg"
mkdir -p "$share/applications"
sed "s|^Exec=.*|Exec=\"$bin/idazmahai\"|" idazmahai.desktop > "$share/applications/idazmahai.desktop"
echo "Installed $bin/idazmahai. It is in the app menu as Idazmahai."
echo "To remove it: $bin/idazmahai uninstall"
