# Razer Mouse Settings: unofficial settings app for Razer mice on Linux
# (Rust, GTK4, libadwaita). Tested on the Razer Basilisk V2; other Razer mice are
# shown read-only.
#
# Crate dependencies are vendored (Source1, made by make-srpm.sh with
# `cargo vendor --locked`), following the Fedora Rust guidelines for
# packages built outside the Fedora crate ecosystem: gtk4-rs 0.11 and
# libadwaita-rs 0.9 are pinned exactly and not all of them are packaged.
# The binary links the system libgtk-4 and libadwaita-1 dynamically.
#
# The udev rule lets the logged-in user open the mouse's settings interface
# (hidraw, USB interface 0) without root.
#
# Not affiliated with or endorsed by Razer Inc. Razer and Basilisk are
# trademarks of Razer Inc.

%global app_id xyz.scottnelson.RazerMouseSettings

Name:           razer-mouse-settings
Version:        0.1.0
Release:        1%{?dist}
Summary:        Unofficial settings app for Razer mice

SourceLicense:  MIT AND (LGPL-3.0-only OR CC-BY-SA-3.0)
# razer-mouse-settings itself: MIT. The app icons are adwaita-icon-theme's input-mouse,
# LGPL-3.0-only OR CC-BY-SA-3.0. Statically linked crates (see
# cargo-vendor.txt): MIT, MIT OR Apache-2.0, Unlicense OR MIT.
License:        MIT AND (MIT OR Apache-2.0) AND (Unlicense OR MIT) AND (LGPL-3.0-only OR CC-BY-SA-3.0)
URL:            https://github.com/NelsonScott/razer-mouse-settings
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.xz

ExclusiveArch:  %{rust_arches}

BuildRequires:  cargo-rpm-macros >= 26
BuildRequires:  pkgconfig(gtk4) >= 4.18
BuildRequires:  pkgconfig(libadwaita-1) >= 1.8
BuildRequires:  desktop-file-utils
BuildRequires:  appstream
BuildRequires:  systemd-rpm-macros

Requires:       hicolor-icon-theme
# The udev rule tags the device with uaccess (systemd-logind).
Requires:       systemd-udev

%description
A small window for the speeds saved inside a Razer mouse: one speed (DPI)
slider, the saved speeds the buttons behind the wheel switch between (one
to five, as chips to switch, add and remove), the report rate, the profile
in use and the factory speeds. Everything is saved in the mouse. No driver,
no daemon, no account. Tested on the Razer Basilisk V2; other Razer mice
are shown read-only. On GNOME it also sets the desktop pointer speed.

%prep
%autosetup -n %{name}-%{version} -p1 -a1
%cargo_prep -v vendor

%build
%cargo_build
%{cargo_license_summary}
%{cargo_license} > LICENSE.dependencies
%{cargo_vendor_manifest}

%install
install -Dpm0755 target/rpm/razer-mouse-settings %{buildroot}%{_bindir}/razer-mouse-settings
install -Dpm0644 data/%{app_id}.desktop %{buildroot}%{_datadir}/applications/%{app_id}.desktop
install -Dpm0644 data/icons/%{app_id}.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
install -Dpm0644 data/icons/%{app_id}-symbolic.svg %{buildroot}%{_datadir}/icons/hicolor/symbolic/apps/%{app_id}-symbolic.svg
install -Dpm0644 data/%{app_id}.metainfo.xml %{buildroot}%{_metainfodir}/%{app_id}.metainfo.xml
install -Dpm0644 data/70-razer-mouse.rules %{buildroot}%{_udevrulesdir}/70-razer-mouse.rules

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/%{app_id}.desktop
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/%{app_id}.metainfo.xml
%cargo_test

%post
%udev_rules_update

%postun
%udev_rules_update

%files
%license LICENSE LICENSE.dependencies cargo-vendor.txt
%doc README.md
%{_bindir}/razer-mouse-settings
%{_datadir}/applications/%{app_id}.desktop
%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
%{_datadir}/icons/hicolor/symbolic/apps/%{app_id}-symbolic.svg
%{_metainfodir}/%{app_id}.metainfo.xml
%{_udevrulesdir}/70-razer-mouse.rules

%changelog
* Thu Dec 03 2026 Scott Nelson <8241108+NelsonScott@users.noreply.github.com> - 0.1.0-1
- First package: speed slider, saved speeds as chips (1 to 5), report rate,
  profile, factory speeds; udev rule for the Razer Basilisk V2
