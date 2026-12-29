#!/bin/bash
set -euo pipefail
umask 077
[[ "${GITHUB_ACTIONS:-}" == true && "${RUNNER_OS:-}" == macOS ]] || exit 1
: "${SPARKLE_PRIVATE_KEY:?}" "${RELEASE_VERSION:?}"
[[ "$GITHUB_REPOSITORY" == "Sharkboy-j/DiskMap" && "$GITHUB_REF_NAME" == "v$RELEASE_VERSION" ]]
app=build/DiskMap.app
tools=build/sparkle/bin
codesign --verify --deep --strict "$app"
[[ "$(plutil -extract CFBundleVersion raw "$app/Contents/Info.plist")" == "$RELEASE_VERSION" ]]
[[ "$(plutil -extract SUPublicEDKey raw "$app/Contents/Info.plist")" == "$(cat Sparkle.pub)" ]]

# Сверяем открытый ключ с приложением, не записывая секрет в файл или связку ключей.
swift -e '
import CryptoKit
import Foundation
let seed = Data(base64Encoded: ProcessInfo.processInfo.environment["SPARKLE_PRIVATE_KEY"]!.trimmingCharacters(in: .whitespacesAndNewlines))!
let key = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
print(key.publicKey.rawRepresentation.base64EncodedString())
' | cmp - Sparkle.pub

sign_update() {
    printf '%s\n' "$SPARKLE_PRIVATE_KEY" | "$tools/sign_update" --ed-key-file - "$@"
}

archive="DiskMap-$RELEASE_VERSION-arm64.zip"
ditto -c -k --keepParent "$app" "build/$archive"
attributes=$(sign_update "build/$archive")
cat > build/appcast.xml <<XML
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>DiskMap</title>
    <item>
      <title>DiskMap $RELEASE_VERSION</title>
      <pubDate>$(LC_ALL=C date -Ru)</pubDate>
      <sparkle:version>$RELEASE_VERSION</sparkle:version>
      <sparkle:shortVersionString>$RELEASE_VERSION</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>13.0</sparkle:minimumSystemVersion>
      <enclosure url="https://github.com/$GITHUB_REPOSITORY/releases/download/$GITHUB_REF_NAME/$archive" $attributes type="application/octet-stream"/>
    </item>
  </channel>
</rss>
XML
sign_update build/appcast.xml
sign_update --verify build/appcast.xml
(cd build && shasum -a 256 "$archive" appcast.xml > SHA256SUMS)
