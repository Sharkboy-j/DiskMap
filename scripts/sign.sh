#!/bin/bash
set -euo pipefail
app=build/DiskMap.app
framework="$app/Contents/Frameworks/Sparkle.framework"
nested="$framework/Versions/B"
sign=(codesign --force --sign -)
for component in "$nested"/XPCServices/*.xpc "$nested/Autoupdate" "$nested/Updater.app"; do
    "${sign[@]}" --preserve-metadata=entitlements "$component"
done
"${sign[@]}" "$framework"
"${sign[@]}" "$app"
codesign --verify --deep --strict --verbose "$app"
