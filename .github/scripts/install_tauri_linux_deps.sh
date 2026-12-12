#!/usr/bin/env bash
# Keep the Linux Tauri build dependencies identical in CI and release jobs.
set -euo pipefail

case "${1:-}" in
  test|bundle) mode=$1 ;;
  *) echo "usage: $0 test|bundle" >&2; exit 2 ;;
esac

sudo apt-get update
if [[ $mode == test ]]; then
  # Ubuntu 26.04 renamed the package. Both provide WebKitWebDriver.
  candidate=$(LC_ALL=C apt-cache policy webkitgtk-webdriver | awk '$1 == "Candidate:" { print $2 }')
  if [[ -n $candidate && $candidate != '(none)' ]]; then
    extra=(xvfb webkitgtk-webdriver)
  else
    extra=(xvfb webkit2gtk-driver)
  fi
else
  extra=(wget)
fi

sudo apt-get install -y \
  libwebkit2gtk-4.1-dev libjavascriptcoregtk-4.1-dev libgtk-3-dev \
  libsoup-3.0-dev libayatana-appindicator3-dev librsvg2-dev \
  libssl-dev libxdo-dev build-essential patchelf file "${extra[@]}"

if [[ $mode == test ]]; then
  command -v WebKitWebDriver
fi
