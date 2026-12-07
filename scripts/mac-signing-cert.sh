#!/bin/sh
# Creates a self-signed code signing certificate, "Rove Local Code Signing", in the login
# keychain. Builds signed with it keep the same identity, so macOS keeps the Accessibility
# permission across rebuilds. Run once per Mac, before `pnpm tauri build --bundles app`.
set -eu

NAME="Rove Local Code Signing"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"

if security find-certificate -c "$NAME" "$KEYCHAIN" >/dev/null 2>&1; then
    echo "\"$NAME\" is already in the login keychain."
    exit 0
fi

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
pass=$(openssl rand -hex 16)

openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
    -subj "/CN=$NAME" \
    -addext "basicConstraints=critical,CA:false" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" \
    -keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null

# -legacy: macOS's keychain can't read the PKCS#12 encryption OpenSSL 3 uses by default.
legacy=""
openssl version | grep -q '^OpenSSL 3' && legacy="-legacy"
openssl pkcs12 -export $legacy -name "$NAME" -passout "pass:$pass" \
    -inkey "$dir/key.pem" -in "$dir/cert.pem" -out "$dir/cert.p12"

# -T lets codesign use the key without asking each time.
security import "$dir/cert.p12" -k "$KEYCHAIN" -P "$pass" -T /usr/bin/codesign
echo "Added \"$NAME\" to the login keychain."
