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
        echo "Removing temporary signing keychain"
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
    if [[ "${1:-}" == release && "${GITHUB_ACTIONS:-}" == true ]]; then
        security list-keychains -d user -s "$keychain" "$HOME/Library/Keychains/login.keychain-db"
    fi
    security import "$local_p12" -k "$keychain" -P "$password" -T /usr/bin/codesign -T /usr/bin/security
    echo "Configuring private key access"
    security set-key-partition-list -S apple-tool:,apple:,codesign: -t private -k "$unlock" "$keychain" >/dev/null
    unset password unlock
    if [[ "${1:-}" == release && "${GITHUB_ACTIONS:-}" == true ]]; then
        # В системной связке одноразового раннера остаётся только открытый
        # сертификат до уничтожения ВМ. Снятие доверия требует диалога macOS.
        [[ "$SIGNING_RUNNER" == github-hosted ]]
        security find-certificate -c "DiskMap Release Signing" -p "$keychain" | openssl x509 -outform DER > "$work/signing.cer"
        [[ "$(shasum "$work/signing.cer" | cut -d ' ' -f1 | tr a-f A-F)" == "$identity" ]]
        sudo -n security add-trusted-cert -d -r trustRoot -p codeSign -k /Library/Keychains/System.keychain "$work/signing.cer"
        security find-identity -v -p codesigning "$keychain" | grep -F "$identity"
        sign=(codesign --force --timestamp=none --sign "$identity")
    else
        sign=(codesign --force --timestamp=none --keychain "$keychain" --sign "$identity")
    fi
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
