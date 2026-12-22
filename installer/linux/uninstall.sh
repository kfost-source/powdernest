#!/bin/sh
# Removes the files that install.sh put in place. Run the installed copy:
#
#   PREFIX/lib/powdernest/uninstall.sh [--remove-data]
#
# --remove-data also deletes PowderNest's settings and logs.
set -eu
lib=$(cd "$(dirname "$0")" && pwd)
case "$lib" in
    */lib/powdernest) prefix=${lib%/lib/powdernest} ;;
    *) echo "This is not an installed copy; nothing was removed." >&2; exit 1 ;;
esac
for f in PowderNest pnest; do
    if [ "$(readlink "$prefix/bin/$f" 2>/dev/null)" = "$lib/$f" ]; then rm -f "$prefix/bin/$f"; fi
    rm -f "$lib/$f"
done
rm -f "$prefix/share/applications/powdernest.desktop"
rm -f "$lib/README.md" "$lib/THIRD-PARTY.md" "$lib/LICENSE.txt" "$lib/profiles/default.json" "$lib/uninstall.sh"
# Only empty folders are removed: anything you added yourself stays.
rmdir "$lib/profiles" "$lib" 2>/dev/null || echo "Some files in $lib are not PowderNest's and were kept."
if [ "${1:-}" = "--remove-data" ]; then
    data=${XDG_DATA_HOME:-$HOME/.local/share}/PowderNest
    rm -f "$data/settings.json" "$data/logs/powdernest.log" "$data/logs/powdernest.old.log"
    rmdir "$data/logs" "$data" 2>/dev/null || true
fi
echo "PowderNest was removed."
