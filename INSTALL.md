# Installing Keepsh

## Build Dependencies

### Ubuntu / Debian

```shell
sudo apt install build-essential pkg-config \
  libgtk-4-dev libadwaita-1-dev libvte-2.91-gtk4-dev \
  libssl-dev libssh2-1-dev libsecret-1-dev
```

### Fedora

```shell
sudo dnf install gcc pkgconf-pkg-config \
  gtk4-devel libadwaita-devel vte291-gtk4-devel \
  openssl-devel libssh2-devel libsecret-devel
```

### Arch Linux

```shell
sudo pacman -S --needed base-devel pkgconf \
  gtk4 libadwaita vte4 openssl libssh2 libsecret
```

## Compile and Run

```shell
cargo build --release
./target/release/keepsh
```

## Build Distribution Packages

```shell
# Debian .deb package (requires cargo-deb)
cargo deb

# RPM package (requires cargo-generate-rpm)
cargo build --release
strip -s target/release/keepsh
cargo generate-rpm
```

## Build Flatpak

```shell
flatpak install --user org.gnome.Sdk//47 org.gnome.Platform//47 \
  org.freedesktop.Sdk.Extension.rust-stable//24.08 \
  org.freedesktop.Sdk.Extension.llvm18//24.08

flatpak-builder --install repo packaging/flatpak/com.keepsh.App.json --user -y
```
