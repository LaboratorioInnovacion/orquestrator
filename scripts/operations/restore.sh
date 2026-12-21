#!/bin/sh
set -eu
if [ "$#" -ne 2 ]; then echo 'Uso: restore.sh archivo.sqlite nombre_aislado.sqlite' >&2; exit 2; fi
case "$2" in restore_*.sqlite) ;; *) echo 'Usar restore_NOMBRE.sqlite' >&2; exit 2;; esac
case "$2" in *[!a-zA-Z0-9_.-]*) exit 2;; esac
docker compose exec -T orchestrator sh -eu -c '
  tmp=$(mktemp -d)
  trap "rm -rf \"$tmp\"" EXIT
  cat > "$tmp/source.sqlite"
  node --input-type=module -e '"'"'
    import { DatabaseSync } from "node:sqlite";
    import { copyFile, constants } from "node:fs/promises";
    const [source, destination] = process.argv.slice(1);
    const db = new DatabaseSync(source, { readOnly: true });
    try {
      if (db.prepare("PRAGMA integrity_check").get().integrity_check !== "ok" ||
          !db.prepare("SELECT version FROM schema_migrations").get()) throw new Error("Backup inválido");
    } finally { db.close(); }
    await copyFile(source, destination, constants.COPYFILE_EXCL);
  '"'"' "$tmp/source.sqlite" "/app/data/$1"
' sh "$2" < "$1"
echo 'Copia de restauración creada. Revisar y reconciliar antes de ponerla en servicio.'
