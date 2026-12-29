#!/bin/bash
set -euo pipefail
app=build/DiskMap.app
framework="$app/Contents/Frameworks/Sparkle.framework"
nested="$framework/Versions/B"
umask 077
identity=B585DCC26EA17A0C54B37F5A459B27FA346AF58F
local_p12="$HOME/Library/Application Support/DiskMap/signing/identity.p12"
sign=(codesign --force --sign -)
if [[ "${1:-}" == release || ( "${GITHUB_ACTIONS:-}" != true && -f "$local_p12" ) ]]; then
    work=$(mktemp -d)
    keychain="$work/signing.keychain-db"
    cleanup() {
        security delete-keychain "$keychain" >/dev/null 2>&1 || true
        rm -rf "$work"
    }
    trap cleanup EXIT
    if [[ "${1:-}" == release ]]; then
        : "${DISKMAP_SIGNING_P12:?}" "${DISKMAP_SIGNING_PASSWORD:?}"
        printf '%s' "$DISKMAP_SIGNING_P12" | base64 -D > "$work/identity.p12"
        local_p12="$work/identity.p12"
        password=$DISKMAP_SIGNING_PASSWORD
        unset DISKMAP_SIGNING_PASSWORD DISKMAP_SIGNING_P12
    else
        password=$(security find-generic-password -s local.diskmap.signing.p12 -a DiskMap -w)
    fi
    unlock=$(openssl rand -hex 32)
    security create-keychain -p "$unlock" "$keychain"
    security unlock-keychain -p "$unlock" "$keychain"
    security import "$local_p12" -k "$keychain" -P "$password" -T /usr/bin/codesign
    security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$unlock" "$keychain" >/dev/null
    unset password unlock
    sign=(codesign --force --timestamp=none --keychain "$keychain" --sign "$identity")
fi
for component in "$nested"/XPCServices/*.xpc "$nested/Autoupdate" "$nested/Updater.app"; do
    "${sign[@]}" --preserve-metadata=entitlements "$component"
done
"${sign[@]}" "$framework"
if [[ -n "${keychain:-}" ]]; then
    "${sign[@]}" -r="designated => identifier \"local.diskmap.app\" and certificate leaf = H\"$identity\"" "$app"
    codesign --verify -R="identifier \"local.diskmap.app\" and certificate leaf = H\"$identity\"" "$app"
else
    "${sign[@]}" "$app"
fi
codesign --verify --deep --strict --verbose "$app"
