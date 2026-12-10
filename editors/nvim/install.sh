#!/bin/sh
# Copies the Corfli plugin to where Neovim loads packages by itself.
set -e
here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
dest="$data/nvim/site/pack/corfli/start/corfli.nvim"
rm -rf "$dest"
mkdir -p "$dest"
for d in ftdetect ftplugin indent syntax lua doc; do
    cp -r "$here/$d" "$dest/"
done
nvim --headless -c "helptags $dest/doc" -c q >/dev/null 2>&1 || true
echo "installed the Corfli plugin in $dest"
