#!/bin/sh
# Installs PowderNest for the current user. No root rights are needed.
#
#   ./install.sh [PREFIX]      default PREFIX: ~/.local
#
# Files: PREFIX/lib/powdernest, two links in PREFIX/bin and one menu entry in
# PREFIX/share/applications. Settings and logs live elsewhere, in
# ${XDG_DATA_HOME:-~/.local/share}/PowderNest.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix=${1:-$HOME/.local}
mkdir -p "$prefix"
prefix=$(cd "$prefix" && pwd)
lib=$prefix/lib/powdernest

mkdir -p "$lib/profiles" "$prefix/bin" "$prefix/share/applications"
# Remove before copying, so a running copy keeps its own file.
for f in PowderNest pnest uninstall.sh; do
    rm -f "$lib/$f"
    cp "$here/$f" "$lib/$f"
    chmod 755 "$lib/$f"
done
cp "$here/README.md" "$here/THIRD-PARTY.md" "$here/LICENSE.txt" "$lib/"
cp "$here/profiles/default.json" "$lib/profiles/"
ln -sf "$lib/PowderNest" "$prefix/bin/PowderNest"
ln -sf "$lib/pnest" "$prefix/bin/pnest"
cat > "$prefix/share/applications/powdernest.desktop" <<END
[Desktop Entry]
Type=Application
Name=PowderNest
Comment=3D nesting for powder-bed additive manufacturing
Exec="$lib/PowderNest"
Terminal=false
Categories=Graphics;3DGraphics;Engineering;
END

echo "Installed in $lib"
case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) echo "Add $prefix/bin to your PATH to run 'PowderNest' and 'pnest' from a terminal." ;;
esac
echo "To remove it: $lib/uninstall.sh"
