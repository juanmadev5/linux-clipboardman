# Packages the files prepared by build.sh. Use that script, not this file alone.
# The binary is already stripped, and the libraries it needs are found by rpmbuild.
%global debug_package %{nil}
%global _build_id_links none
%global __os_install_post %{nil}

Name:           clipboardman
Version:        %{app_version}
Release:        1
Summary:        Clipboard history for the desktop
License:        MIT
URL:            https://github.com/juanmadev5/linux-clipboardman
Requires:       gtk4 >= 4.6
Recommends:     (gnome-keyring or kf6-kwallet or keepassxc)
Suggests:       gnome-shell-extension-appindicator

%description
Keeps text, images and files that were copied, with search, pinned
entries, a tray icon and a keyboard shortcut.

%install
mkdir -p %{buildroot}
cp -a %{app_files}/. %{buildroot}/

%files
/usr/bin/clipboardman
/usr/share/applications/dev.clipboardman.Clipboardman.desktop
%dir /usr/share/doc/clipboardman
%license /usr/share/doc/clipboardman/copyright
