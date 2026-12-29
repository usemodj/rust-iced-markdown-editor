#!/bin/sh
set -eu

project_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
data_home=${XDG_DATA_HOME:-"$HOME/.local/share"}
bin_dir="$HOME/.local/bin"
icon_theme_dir="$data_home/icons/hicolor"
icon_path="$icon_theme_dir/256x256/apps/cozysoft-markdown-studio.png"
applications_dir="$data_home/applications"
binary="$bin_dir/markdown-studio"
desktop_file="$applications_dir/cozysoft-markdown-studio.desktop"

cargo build --release --manifest-path "$project_dir/Cargo.toml"
install -D -m 755 "$project_dir/target/release/markdown-studio" "$binary"
if [ ! -f "$icon_theme_dir/index.theme" ]; then
    if [ -f /usr/share/icons/hicolor/index.theme ]; then
        install -D -m 644 /usr/share/icons/hicolor/index.theme \
            "$icon_theme_dir/index.theme"
    else
        mkdir -p "$icon_theme_dir"
        printf '%s\n' \
            '[Icon Theme]' \
            'Name=Hicolor' \
            'Comment=Fallback icon theme' \
            'Directories=256x256/apps' \
            '' \
            '[256x256/apps]' \
            'Size=256' \
            'Context=Applications' \
            'Type=Fixed' > "$icon_theme_dir/index.theme"
    fi
fi

if command -v xdg-icon-resource >/dev/null 2>&1; then
    xdg-icon-resource install --mode user --size 256 \
        "$project_dir/assets/cozysoft.png" cozysoft-markdown-studio
else
    install -D -m 644 "$project_dir/assets/cozysoft.png" "$icon_path"
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache --force "$icon_theme_dir"
fi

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
