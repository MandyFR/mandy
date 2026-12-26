# Used by ../make-release-linux.sh, which gives the version and the folder with the package's files. What the launcher
# needs of the system's libraries, rpmbuild reads from the launcher itself.
%global debug_package %{nil}
%global __strip /bin/true
%global _build_id_links none

Name:           mandy
Version:        %{mandy_version}
Release:        1
Summary:        Launcher and runtime of Mandy
License:        GPL-3.0-or-later
ExclusiveArch:  x86_64
Requires:       python3 tar xdg-utils hicolor-icon-theme
Recommends:     gstreamer1-plugins-good vulkan-tools gamemode umu-launcher polkit

%description
A compatibility layer for your own copy of the game, and the launcher that sets it up. Holds no game files.

%install
cp -r %{mandy_root}/. %{buildroot}/

%files
%license /usr/share/licenses/mandy
/usr/bin/Mandy
/usr/share/mandy
/usr/share/applications/app.mandy.launcher.desktop
/usr/share/icons/hicolor/*/apps/app.mandy.launcher.png
/usr/share/metainfo/app.mandy.launcher.metainfo.xml
