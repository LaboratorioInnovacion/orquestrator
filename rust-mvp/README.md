# MVP de Orquestrator en Rust

Este prototipo incluye un daemon local, un panel web incluido en el ejecutable y SQLite. El panel permite vincular Codex mediante OpenCode, elegir el modelo, crear conversaciones, recibir respuestas y cancelar ejecuciones. Una conexión interrumpida puede volver a pedir los eventos por cursor. SQLite recupera el historial y marca como interrumpidas las ejecuciones que estaban activas tras un cierre inesperado.

## Windows

Descargá el artefacto **orquestrator-rust-windows-x64** de una ejecución exitosa del workflow **MVP Rust** en la rama `rust-prototype`. Extraé el ZIP completo.

- Doble clic en **Probar-demo.cmd** para usar el panel con un modelo simulado.
- Doble clic en **orquestrator-rust.exe** para usar Codex. Dejá `opencode.exe` en la misma carpeta. En el navegador, ingresá el **Token del panel** que se imprime en la ventana. En **Conexión con Codex**, pulsá **Vincular Codex**, ingresá el código en la página oficial de OpenAI y elegí el modelo al volver.

El ZIP incluye OpenCode 1.19.6. Los datos se guardan en `%LOCALAPPDATA%\orquestrator-rust` y la demo usa una subcarpeta. El daemon escucha solo en loopback en el puerto 3300. Podés elegir otro puerto con `--port`. Mantené la ventana abierta mientras usás el chat. Para un cierre ordenado, presioná Ctrl+C.

## Linux y desarrollo

El artefacto **orquestrator-rust-linux-x64** incluye `orquestrator-rust` y `opencode`. Marcá ambos como ejecutables si el programa de extracción no conserva los permisos. Desde el repositorio también podés compilar con Rust estable.

```sh
cargo test --locked --manifest-path rust-mvp/Cargo.toml
cargo run --locked --manifest-path rust-mvp/Cargo.toml -- --demo
```

Con un servidor privado OpenCode 1.19.6 en la misma máquina, podés usar `--opencode-url http://127.0.0.1:4096`. Definí `OPENCODE_SERVER_PASSWORD` si ese servidor usa autenticación. Para que el daemon inicie y cierre el proceso de OpenCode, usá `--opencode-bin RUTA` o colocá ambos ejecutables juntos.

En Linux los datos se guardan bajo `XDG_DATA_HOME` o `~/.local/share/orquestrator-rust`. `--data` permite indicar una carpeta distinta. `--no-browser` evita abrir automáticamente el navegador.

## Alcance de esta rama

- La demo prueba chat, streaming, cancelación y reapertura.
- OpenCode maneja la credencial de Codex. El daemon crea una sesión temporal con herramientas nativas denegadas, y guarda mensajes y eventos por conversación. Los modelos provienen del catálogo que expone OpenCode.
- Las ejecuciones tienen un tiempo máximo y nunca se reenvían automáticamente después de una interrupción. El daemon cierra el OpenCode que inició durante un apagado ordenado. Un servidor OpenCode externo conserva su propio ciclo de vida.
- El motor de agentes, el mantenimiento de VPS, Engram, la TUI y Tauri quedan para fases posteriores de la migración. El prototipo usa su propia base SQLite y todavía no importa los datos de TypeScript.
- El flujo de Codex requiere que OpenCode llegue a `auth.openai.com` y `chatgpt.com`, y que autorices la cuenta desde el navegador. El entorno Cloud de prueba bloquea esos dominios. Las pruebas de autorización usan un proveedor simulado sin credenciales reales.
