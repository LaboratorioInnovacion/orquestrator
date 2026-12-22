# MVP de Orquestrator en Rust

Este prototipo incluye un daemon local, un panel web incluido en el ejecutable y SQLite. El panel permite vincular Codex mediante OpenCode, elegir el modelo, crear conversaciones, recibir respuestas y cancelar ejecuciones. Una conexión interrumpida puede volver a pedir los eventos por cursor. SQLite recupera el historial y marca como interrumpidas las ejecuciones que estaban activas tras un cierre inesperado.

## Windows

Descargá el artefacto **orquestrator-rust-windows-x64** de una ejecución exitosa del workflow **MVP Rust** en la rama `rust-prototype`. Extraé el ZIP completo.

- Doble clic en **Probar-demo.cmd** para usar el panel con un modelo simulado.
- Doble clic en **orquestrator-rust.exe** para usar Codex. Dejá `opencode.exe` en la misma carpeta. En el navegador, ingresá el **Token del panel** que se imprime en la ventana. En **Conexión con Codex**, pulsá **Vincular Codex**, ingresá el código en la página oficial de OpenAI y elegí el modelo al volver.

El ZIP incluye OpenCode 1.19.6. Los datos se guardan en `%LOCALAPPDATA%\orquestrator-rust` y la demo usa una subcarpeta. El daemon escucha solo en loopback en el puerto 3300. Podés elegir otro puerto con `--port`. Mantené la ventana abierta mientras usás el chat. Para un cierre ordenado, presioná Ctrl+C.

## Generar un plan desde un objetivo

1. Abrí **Proyectos → Nuevo proyecto**, escribí el nombre y el objetivo, y pulsá **Generar borrador**.
2. El coordinador propone tareas, perfiles y dependencias. La demo usa un plan simulado. En modo Codex, el coordinador utiliza el modelo que elegiste en **Chat**.
3. Revisá la propuesta y editá las tareas si hace falta. Podés volver a abrirla desde **Borradores**. El daemon rechaza propuestas con claves duplicadas, dependencias desconocidas o ciclos.
4. Pulsá **Guardar plan**. Se crea un proyecto pausado. Elegí **Activar plan** cuando quieras iniciar las tareas.

El borrador queda en SQLite. Si se cancela o el modelo devuelve un plan inválido, el panel conserva el estado y permite solicitar otro intento.

## Ejecutar un plan de ejemplo

1. Abrí **Proyectos → Nuevo proyecto → Cargar ejemplo** y guardá el plan.
2. Pulsá **Activar plan**. Las tareas de inventario y criterios pueden avanzar al mismo tiempo.
3. Revisá las dos entregas. Si pedís una corrección, el próximo intento recibe la nota y la entrega anterior. **Aprobar entrega** habilita las tareas que dependen de ese resultado.
4. Revisá el informe final. El plan, los intentos y las revisiones quedan guardados para consultarlos al reabrir el panel.

También podés definir hasta 20 tareas propias con sus dependencias. El daemon valida el grafo, inicia hasta cuatro ejecuciones simultáneas compartidas con el chat y admite hasta tres intentos por tarea. Pausar el plan detiene el inicio de tareas nuevas. Una tarea fallida, interrumpida o cancelada puede reintentarse desde el panel. En modo real, las tareas usan el modelo elegido en Chat para generar entregas de texto.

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
- El motor de proyectos admite planes manuales o propuestos por el modelo, ejecución por dependencias y revisión humana de entregas. El mantenimiento de VPS, Engram, la TUI y Tauri quedan para fases posteriores. El prototipo usa su propia base SQLite.
- El flujo de Codex requiere que OpenCode llegue a `auth.openai.com` y `chatgpt.com`, y que autorices la cuenta desde el navegador. El entorno Cloud de prueba bloquea esos dominios. Las pruebas de autorización usan un proveedor simulado sin credenciales reales.
