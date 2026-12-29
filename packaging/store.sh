#!/usr/bin/env bash
# Build the AppManager desktop bundle with the same glibc floor as our portable release.
#   RINGDESIGNER_OFFLINE=1 packaging/store.sh
#   packaging/store.sh --publish "Release notes"    # AS_URL and AS_KEY in the environment
set -euo pipefail
cd "$(dirname "$0")"
source bundle.env
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "../crates/$PACKAGE/Cargo.toml" | head -1)
target=linux-x86_64
bundle="../dist/$SLUG-$version-$target.tar.gz"
api() {
  printf 'x-api-key: %s\n' "$AS_KEY" | curl -fsS -H @- "$@"
}
if [ "$#" -eq 0 ]; then
  ./package.sh linux-portable
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  install -Dm755 "../dist/$BIN-$version-$target/$BIN" "$tmp/bin/$BIN"
  install -Dm644 "$DESKTOP_FILE" "$tmp/share/applications/$APP_ID.desktop"
  install -Dm644 "$ICON_PNG" "$tmp/share/icons/hicolor/192x192/apps/$APP_ID.png"
  install -Dm644 "$ICON_SVG" "$tmp/share/icons/hicolor/scalable/apps/$APP_ID.svg"
  printf '{"slug":"%s","bin":"%s","app_id":"%s","version":"%s"}\n' \
    "$SLUG" "$BIN" "$APP_ID" "$version" > "$tmp/manifest.json"
  tar --owner=0 --group=0 -czf "$bundle" -C "$tmp" manifest.json bin share
  sha256sum "$bundle"
elif [ "$#" -eq 2 ] && [ "$1" = --publish ]; then
  : "${AS_KEY:?Missing store key}" "${AS_URL:?Missing store URL}"
  # The store replaces its only copy on upload. Reject a downgrade, unknown app or unreadable catalog.
  api "$AS_URL/api/apps" | python3 -c '
import json, sys
slug, target, version = sys.argv[1:]
app = next(a for a in json.load(sys.stdin)["apps"] if a["slug"] == slug)
current = (app.get("desktop") or {}).get(target)
def release(v):
    return tuple(map(int, v.split("+")[0].split("-")[0].split(".")))
if current and release(current["version"]) >= release(version):
    sys.exit("Store already has " + current["version"])' "$SLUG" "$target" "$version"
  [ "$(stat -c %s "$bundle")" -le $((95 * 1024 * 1024)) ] || { echo "Bundle exceeds store limit" >&2; exit 1; }
  query=$(python3 -c 'import urllib.parse,sys; print(urllib.parse.urlencode(dict(zip(["version","bin","app_id","notes"],sys.argv[1:]))))' "$version" "$BIN" "$APP_ID" "$2")
  endpoint="$AS_URL/$SLUG/desktop/$target"
  api -X POST -H 'content-type: application/gzip' --data-binary "@$bundle" "$endpoint/upload?$query"
  api "$endpoint/update.json" | python3 -c '
import hashlib, json, sys
build = json.load(sys.stdin)["build"]
with open(sys.argv[1], "rb") as f:
    if build["version"] != sys.argv[2] or build["sha256"] != hashlib.file_digest(f,"sha256").hexdigest():
        sys.exit("Published build does not match local bundle")
print("Verified", build["version"], build["sha256"])' "$bundle" "$version"
else
  echo 'usage: packaging/store.sh [--publish "release notes"]' >&2
  exit 2
fi
