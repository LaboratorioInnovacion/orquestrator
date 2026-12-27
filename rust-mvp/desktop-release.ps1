param([switch]$TestSigning)

$ErrorActionPreference = 'Stop'
$cli = Join-Path $env:RUNNER_TEMP 'tauri-cli/node_modules/.bin/tauri.cmd'
$version = (Get-Content desktop/tauri.conf.json -Raw | ConvertFrom-Json).version
$tag = "desktop-v$version"
if (!$TestSigning -and ($env:GITHUB_REF_TYPE -ne 'tag' -or $env:GITHUB_REF_NAME -cne $tag)) {
    throw "La publicación requiere la etiqueta $tag, de acuerdo con tauri.conf.json."
}

if ($TestSigning) {
    $testKey = Join-Path $env:RUNNER_TEMP 'desktop-test.key'
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = [guid]::NewGuid().ToString('N')
    & $cli signer generate --ci --password $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD --write-keys $testKey
    if ($LASTEXITCODE -ne 0) { throw 'No se pudo crear la clave de prueba.' }
    $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content $testKey -Raw).Trim()
    $env:ORQUESTRATOR_UPDATE_PUBLIC_KEY = (Get-Content "$testKey.pub" -Raw).Trim()
}

if ([string]::IsNullOrWhiteSpace($env:ORQUESTRATOR_UPDATE_PUBLIC_KEY) -or
    [string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY)) {
    throw 'Configurá la variable ORQUESTRATOR_UPDATE_PUBLIC_KEY y el secreto TAURI_SIGNING_PRIVATE_KEY antes de publicar.'
}

$env:CARGO_TARGET_DIR = (Resolve-Path 'target').Path
Push-Location desktop
try {
    $config = Get-Content tauri.lan-windows.conf.json -Raw | ConvertFrom-Json -AsHashtable
    $config.plugins = @{ updater = @{ pubkey = $env:ORQUESTRATOR_UPDATE_PUBLIC_KEY.Trim() } }
    $config | ConvertTo-Json -Depth 8 | Set-Content tauri.release-build.json -Encoding utf8
    & $cli build --ci --config tauri.release-build.json -- --locked
    if ($LASTEXITCODE -ne 0) { throw 'Falló la compilación del instalador firmado.' }
} finally {
    Remove-Item tauri.release-build.json -ErrorAction SilentlyContinue
    Pop-Location
}

$installers = @(Get-ChildItem target/release/bundle/nsis -Filter '*-setup.exe')
if ($installers.Count -ne 1) { throw 'Se esperaba un instalador NSIS.' }
$installer = $installers[0]
$signature = (Get-Content "$($installer.FullName).sig" -Raw).Trim()
$trustedComment = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($signature))
if (!$trustedComment.Contains("`tversion:$version")) {
    throw 'La firma de Tauri no incluye la versión esperada.'
}

$filename = 'orquestrator-windows-x64-setup.exe'
New-Item -ItemType Directory desktop-release -Force | Out-Null
Copy-Item $installer.FullName "desktop-release/$filename"
@{
    version = $version
    platforms = @{
        'windows-x86_64' = @{
            signature = $signature
            url = "https://github.com/LaboratorioInnovacion/orquestrator/releases/download/$tag/$filename"
        }
    }
} | ConvertTo-Json -Depth 5 | Set-Content desktop-release/orquestrator-windows-x64.json -Encoding utf8
