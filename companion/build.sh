#!/usr/bin/env bash
# Builds the floating macOS companion app (no Xcode project, no extra runtime dependencies).
set -euo pipefail
cd "$(dirname "$0")"
APP="build/Valentina Companion.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
swiftc -O -swift-version 5 -framework Cocoa -framework WebKit -o "$APP/Contents/MacOS/ValentinaCompanion" Companion.swift
cp Info.plist "$APP/Contents/Info.plist"
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
echo "built: $PWD/$APP"
