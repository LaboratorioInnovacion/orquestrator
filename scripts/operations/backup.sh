#!/bin/sh
set -eu
if [ "$#" -ne 1 ]; then echo 'Uso: backup.sh archivo.sqlite' >&2; exit 2; fi
umask 077
temp=$(mktemp "$1.XXXXXX")
trap 'rm -f "$temp"' EXIT
docker compose exec -T orchestrator sh -eu -c '
  tmp=$(mktemp -d)
  trap "rm -rf \"$tmp\"" EXIT
  node --input-type=module -e '"'"'
    import { DatabaseSync, backup } from "node:sqlite";
    const source = new DatabaseSync(process.env.SQLITE_PATH, { readOnly: true });
    try { await backup(source, process.argv[1]); } finally { source.close(); }
  '"'"' "$tmp/backup.sqlite"
  cat "$tmp/backup.sqlite"
' > "$temp"
# Publish only after a successful backup. A hard link refuses an existing name.
ln "$temp" "$1"
