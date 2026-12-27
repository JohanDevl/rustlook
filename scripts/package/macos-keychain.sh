#!/usr/bin/env bash
# The keychain that signs the macOS packages in CI, from the secrets of the repository.
# packaging/macos/SIGNING.md says how to get them.
#
#   scripts/package/macos-keychain.sh create    before scripts/package/macos.sh
#   scripts/package/macos-keychain.sh delete    after it, whatever happened
#
# MACOS_CERTIFICATE            "Developer ID Application" certificate and its key: a .p12, in base64
# MACOS_CERTIFICATE_PASSWORD   password of the .p12
# MACOS_NOTARY_KEY             text of the .p8 key of the App Store Connect API
# MACOS_NOTARY_KEY_ID          its key ID
# MACOS_NOTARY_ISSUER_ID       its issuer ID
#
# None of them set: nothing to do, the packages are signed ad hoc. Only some of them set is an
# error, so that a release is never unsigned by mistake.
#
# In GitHub Actions, `create` passes what macos.sh needs to the next steps (GITHUB_ENV) and
# sets the output `signed`.
set -euo pipefail

command="${1:?create or delete}"
work="${RUNNER_TEMP:?the temporary folder of the job}"
keychain="$work/rustlook-signing.keychain-db"
profile=rustlook-notary

case "$command" in
  create) ;;
  delete)
    # Takes the keychain out of the search list too.
    if [ -e "$keychain" ]; then security delete-keychain "$keychain"; fi
    exit 0
    ;;
  *) echo "$command: expected create or delete" >&2; exit 1 ;;
esac

missing=()
names=(MACOS_CERTIFICATE MACOS_CERTIFICATE_PASSWORD MACOS_NOTARY_KEY MACOS_NOTARY_KEY_ID MACOS_NOTARY_ISSUER_ID)
for name in "${names[@]}"; do
  if [ -z "${!name:-}" ]; then missing+=("$name"); fi
done
if [ "${#missing[@]}" -eq "${#names[@]}" ]; then
  echo "::notice::No Apple secrets here: the macOS packages are not signed by Apple."
  echo "signed=false" >> "${GITHUB_OUTPUT:-/dev/null}"
  exit 0
fi
if [ "${#missing[@]}" -gt 0 ]; then
  echo "::error::Apple signing is only partly set up. Missing secrets: ${missing[*]}. Add them, or remove the others to build without signing." >&2
  exit 1
fi

umask 077
secrets="$(mktemp -d "$work/signing.XXXXXX")"
trap 'rm -rf "$secrets"' EXIT
if ! printf '%s' "$MACOS_CERTIFICATE" | base64 --decode > "$secrets/certificate.p12"; then
  echo "::error::MACOS_CERTIFICATE is not base64: it must hold the output of base64 -i certificate.p12" >&2
  exit 1
fi
printf '%s\n' "$MACOS_NOTARY_KEY" > "$secrets/notary.p8"

# Its password is only needed here: the keychain stays unlocked for the rest of the job.
password="$(openssl rand -hex 24)"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$secrets/certificate.p12" -k "$keychain" -f pkcs12 \
  -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
# Without this, codesign waits for somebody to allow it to use the key.
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null

# codesign only builds the chain of certificates from the keychains of the search list.
searched=()
while IFS= read -r line; do
  line="${line#*\"}"
  searched+=("${line%\"*}")
done < <(security list-keychains -d user)
security list-keychains -d user -s "$keychain" ${searched[@]+"${searched[@]}"}

# The fingerprint, not the name: it stays the one to use if a renewed certificate has the same name.
identities="$(security find-identity -p codesigning "$keychain")"
identity="$(sed -n 's/^ *[0-9]*) \([0-9A-F]\{40\}\) "Developer ID Application: .*/\1/p' <<< "$identities" | head -1)"
if [ -z "$identity" ]; then
  echo "::error::MACOS_CERTIFICATE holds no \"Developer ID Application\" certificate with its private key. Found:" >&2
  echo "$identities" >&2
  exit 1
fi

# Asks Apple whether the key is valid, unless NOTARY_VALIDATE=no (to try this script).
validate=--validate
if [ "${NOTARY_VALIDATE:-yes}" = no ]; then validate=--no-validate; fi
xcrun notarytool store-credentials "$profile" "$validate" --keychain "$keychain" \
  --key "$secrets/notary.p8" --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER_ID"

{
  echo "MACOS_CODESIGN_IDENTITY=$identity"
  echo "MACOS_NOTARY_PROFILE=$profile"
  echo "MACOS_NOTARY_KEYCHAIN=$keychain"
} >> "${GITHUB_ENV:-/dev/stdout}"
echo "signed=true" >> "${GITHUB_OUTPUT:-/dev/null}"
