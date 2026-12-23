#!/bin/bash
# Runs in the container of build-deb.sh: /src is the source tree, /b the build
# directory, /out receives the package, /distro is the package of the
# distribution.
set -euo pipefail

if [ ! -f /b/build.ninja ]; then
    meson setup /b /src --prefix=/usr --sysconfdir=/etc --buildtype=release \
        --wrap-mode=nodownload -Dtests=false -Ddocumentation=false \
        -Dintrospection=disabled -Dsysprof=disabled
fi
meson compile -C /b

root=$(mktemp -d)/papers
DESTDIR=$root meson install -C /b --no-rebuild --quiet
libdir=$root/usr/lib/$(dpkg-architecture -qDEB_HOST_MULTIARCH)

# Development files
rm -rf "$root/usr/include" "$libdir/pkgconfig" "$libdir"/libpps*.so

find "$root" -type f \( -name '*.so*' -o -path '*/usr/bin/*' \) \
    -exec strip --strip-unneeded {} +

cp -a /distro/etc "$root/"
mkdir -p "$root/usr/share/doc/papers" "$root/DEBIAN"
gzip -9n "$root"/usr/share/man/man1/*.1
cp /distro/usr/share/doc/papers/copyright "$root/usr/share/doc/papers/"
for f in conffiles postinst postrm; do
    if [ -f "/distro/DEBIAN/$f" ]; then
        cp -a "/distro/DEBIAN/$f" "$root/DEBIAN/"
    fi
done
echo "activate-noawait ldconfig" > "$root/DEBIAN/triggers"

# Dependencies on shared libraries, except for our own ones
work=$(mktemp -d)
mkdir "$work/debian"
printf 'Source: papers\n\nPackage: papers\nArchitecture: any\n' > "$work/debian/control"
mapfile -t binaries < <(find "$root/usr" -type f \( -name '*.so*' -o -path '*/usr/bin/*' \))
shlibs=$(cd "$work" && dpkg-shlibdeps -O --ignore-missing-info \
    -l"$libdir" -xlibppsdocument-4.0-6 -xlibppsview-4.0-5 "${binaries[@]}" \
    | sed -n 's/^shlibs:Depends=//p')
[ -n "$shlibs" ]

# The date makes every build an upgrade of the previous one
version=$(meson introspect /b --projectinfo | sed -n 's/.*"version": "\([^"]*\)".*/\1/p')
version=$version+local$(date -u +%Y%m%d.%H%M%S)
arch=$(dpkg --print-architecture)
replaced="papers-common, libppsdocument-4.0-6, libppsview-4.0-5"

cat > "$root/DEBIAN/control" <<EOF
Package: papers
Version: $version
Architecture: $arch
Section: gnome
Priority: optional
Maintainer: Local build <root@localhost>
Installed-Size: $(du -sk --exclude=DEBIAN "$root" | cut -f1)
Depends: gsettings-desktop-schemas, shared-mime-info, dconf-gsettings-backend | gsettings-backend, $shlibs
Suggests: gvfs, nautilus-sendto, poppler-data, unrar
Provides: djvu-viewer, pdf-viewer, $replaced
Conflicts: $replaced
Replaces: $replaced
Homepage: https://apps.gnome.org/Papers/
Description: PDF document viewer for GNOME (local build)
 Papers is a document viewer for PDF, DjVu, TIFF and comic book files.
 .
 This package was built from a local source tree. It contains the application
 and its libraries, and replaces the packages of the distribution.
EOF
(cd "$root" && find . -path ./DEBIAN -prune -o -type f -printf '%P\0' \
    | sort -z | xargs -0 md5sum > DEBIAN/md5sums)

deb=papers_${version}_$arch.deb
dpkg-deb --root-owner-group --build "$root" "/out/$deb"

echo
echo "Built _build/$deb. Install it with:"
echo "  sudo apt install ./_build/$deb"
