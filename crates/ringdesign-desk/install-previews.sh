#!/usr/bin/env bash
# Private previews only. Does not touch ring-designer.service or its inbox.
# Run with --tailscale to add the two page routes to this machine's tailnet.
set -euo pipefail
cd "$(dirname "$0")/../.."
case "${1:-}" in
  --tailscale|'') ;;
  *) echo 'usage: install-previews.sh [--tailscale]' >&2; exit 2 ;;
esac
publish=${1:-}
workshop_host=
workshop_login=
if [ "$publish" = --tailscale ]; then
  # Keep the customer page available to the tailnet. Only the machine owner's
  # Tailscale identity can load the workshop queue through Serve.
  status=$(tailscale status --json)
  workshop_host=$(jq -er '.Self.DNSName | rtrimstr(".")' <<<"$status")
  workshop_login=$(jq -er '.User[(.Self.UserID | tostring)].LoginName' <<<"$status")
  [[ "$workshop_host" =~ ^[a-zA-Z0-9.-]+\.ts\.net$ && "$workshop_login" =~ ^[a-zA-Z0-9._@+-]+$ ]] || {
    echo 'Cannot identify the Tailscale account for workshop access.' >&2
    exit 1
  }
fi
crates/ringdesign-web/build.sh
cargo build --release --locked -p ringdesign-desk

install_studio() {
  local slug=$1 shop=$2 page=$3 inbox=$4
  local dest="$HOME/.local/share/$slug" service="$slug-preview.service"
  local studio_url="http://127.0.0.1:$page/$slug/"
  if [ -n "$workshop_host" ]; then studio_url="https://$workshop_host/$slug/"; fi
  local units="$HOME/.config/systemd/user"
  mkdir -p "$units"
  install -d -m700 "$dest" "$dest/quotes"
  local staging
  staging=$(mktemp -d "$dest/stage-XXXXXX")
  cp -r crates/ringdesign-web/dist "$staging/web"
  if [ "$shop" = kings ]; then
    cp docs/customer-studio.html "$staging/web/plan.html"
  fi
  install -m755 target/release/quote-desk "$staging/quote-desk"
  cat > "$staging/$service" <<EOF
[Unit]
Description=Private $slug preview with isolated test quotes
After=network.target

[Service]
ExecStart=%h/.local/share/$slug/quote-desk
Environment=QUOTE_DESK_SHOP=$shop
Environment=QUOTE_DESK_PREVIEW=1
Environment=QUOTE_DESK_WEB=%h/.local/share/$slug/web
Environment=QUOTE_DESK_DATA=%h/.local/share/$slug/quotes
Environment=QUOTE_DESK_PAGE_PORT=$page
Environment=QUOTE_DESK_INBOX_PORT=$inbox
Environment=QUOTE_DESK_PAGE_URL=$studio_url
Environment=QUOTE_DESK_MOUNT=/$slug
Environment=QUOTE_DESK_WORKSHOP_HOST=$workshop_host
Environment=QUOTE_DESK_WORKSHOP_LOGIN=$workshop_login
Restart=on-failure
RestartSec=3
MemoryMax=3G
NoNewPrivileges=yes
PrivateTmp=yes
UMask=0077

[Install]
WantedBy=default.target
EOF
  # Assets live in memory until restart. Keep the last bundle for rollback.
  rm -rf "$dest/web.previous"
  if [ -d "$dest/web" ]; then mv "$dest/web" "$dest/web.previous"; fi
  mv "$staging/web" "$dest/web"
  mv "$staging/quote-desk" "$dest/quote-desk"
  mv "$staging/$service" "$units/$service"
  rmdir "$staging"
  systemctl --user daemon-reload
  systemctl --user enable "$service"
  systemctl --user restart "$service"
  curl --retry 8 --retry-delay 1 --retry-connrefused -fs "http://127.0.0.1:$page/$slug/" -o /dev/null
  if [ "$publish" = --tailscale ]; then
    # Never forward a preview inbox.
    tailscale serve --bg --yes --set-path "/$slug" "http://127.0.0.1:$page/$slug"
  fi
}
install_studio ring-studio kings 8943 8944
install_studio jeweler-studio jeweler 8945 8946
