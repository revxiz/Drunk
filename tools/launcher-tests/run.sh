#!/bin/bash
# Run the launcher's offline tests (bundles, signatures, manifests, mirrors, downloads, links, the
# cookie jar) and the check of ATL's shader rewrite. With DRUNK_TEST_APKS="a.apk:b.apk" the
# signature verifier also runs against real APKs and tampered copies of them.
set -eu
cd "$(dirname "$0")/../.."
cargo test -p drunk "$@"
if [ -n "${DRUNK_TEST_APKS:-}" ]; then
    cargo test -p drunk --release real_apks -- --ignored
fi
