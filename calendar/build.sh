#!/bin/zsh
# Build the calendar helper with the hardened runtime. Any rebuild changes the signature, so macOS asks again.
set -euo pipefail
cd "${0:A:h}"
swiftc -O -swift-version 5 week.swift -o week \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist -Xlinker Info.plist
codesign --force --sign - --identifier com.vibezone.glories.week --options runtime \
  --entitlements entitlements.plist week
