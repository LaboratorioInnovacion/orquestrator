#!/usr/bin/env bash
set -euo pipefail

cli="$RUNNER_TEMP/tauri-cli/node_modules/.bin/tauri"
version=$(python3 -c 'import json; print(json.load(open("desktop/tauri.conf.json"))["version"])')
tag="desktop-v$version"
if [[ ${1:-} == --test-signing ]]; then
    key=$(mktemp -d "$RUNNER_TEMP/orq-signing.XXXXXX")/desktop.key
    export TAURI_SIGNING_PRIVATE_KEY_PASSWORD
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD=$(openssl rand -hex 24)
    "$cli" signer generate --ci --password "$TAURI_SIGNING_PRIVATE_KEY_PASSWORD" --write-keys "$key"
    export TAURI_SIGNING_PRIVATE_KEY
    TAURI_SIGNING_PRIVATE_KEY=$(cat "$key")
    export ORQUESTRATOR_UPDATE_PUBLIC_KEY
    ORQUESTRATOR_UPDATE_PUBLIC_KEY=$(cat "$key.pub")
elif [[ ${GITHUB_REF_TYPE:-} != tag || ${GITHUB_REF_NAME:-} != "$tag" ]]; then
    echo "La publicación requiere la etiqueta $tag." >&2
    exit 1
fi

: "${ORQUESTRATOR_UPDATE_PUBLIC_KEY:?Falta la clave pública de actualización}"
: "${TAURI_SIGNING_PRIVATE_KEY:?Falta la clave de firma}"
export CARGO_TARGET_DIR APPIMAGE_EXTRACT_AND_RUN=1
CARGO_TARGET_DIR=$(realpath target)
config=$(mktemp --suffix=.json "$RUNNER_TEMP/orq-tauri.XXXXXX")
trap 'rm -f "$config"' EXIT
python3 - "$config" <<'PY'
import json
import os
import sys
from pathlib import Path

config = json.loads(Path("desktop/tauri.release-linux.conf.json").read_text())
config["plugins"] = {"updater": {"pubkey": os.environ["ORQUESTRATOR_UPDATE_PUBLIC_KEY"].strip()}}
Path(sys.argv[1]).write_text(json.dumps(config))
PY
(
    cd desktop
    "$cli" build --ci --config "$config" -- --locked
)
python3 - "$version" "$tag" <<'PY'
import base64
import json
import shutil
import sys
from pathlib import Path

version, tag = sys.argv[1:]
packages = list(Path("target/release/bundle/appimage").glob("*.AppImage"))
if len(packages) != 1:
    raise SystemExit("Se esperaba una AppImage.")
package = packages[0]
signature = package.with_suffix(".AppImage.sig").read_text().strip()
trusted_comment = base64.b64decode(signature, validate=True).decode().splitlines()[2]
if not trusted_comment.startswith("trusted comment: ") or f"version:{version}" not in trusted_comment.split("\t"):
    raise SystemExit("La firma no incluye la versión esperada.")

output = Path("desktop-release-linux")
output.mkdir(exist_ok=True)
filename = "orquestrator-linux-x64.AppImage"
shutil.copy2(package, output / filename)
manifest = {
    "version": version,
    "platforms": {
        "linux-x86_64": {
            "signature": signature,
            "url": f"https://github.com/LaboratorioInnovacion/orquestrator/releases/download/{tag}/{filename}",
        }
    },
}
(output / "orquestrator-linux-x64.json").write_text(json.dumps(manifest) + "\n")
PY
