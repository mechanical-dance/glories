#!/bin/zsh
# Build the contacts helper with the hardened runtime. Any rebuild changes the signature, so macOS asks again.
set -euo pipefail
cd "${0:A:h}"
swiftc -O -swift-version 5 people.swift -o people \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist -Xlinker Info.plist
codesign --force --sign - --identifier com.vibezone.glories.people --options runtime \
  --entitlements entitlements.plist people
