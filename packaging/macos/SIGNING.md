# Signing the macOS packages

`release.yml` signs and notarizes the macOS files as soon as five secrets are set in the
repository. There is nothing to change in the code.

| Secrets | Releases (`release`) and nightlies (`develop`) |
|---|---|
| None | Built and published, not signed by Apple |
| All five | Signed and notarized |
| Only some, or one that Apple refuses | The build fails and nothing is published |

A build started by hand and a pull request are never signed by Apple.

## 1. Join the Apple Developer Program

Enroll at <https://developer.apple.com/programs/enroll/> (a paid yearly membership). As an
individual, your legal name is the one macOS shows as the developer.

## 2. Create the certificate

Only the Account Holder of the membership can create it.

1. On a Mac, open Keychain Access, then **Certificate Assistant > Request a Certificate From a
   Certificate Authority**. Enter your email address, choose **Saved to disk**.
2. At <https://developer.apple.com/account/resources/certificates/add>, choose **Developer ID
   Application** (not *Apple Distribution*, nor *Developer ID Installer*), the **G2 Sub-CA**, and
   upload the request.
3. Download the certificate and open it, to add it to the login keychain.
4. In Keychain Access, under **My Certificates**, right click *Developer ID Application: ...* and
   export it as `certificate.p12`, with a strong password. If `.p12` is not offered, the private
   key is missing: use the Mac that made the request.

Keep a copy of the `.p12` and its password in a password manager.

## 3. Create the notarization key

In App Store Connect, **Users and Access > Integrations > App Store Connect API**, tab **Team
Keys** (an individual key does not work here), create a key with the **Developer** role
(**App Manager** if Apple refuses it: CI checks the key before it packages). Download
`AuthKey_<key ID>.p8`: Apple offers it only once. Note the **Key ID** and, above the list, the
**Issuer ID**.

## 4. Set the secrets

From a clone of the repository. The last three commands ask for the value, so that it does not
stay in the history of the shell:

```sh
base64 -i certificate.p12 | gh secret set MACOS_CERTIFICATE
gh secret set MACOS_NOTARY_KEY < AuthKey_XXXXXXXXXX.p8
gh secret set MACOS_CERTIFICATE_PASSWORD
gh secret set MACOS_NOTARY_KEY_ID
gh secret set MACOS_NOTARY_ISSUER_ID
```

Then delete both files from the disk. Never commit them.

## 5. Check the first signed build

The next push to `develop` that changes more than documentation or the CI publishes a signed
nightly. Its notes say that it is signed and notarized. Download the `.dmg` with a browser, drag
Rustlook to Applications, then:

```sh
spctl --assess --type execute --verbose /Applications/Rustlook.app
xcrun stapler validate /Applications/Rustlook.app
```

The first one must answer `accepted` and `source=Notarized Developer ID`. Signed builds run under
the hardened runtime of macOS, which the ad hoc ones do not: also try the Microsoft sign-in (with a
passkey if you use one), reading a message, and a notification, before merging into `release`.

## Later

- **Renewal**: before the certificate expires, repeat steps 2 and 4. Files already published keep
  working, since their signature is timestamped.
- **Leaked key**: revoke the certificate at developer.apple.com and the API key in App Store
  Connect. Revoking the certificate also blocks the versions it already signed.
- **Without CI**: `scripts/package/macos.sh` signs with an identity of the login keychain:

  ```sh
  xcrun notarytool store-credentials rustlook-notary --key AuthKey_XXXXXXXXXX.p8 --key-id ... --issuer ...
  MACOS_CODESIGN_IDENTITY="Developer ID Application: ..." MACOS_NOTARY_PROFILE=rustlook-notary \
    scripts/package/macos.sh
  ```
