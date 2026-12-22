#!/bin/sh
set -eu
cd "$(dirname "$0")"
case "${1:-}" in primary|satellite) ;; *) echo 'Uso: install.sh primary|satellite' >&2; exit 2;; esac
test "$(id -u)" = 0
. /etc/os-release
case "$ID:$VERSION_CODENAME" in ubuntu:jammy|ubuntu:noble) ;; *) exit 2;; esac
for cmd in sudo visudo unattended-upgrade ssh python3; do command -v "$cmd" >/dev/null; done
/usr/bin/python3 -I -c 'import apt'
if ! id orchguard >/dev/null 2>&1; then
  useradd --system --user-group --create-home --home-dir /var/lib/orchguard --shell /bin/sh orchguard
fi
base=/etc/orquestrator-vps
install -d -m 0755 "$base"
install -m 0644 apt.conf security.conf "$base/"
install -m 0755 node.py /usr/local/sbin/orquestrator-node
install -m 0755 dispatch /usr/local/bin/orquestrator-dispatch
policy=$(mktemp)
trap 'rm -f "$policy"' EXIT
echo 'orchguard ALL=(root) NOPASSWD: /usr/local/sbin/orquestrator-node check, /usr/local/sbin/orquestrator-node patch, /usr/local/sbin/orquestrator-node preview, /usr/local/sbin/orquestrator-node apply-reviewed' > "$policy"
visudo -cf "$policy"
install -m 0440 "$policy" /etc/sudoers.d/orquestrator-vps
if [ "$1" = primary ]; then
  install -m 0755 fleet.py /usr/local/bin/orquestrator-fleet
  install -d -m 0755 /usr/local/lib/orquestrator-vps
  install -m 0644 fleet.py /usr/local/lib/orquestrator-vps/fleet.py
  install -m 0755 patches.py /usr/local/bin/orquestrator-vps-patches
  install -m 0644 orquestrator-vps-patches.service /etc/systemd/system/
  install -m 0644 orquestrator-vps.service orquestrator-vps.timer /etc/systemd/system/
  if [ ! -e "$base/inventory.json" ]; then echo '{"local":"check"}' > "$base/inventory.json"; fi
  if [ ! -e "$base/ssh_config" ]; then install -m 0644 /dev/null "$base/ssh_config"; fi
  systemctl daemon-reload
  systemctl enable --now orquestrator-vps.timer
  systemctl enable orquestrator-vps-patches.service
  systemctl start orquestrator-vps-patches.service
fi
