#!/bin/sh
# Builds the PowderNest package for the machine it runs on (Linux or macOS).
#
#   ./build.sh                 test, build, package
#   ./build.sh --skip-tests    build and package only
#
# Output, in dist/:
#   Linux   PowderNest-<version>-linux-<arch>.tar.gz
#   macOS   PowderNest-<version>-macos-<arch>.dmg
#
# Prerequisites: Rust (https://rustup.rs) and a C linker. On Linux that is the
# distribution's "gcc" package; on macOS, "xcode-select --install".
# Windows uses build.ps1.
set -eu
cd "$(dirname "$0")"
root=$PWD
tests=1
[ "${1:-}" = "--skip-tests" ] && tests=0

version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
target=${CARGO_TARGET_DIR:-$root/target}
arch=$(uname -m)
case "$(uname -s)" in
    Linux)  os=linux ;;
    Darwin) os=macos ;;
    *) echo "build.sh supports Linux and macOS; use build.ps1 on Windows" >&2; exit 1 ;;
esac
echo "Building PowderNest $version for $os $arch"
# Oldest macOS the program is built for (Apple Silicon needs at least 11).
[ $os = macos ] && export MACOSX_DEPLOYMENT_TARGET=11.0

[ $tests = 1 ] && cargo test --release --locked --workspace
cargo build --release --locked -p pn-app -p pn-cli

stage=$root/dist/stage-$os
rm -rf "$stage"
mkdir -p "$stage"

if [ $os = linux ]; then
    name=PowderNest-$version-linux-$arch
    dir=$stage/$name
    mkdir -p "$dir/profiles"
    cp "$target/release/PowderNest" "$target/release/pnest" "$dir/"
    strip "$dir/PowderNest" "$dir/pnest"
    cp profiles/default.json "$dir/profiles/"
    cp README.md THIRD-PARTY.md "$dir/"
    cp LICENSE "$dir/LICENSE.txt"
    cp installer/linux/install.sh installer/linux/uninstall.sh "$dir/"
    chmod 755 "$dir/PowderNest" "$dir/pnest" "$dir/install.sh" "$dir/uninstall.sh"
    out=$root/dist/$name.tar.gz
    tar -C "$stage" --owner=0 --group=0 -czf "$out" "$name"
else
    app=$stage/PowderNest.app
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/profiles"
    sed "s/@VERSION@/$version/g" installer/macos/Info.plist > "$app/Contents/Info.plist"
    cp "$target/release/PowderNest" "$target/release/pnest" "$app/Contents/MacOS/"
    strip "$app/Contents/MacOS/PowderNest" "$app/Contents/MacOS/pnest"
    cp profiles/default.json "$app/Contents/Resources/profiles/"
    cp README.md THIRD-PARTY.md "$app/Contents/Resources/"
    cp LICENSE "$app/Contents/Resources/LICENSE.txt"
    # Ad-hoc signature: Apple Silicon refuses to run unsigned code at all.
    # It does not identify a publisher, so Gatekeeper still asks.
    codesign --force --sign - "$app/Contents/MacOS/pnest"
    codesign --force --sign - "$app"
    codesign --verify --strict "$app"
    ln -s /Applications "$stage/Applications"
    out=$root/dist/PowderNest-$version-macos-$arch.dmg
    rm -f "$out"
    hdiutil create -quiet -volname "PowderNest $version" -srcfolder "$stage" -format UDZO "$out"
fi

echo
echo "Package:  $out"
echo "Size:     $(wc -c < "$out" | tr -d ' ') bytes"
if command -v sha256sum >/dev/null 2>&1; then sum=$(sha256sum "$out"); else sum=$(shasum -a 256 "$out"); fi
echo "SHA-256:  ${sum%% *}"
