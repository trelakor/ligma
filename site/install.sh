#!/bin/sh
# Installs Ligma on Linux:
#
#   curl -fsSL https://www.useligma.com/install.sh | sh
#
# Takes the latest release's package for this processor (x86_64 or ARM64)
# and distro, a .deb, an .rpm or an Arch package, and installs it with sudo.
# Elsewhere, or without sudo, it puts the AppImage in ~/.local/bin. Ligma
# updates itself after that
#
# It all runs from `main`, at the end, so a download cut short runs nothing

set -eu

MANIFEST=https://github.com/trelakor/ligma/releases/latest/download/latest.json
RELEASES=https://github.com/trelakor/ligma/releases

say() {
  printf '%s\n' "$*"
}

fail() {
  printf 'Ligma: %s\n' "$*" >&2
  exit 1
}

has() {
  command -v "$1" >/dev/null 2>&1
}

# Downloads $1 to $2, over HTTPS only, even after a redirect
fetch() {
  if has curl; then
    curl -fsSL --proto '=https' --tlsv1.2 -o "$2" "$1"
  elif has wget; then
    wget -q --https-only -O "$2" "$1"
  else
    fail "needs curl or wget to download Ligma"
  fi
}

# The URL in latest.json ($1) of the $3 package for processor $2, under
# `linux-<processor>-<package>` as the release workflow writes it, whether the
# file is on one line or many
package_url() {
  tr ',{}' '\n\n\n' <"$1" | awk -v key="\"linux-$2-$3\"" '
    index($0, key) { found = 1; next }
    found && /"url"/ { sub(/.*"url"[ \t]*:[ \t]*"/, ""); sub(/".*/, ""); print; exit }'
}

# Puts the AppImage ($1) in ~/.local/bin as `ligma`, where its updates replace
# it, with a launcher entry. Ligma writes the icon the entry names when it
# starts
install_appimage() {
  bin=${XDG_BIN_HOME:-$HOME/.local/bin}
  data=${XDG_DATA_HOME:-$HOME/.local/share}
  mkdir -p "$bin" "$data/applications"
  mv "$1" "$bin/ligma"
  chmod +x "$bin/ligma"
  cat >"$data/applications/ligma.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Ligma
Comment=Lightweight desktop app for Figma
Exec="$bin/ligma" %u
Icon=$data/dev.ligma.client/ligma.png
StartupWMClass=ligma
Categories=Graphics;
Terminal=false
EOF
  # AppImages mount themselves with FUSE 2
  if ! { ldconfig -p || /sbin/ldconfig -p; } 2>/dev/null | grep -q 'libfuse\.so\.2'; then
    say "AppImages need FUSE 2, which isn't installed. Install your distro's libfuse2 (or fuse2) package before opening Ligma"
  fi
  case ":$PATH:" in
    *":$bin:"*) run=ligma ;;
    *) run="$bin/ligma" ;;
  esac
}

main() {
  [ "$(uname -s)" = Linux ] || fail "this script is for Linux. Get Ligma for macOS and Windows at https://www.useligma.com"

  case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "there's no Ligma for $(uname -m) processors, only for x86_64 and ARM64" ;;
  esac

  # Ligma is built on Ubuntu 24.04, so it needs its glibc or a newer one
  glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | cut -d' ' -f2)
  major=${glibc%%.*}
  minor=${glibc#*.}
  minor=${minor%%.*}
  case "$major$minor" in
    '' | *[!0-9]*) fail "needs glibc 2.39 or newer, which this system doesn't have" ;;
  esac
  if [ "$major" -lt 2 ] || { [ "$major" -eq 2 ] && [ "$minor" -lt 39 ]; }; then
    fail "needs glibc 2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40 or later), and this system has $glibc"
  fi

  if [ "$(id -u)" -eq 0 ]; then
    sudo=
  elif has sudo; then
    sudo=sudo
  elif has doas; then
    sudo=doas
  else
    sudo=none
  fi
  if [ "$sudo" = none ]; then
    kind=appimage
  elif has apt-get; then
    kind=deb
  elif has dnf || has zypper; then
    kind=rpm
  elif has pacman; then
    kind=pacman
  else
    kind=appimage
  fi

  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  # dash skips the EXIT trap when a signal stops it
  trap 'exit 130' INT TERM HUP
  # apt reads the package as its own `_apt` user
  chmod 755 "$dir"

  fetch "$MANIFEST" "$dir/latest.json" || fail "couldn't reach GitHub to find the latest release"
  version=$(sed -n 's/.*"version"[ \t]*:[ \t]*"\([^"]*\)".*/\1/p' "$dir/latest.json" | head -n 1)
  url=$(package_url "$dir/latest.json" "$arch" "$kind")
  [ -n "$url" ] || fail "the latest release, $version, has no $kind package for $arch. See $RELEASES"
  file="$dir/${url##*/}"

  say "Downloading Ligma $version ($kind, $arch)..."
  fetch "$url" "$file" || fail "couldn't download $url"

  run=ligma
  case "$kind" in
    deb)
      say "Installing with apt..."
      # Prompts, like needrestart's, can't be answered with the script piped in
      $sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y "$file"
      ;;
    rpm)
      if has dnf; then
        say "Installing with dnf..."
        $sudo dnf install -y "$file"
      else
        # Ligma's .rpm isn't GPG-signed, which zypper otherwise refuses
        say "Installing with zypper..."
        $sudo zypper --non-interactive install --allow-unsigned-rpm "$file"
      fi
      ;;
    pacman)
      say "Installing with pacman..."
      $sudo pacman -U --noconfirm "$file"
      ;;
    appimage)
      install_appimage "$file"
      ;;
  esac

  say "Ligma $version is installed. Open it from your apps, or run $run"
}

main "$@"
