#!/bin/sh
set -eu

project_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
data_home=${XDG_DATA_HOME:-"$HOME/.local/share"}
bin_dir="$HOME/.local/bin"
icon_dir="$data_home/icons/hicolor/256x256/apps"
applications_dir="$data_home/applications"
binary="$bin_dir/markdown-studio"
desktop_file="$applications_dir/cozysoft-markdown-studio.desktop"

cargo build --release --manifest-path "$project_dir/Cargo.toml"
install -D -m 755 "$project_dir/target/release/markdown-studio" "$binary"
install -D -m 644 "$project_dir/assets/cozysoft.png" \
    "$icon_dir/cozysoft-markdown-studio.png"

mkdir -p "$applications_dir"
{
    printf '%s\n' '[Desktop Entry]' \
        'Type=Application' \
        'Name=Markdown Studio' \
        'Comment=Block-based Markdown editor' \
    && printf 'Exec="%s"\n' "$binary" \
    && printf 'TryExec=%s\n' "$binary" \
    && printf '%s\n' \
        'Icon=cozysoft-markdown-studio' \
        'Terminal=false' \
        'Categories=Office;' \
        'StartupWMClass=cozysoft-markdown-studio'
} > "$desktop_file"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$applications_dir"
elif command -v xdg-desktop-menu >/dev/null 2>&1; then
    xdg-desktop-menu forceupdate --mode user
fi

printf 'Installed launcher: %s\n' "$desktop_file"
