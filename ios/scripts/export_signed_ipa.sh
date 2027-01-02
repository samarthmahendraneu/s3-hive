#!/usr/bin/env bash
set -euo pipefail

: "${IOS_CERTIFICATE_BASE64:?Add the IOS_CERTIFICATE_BASE64 Actions secret}"
: "${IOS_CERTIFICATE_PASSWORD:?Add the IOS_CERTIFICATE_PASSWORD Actions secret}"
: "${IOS_PROVISIONING_PROFILE_BASE64:?Add the IOS_PROVISIONING_PROFILE_BASE64 Actions secret}"

umask 077
signing_dir=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/s3hive-signing.XXXXXX")
keychain="$signing_dir/signing.keychain-db"
profile_path=""
existing_keychains=()
while IFS= read -r line; do
  path=${line#*\"}
  existing_keychains+=("${path%\"}")
done < <(security list-keychains -d user)

cleanup() {
  if [[ "${#existing_keychains[@]}" -gt 0 ]]; then
    security list-keychains -d user -s "${existing_keychains[@]}"
  fi
  security delete-keychain "$keychain" 2>/dev/null || true
  if [[ -n "$profile_path" ]]; then
    rm -f "$profile_path"
  fi
  rm -rf "$signing_dir"
}
trap cleanup EXIT

printf '%s' "$IOS_CERTIFICATE_BASE64" | base64 --decode > "$signing_dir/certificate.p12"
printf '%s' "$IOS_PROVISIONING_PROFILE_BASE64" | base64 --decode > "$signing_dir/profile.mobileprovision"
security cms -D -i "$signing_dir/profile.mobileprovision" -o "$signing_dir/profile.plist"

plist=/usr/libexec/PlistBuddy
profile_uuid=$("$plist" -c 'Print :UUID' "$signing_dir/profile.plist")
team=$("$plist" -c 'Print :TeamIdentifier:0' "$signing_dir/profile.plist")
application=$("$plist" -c 'Print :Entitlements:application-identifier' "$signing_dir/profile.plist")
if [[ "$application" != *.com.s3hive.app ]] ||
   ! "$plist" -c 'Print :ProvisionedDevices:0' "$signing_dir/profile.plist" >/dev/null 2>&1; then
  echo 'Use an Ad Hoc provisioning profile for com.s3hive.app with at least one registered device.' >&2
  exit 1
fi

profile_dir="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"
mkdir -p "$profile_dir" build
profile_path="$profile_dir/$profile_uuid.mobileprovision"
cp "$signing_dir/profile.mobileprovision" "$profile_path"

keychain_password=$(openssl rand -hex 24)
security create-keychain -p "$keychain_password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
security import "$signing_dir/certificate.p12" -P "$IOS_CERTIFICATE_PASSWORD" -A -t cert -f pkcs12 -k "$keychain"
security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain" >/dev/null
security list-keychains -d user -s "$keychain" "${existing_keychains[@]}"
unset IOS_CERTIFICATE_BASE64 IOS_CERTIFICATE_PASSWORD IOS_PROVISIONING_PROFILE_BASE64

xcodebuild -project ios/S3HiveApp/S3HiveApp.xcodeproj -scheme S3HiveApp -configuration Release \
  -destination 'generic/platform=iOS' -archivePath build/S3HiveApp.xcarchive \
  ${S3_HIVE_VERSION:+MARKETING_VERSION="$S3_HIVE_VERSION"} CURRENT_PROJECT_VERSION="${GITHUB_RUN_NUMBER:-1}" \
  CODE_SIGN_STYLE=Manual DEVELOPMENT_TEAM="$team" CODE_SIGN_IDENTITY="Apple Distribution" \
  PROVISIONING_PROFILE_SPECIFIER="$profile_uuid" archive 2>&1 | tee build/xcodebuild.log

options="$signing_dir/ExportOptions.plist"
"$plist" -c 'Add :method string release-testing' \
  -c 'Add :signingStyle string manual' \
  -c 'Add :signingCertificate string Apple Distribution' \
  -c "Add :teamID string $team" \
  -c 'Add :provisioningProfiles dict' \
  -c "Add :provisioningProfiles:com.s3hive.app string $profile_uuid" "$options" >/dev/null

xcodebuild -exportArchive -archivePath build/S3HiveApp.xcarchive \
  -exportOptionsPlist "$options" -exportPath build/ios-signed 2>&1 | tee -a build/xcodebuild.log

ditto -x -k build/ios-signed/S3HiveApp.ipa "$signing_dir/exported"
app="$signing_dir/exported/Payload/S3HiveApp.app"
test -f "$app/embedded.mobileprovision"
codesign --verify --strict "$app"
