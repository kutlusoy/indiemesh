#!/bin/sh
# Makes a self-contained Linux folder of the Qt window and the node program:
#   package-linux.sh <indiemesh-gui> <indiemesh> <out-dir>
# The Qt libraries and plugins are copied next to the program and found
# through RPATH and qt.conf, so no Qt has to be installed (LGPL: shared
# libraries, replaceable; see platform/desktop/qt/licenses).
set -eu
gui=$1
node=$2
out=$3
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

rm -rf "$out"
mkdir -p "$out/lib" "$out/plugins"
cp "$gui" "$out/indiemesh-gui"
cp "$node" "$out/indiemesh"

# Libraries that belong to Qt or that differ between distributions.
bundled='libQt6|libicu|libdouble-conversion|libmd4c|libb2|libpcre2-16'

plugdir=$(dirname "$(find /usr/lib /usr/lib64 /usr/local -type d -path '*plugins/platforms' 2>/dev/null | head -n 1)")
[ -d "$plugdir" ] || { echo "Qt plugin directory not found" >&2; exit 1; }
for kind in platforms platforminputcontexts xcbglintegrations imageformats \
            wayland-decoration-client wayland-graphics-integration-client \
            wayland-shell-integration; do
  if [ -d "$plugdir/$kind" ]; then
    mkdir -p "$out/plugins/$kind"
    cp "$plugdir/$kind/"*.so "$out/plugins/$kind/" 2>/dev/null || true
  fi
done

copy_deps() {
  ldd "$1" 2>/dev/null | awk '/=> \// {print $3}' | grep -E "/($bundled)" | while read -r lib; do
    base=$(basename "$lib")
    if [ ! -e "$out/lib/$base" ]; then
      cp -L "$lib" "$out/lib/$base"
      copy_deps "$out/lib/$base"
    fi
  done
}
copy_deps "$out/indiemesh-gui"
find "$out/plugins" -name '*.so' | while read -r p; do copy_deps "$p"; done

patchelf --force-rpath --set-rpath '$ORIGIN/lib' "$out/indiemesh-gui"
for l in "$out"/lib/*.so*; do patchelf --force-rpath --set-rpath '$ORIGIN' "$l"; done
find "$out/plugins" -name '*.so' | while read -r p; do
  depth=$(echo "${p#"$out"/}" | tr -cd / | wc -c)
  up=$(printf '../%.0s' $(seq 1 "$depth"))
  patchelf --force-rpath --set-rpath "\$ORIGIN/${up}lib" "$p"
done

printf '[Paths]\nPlugins = plugins\n' > "$out/qt.conf"
ldd "$out/indiemesh-gui" | awk '/libQt6Core/ {print $1}' >/dev/null
strings "$out/lib/libQt6Core.so.6" | grep -m1 -E '^6\.[0-9]+\.[0-9]+$' > "$out/lib/QT-VERSION" || true

mkdir -p "$out/licenses"
cp "$root/LICENSE" "$out/LICENSE"
cp "$root/platform/desktop/qt/licenses/"* "$out/licenses/"
cp "$root/VERSION" "$out/VERSION"
echo "packaged $(du -sh "$out" | cut -f1) in $out"
