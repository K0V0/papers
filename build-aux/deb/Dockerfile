ARG BASE_IMAGE
FROM ${BASE_IMAGE}
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        appstream blueprint-compiler build-essential ca-certificates cargo \
        desktop-file-utils dpkg-dev gettext git gsettings-desktop-schemas-dev \
        itstool libadwaita-1-dev libarchive-dev libdjvulibre-dev \
        libexempi-dev libgtk-4-dev libnautilus-extension-dev \
        libpoppler-glib-dev libspelling-1-dev libtiff-dev meson ninja-build \
        pkgconf
# Its AppArmor profile, copyright file and maintainer scripts are reused
RUN mkdir /distro && cd /tmp && apt-get download papers \
    && dpkg-deb -R papers_*.deb /distro && chmod -R a+rX /distro
