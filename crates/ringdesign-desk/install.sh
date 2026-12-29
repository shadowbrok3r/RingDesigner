#!/usr/bin/env bash
# Builds the ring designer page and its quote server, installs both for this user and restarts the service.
set -euo pipefail
cd "$(dirname "$0")/../.."
crates/ringdesign-web/build.sh
cargo build --release -p ringdesign-desk
to="$HOME/.local/share/ring-designer"
mkdir -p "$to"
rm -rf "$to/web.new"
cp -r crates/ringdesign-web/dist "$to/web.new"
install -m 755 target/release/quote-desk "$to/quote-desk.new"
rm -rf "$to/web"
mv "$to/web.new" "$to/web"
mv "$to/quote-desk.new" "$to/quote-desk"
install -Dm 644 crates/ringdesign-desk/ring-designer.service "$HOME/.config/systemd/user/ring-designer.service"
systemctl --user daemon-reload
systemctl --user enable ring-designer.service
systemctl --user restart ring-designer.service
