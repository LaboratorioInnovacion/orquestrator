# MVP de Orquestrator en Rust

Este prototipo incluye un daemon local, un panel web incluido en el ejecutable y SQLite. El panel permite vincular Codex mediante OpenCode, elegir el modelo, crear conversaciones, recibir respuestas y cancelar ejecuciones. Una conexión interrumpida puede volver a pedir los eventos por cursor. SQLite recupera el historial y marca como interrumpidas las ejecuciones que estaban activas tras un cierre inesperado.

## Instalar el panel web como aplicación

Con el daemon en ejecución, abrí su panel en Chrome o Edge y elegí **Instalar Orquestrator** desde la barra de direcciones o el menú del navegador. El panel abre en su propia ventana y se conecta al mismo motor, historial y configuración de Codex del panel web. Si el motor está apagado, aparece una pantalla para reintentar.

La instalación requiere un contexto seguro, como `http://127.0.0.1:3300` para la ejecución local o HTTPS para un servidor remoto. Esta entrega puede probarse en local. El daemon escucha solo en loopback y el acceso remoto desde el celular queda pendiente.

## Desarrollo local y por SSH

En modo normal, abrí **Desarrollo** y elegí **Abrir terminal local**. Si indicás una ruta absoluta antes de abrirla, la terminal empieza en esa carpeta del equipo donde corre el daemon. **Git local** muestra rama, estado, cambios sin preparar y cambios preparados. Para otros comandos de Git podés usar la misma terminal.

En **Desarrollo**, indicá la ruta absoluta de un proyecto y pulsá **Abrir carpeta** para navegar por sus archivos locales. Podés editar archivos de texto UTF-8 de hasta 512 KiB y guardar con **Guardar archivo** o **Ctrl+S**. Si se detecta un cambio externo al guardar, el editor conserva tu borrador y te avisa. **Diff del archivo** compara el archivo en disco con el índice de Git. **Diff preparado** muestra los cambios que ya preparaste para el commit.

En **Git local → Preparar archivos**, elegí qué archivos incluir o quitar del índice. En **Revisar commit**, comprobá el diff de todo el índice y escribí el mensaje antes de confirmar. El commit usa la identidad, firma y hooks configurados en Git. Los commits se quedan en el repositorio local hasta que hagas un push por separado. Usá la carpeta raíz del repositorio para estas acciones.

Para trabajar sobre el propio Orquestrator, elegí la raíz de su repositorio en **Desarrollo** y pulsá **Crear copia de trabajo**. Se abre una carpeta nueva desde el último commit, en una rama Git local. Abrí un archivo y usá **Proponer cambio con Codex**. Después de aprobarlo, podés revisar el diff, correr pruebas desde la terminal y hacer un commit en la rama de la copia. El flujo actual admite una propuesta de un solo archivo por vez y la ejecución de pruebas se inicia manualmente.

En **Desarrollo → Cola de mejoras**, registrá una tarea con el repositorio, el objetivo y el criterio de aceptación. Cada tarea abre su propia copia de Git. Podés volver a abrirla, editar archivos y usar **Ver cambios de la copia** para consultar el diff de trabajo. **Ejecutar pruebas** usa el perfil de la tarea. La detección automática busca Cargo en `rust-mvp` o en la raíz, luego un script `test` de npm y, por último, un proyecto Python. En repositorios mixtos podés elegir el perfil al crear la tarea. Ejecutá pruebas solo sobre proyectos de confianza. La salida se actualiza durante la ejecución. Podés cancelarla y dispone de un límite de cinco minutos. La tarea y el resultado se conservan al reiniciar. El botón registra el último intento y su fecha para distinguirlo de cambios posteriores.

Desde una tarea de **Cola de mejoras**, pulsá **Sugerir archivos** para buscar términos del objetivo y del criterio de aceptación entre las rutas y el contenido de la copia local. El panel muestra las coincidencias de cada archivo. Podés usar esas rutas, editarlas o ingresarlas manualmente. Elegí hasta seis rutas en total. Para que Codex pueda crear un archivo, declará su ruta relativa en **Rutas nuevas permitidas**, dentro de una carpeta existente. Pulsá **Generar propuesta**. Codex recibe el objetivo, el criterio de aceptación y esos archivos. SQLite conserva el diff y el estado de la propuesta. Podés revisar cada archivo al recargar, descartar el conjunto o elegir **Aplicar y ejecutar pruebas**. El daemon vuelve a comprobar las revisiones y verifica que las rutas nuevas sigan libres antes de aplicar el parche con Git a la copia. La decisión queda registrada. **Probar en copia temporal** ejecuta la propuesta antes de aprobarla, sobre una copia del commit sin cambios pendientes. El resultado queda ligado a esa propuesta y a ese commit. El botón de pruebas requiere Cargo y un repositorio de confianza. Las propuestas admiten hasta 12 KiB por archivo y 32 KiB en total.

Para delegar el ciclo completo, creá una tarea, autorizá la lectura y la ejecución del perfil de pruebas y pulsá **Ejecutar agente local**. El agente busca archivos versionados, lee y prepara ediciones, corre pruebas en copias temporales del commit y puede corregir la propuesta usando el resultado. La actividad se muestra junto a la tarea y podés detenerla. Al terminar con pruebas aprobadas, revisás el diff y elegís si aplicarlo. La ejecución requiere una copia de tarea limpia, Codex vinculado y las herramientas del perfil. Usa hasta 24 turnos y cuatro pruebas completas por tarea, con un límite de 12 minutos por ejecución. La copia temporal aísla los cambios de Git. El perfil de pruebas ejecuta código con los permisos locales del proceso, por lo que este flujo está destinado a repositorios de confianza.

Si el motor se cierra durante una tarea, abrí la misma tarea después de reiniciar, autorizá la ejecución de pruebas y pulsá **Reanudar agente**. SQLite conserva los pasos terminados, las ediciones y los resultados de prueba. Si una prueba estaba en curso, se repite ese intento en una copia nueva. La rama de la tarea debe seguir limpia y en el mismo commit. Usá **Descartar progreso guardado** para empezar de nuevo.

Los perfiles ejecutan `cargo test --locked`, `npm test`, Python `unittest` o `python -m pytest`. En Windows se usa `python` y en Linux, `python3`. El perfil `unittest` descubre pruebas en `tests/` si existe o en la raíz del proyecto. Las copias temporales del agente contienen lo que está en Git y las ediciones propuestas. Para Node o Python, las herramientas y dependencias que necesiten tus pruebas deben estar disponibles desde esa copia. El motor no ejecuta `npm install` ni `pip install`.




En un chat vinculado a un VPS, pulsá **Abrir terminal SSH** y confirmá la dirección. Se usan OpenSSH y la clave de host guardada. Podés usar una contraseña puntual en conexiones directas y una clave SSH para conexiones directas o por bastión. La terminal permite usar Git y el editor que tengas instalado en el VPS. Tus pulsaciones y su salida quedan en el panel de terminal. El modelo no recibe la transcripción ni el control de ese panel. **Clonar repositorio** y **Buscar parches** siguen disponibles como acciones separadas del chat.

En un chat vinculado, **Abrir proyecto SSH** abre una carpeta absoluta de ese VPS en el editor de **Desarrollo**. Podés navegar carpetas, editar archivos UTF-8 de hasta 64 KiB y consultar sus diffs de Git. El VPS necesita Linux, Python 3 en `/usr/bin/python3` y Git para los diffs. El editor rechaza enlaces y avisa si el archivo cambió antes de guardar. La contraseña opcional se mantiene en memoria mientras ese editor remoto está abierto. Cerralo con **Cerrar proyecto SSH** al terminar. Para preparar archivos o hacer commits en el VPS, usá su terminal SSH.

En un proyecto SSH podés **Buscar archivos** por texto literal y abrir una coincidencia. Para pedir una edición, abrí un archivo guardado, elegí **Proponer cambio con Codex** y describí qué querés cambiar. La búsqueda adicional es opcional y envía a Codex los extractos que coinciden. La lectura del asistente omite archivos ocultos, enlaces y nombres habituales de credenciales. Compará el contenido actual con el propuesto y elegí **Aprobar y aplicar al VPS**. La propuesta caduca a los 15 minutos y el guardado verifica que el archivo siga en la versión revisada. Este flujo cubre un archivo editable de hasta 12 KiB por propuesta.

Las pestañas se mantienen mientras el motor y el proceso sigan abiertos. El búfer de salida es limitado y se conserva en memoria. Cerrá cada terminal cuando termines. Un reinicio del motor o una caída de la conexión SSH puede terminar sus procesos de terminal.

El terminal gráfico usa xterm.js 6.0.0 y su complemento de ajuste de tamaño 0.11.0. Sus licencias MIT se incluyen en el paquete.

## Panel de Codex e imágenes

En el chat web o de escritorio, escribe `/` para ver los comandos. Usa las flechas para navegar, Intro para elegir y Escape para cerrar.

- `/connect` muestra la conexión del motor. En modo Codex, selecciona **Vincular Codex** o **Cambiar cuenta de Codex** y autoriza el código en la página oficial de OpenAI. Abrir el panel no inicia la autorización.
- `/models` abre el catálogo disponible. Crea o abre una conversación y pulsa **Aplicar a esta conversación** para cambiar el modelo de los mensajes nuevos sin modificar el historial ni el modelo predeterminado. Los modelos marcados **Imágenes** declaran compatibilidad con entrada visual.
- `/new` abre el formulario de nueva conversación; `/sessions` enfoca la búsqueda de conversaciones.

El modo del proveedor se configura al iniciar el motor: Codex, OpenAI API o demostración local. `/connect` no cambia de modo. La demo no conecta cuentas. OpenAI API utiliza la configuración del servidor y no ofrece vinculación por código. **Cambiar predeterminado**, en Ajustes, afecta a las conversaciones sin un modelo asignado.


Pegá una captura con **Ctrl+V** en el compositor, soltala allí o usá **Adjuntar imagen**. Podés ampliarla o quitarla antes de enviar. Se aceptan PNG, JPEG y WebP, hasta cuatro imágenes de 4 MiB cada una y 8 MiB en total. Las imágenes enviadas se guardan en el historial local y se envían al modelo como archivos en ese turno. Las respuestas posteriores conservan el contexto textual y no vuelven a transmitir automáticamente las imágenes anteriores. La demo permite probar la interfaz y el historial sin enviar datos al proveedor.

## Windows

Descargá el artefacto **orquestrator-rust-windows-x64** de una ejecución exitosa del workflow **MVP Rust** en la rama `rust-prototype`. Extraé el ZIP completo.

- Doble clic en **Probar-demo.cmd** para usar el panel con un modelo simulado.
- Abre **orquestrator-desktop.exe** para usar Codex desde el escritorio. En el chat usa `/connect` y selecciona **Vincular Codex**. Completa la autorización en el navegador y regresa a la aplicación para elegir el modelo.
- Abre **orquestrator-rust.exe** para usar Codex en el navegador. Mantén `opencode.exe` en la misma carpeta e introduce el **Token del panel** que aparece en la ventana. Usa `/connect` para acceder a **Vincular Codex**.

El ZIP incluye OpenCode 1.19.6. Los datos se guardan en `%LOCALAPPDATA%\orquestrator-rust` y la demo usa una subcarpeta. El daemon escucha solo en loopback en el puerto 3300. Podés elegir otro puerto con `--port`. Mantené la ventana abierta mientras usás el chat. Para un cierre ordenado, presioná Ctrl+C.

## Servidores SSH

En **Servidores → Añadir servidor**, ingresá la dirección, el puerto y el usuario. El nombre es opcional. Pulsá **Detectar clave del host**, compará la huella SHA‑256 con la de la consola de confianza del VPS y elegí **Confirmar huella**. También podés usar **Pegar clave manualmente**. Para un servidor accesible mediante otro VPS, guardá primero el bastión como conexión directa y seleccionalo antes de detectar la clave del servidor interno. **Guardar y probar** guarda el servidor e inicia la prueba. El último resultado queda visible en la lista. En Desktop podés abrir **Servidores SSH** desde la paleta con **Ctrl+P**.

Si tu VPS usa contraseña, completá **Contraseña SSH opcional** y pulsá **Guardar y probar**. Para un servidor ya guardado, ingresala y pulsá **Probar otra vez**. El campo se limpia al enviar la prueba y la contraseña no se guarda. El modo con contraseña requiere una conexión directa y un cliente OpenSSH compatible con `SSH_ASKPASS_REQUIRE=force`. El servidor debe permitir autenticación SSH por contraseña. Con el campo vacío, el cliente busca claves locales y las que ofrece `ssh-agent`.

La detección usa OpenSSH del sistema para leer la clave candidata en una conexión temporal. La clave se incorpora al registro cuando guardás. La prueba usa las identidades de `ssh-agent` o de la carpeta SSH local y verifica las claves del destino y del bastión. En Windows activá la característica opcional **Cliente OpenSSH** si la app indica que falta. La demo simula la detección y el resultado de la prueba.


### Vincular un chat a un servidor

En **Servidores → Abrir chat con este servidor**, iniciá una conversación con un VPS del inventario. El destino SSH queda visible en el encabezado del chat. Podés pulsar **Buscar parches** o escribir `/parches` o «Revisá si hay parches de seguridad pendientes». Revisá el destino en el diálogo y pulsá **Consultar Ubuntu**. El informe queda en esa conversación y podés pedirle al modelo que te ayude a interpretarlo después.

La consulta usa el mismo acceso SSH de solo lectura que la ficha del servidor. Si la conexión cambia antes de confirmar, la app pide revisarla de nuevo. El vínculo se quita al borrar el servidor y los informes previos siguen en el historial. La acción funciona con el motor local aunque Codex todavía no esté vinculado.

### Clonar un repositorio en el VPS

En un chat vinculado, entrá en **Clonar repositorio** o escribí «Cloná https://github.com/organizacion/proyecto en la rama main». En ese segundo caso, Codex puede sugerir la rama y la carpeta. Confirmá los datos en el diálogo para ejecutar la acción. El VPS debe tener Git y Python 3 en `/usr/bin`. Los repositorios privados requieren credenciales HTTPS de Git configuradas para el usuario SSH del VPS. El vínculo de GitHub del equipo donde abrís la app y la contraseña SSH no sirven como credenciales de Git.

Solo se aceptan repositorios HTTPS de GitHub. El destino es una carpeta nueva en `~/orquestrator-repos/`. El clonado no sobrescribe carpetas, ejecuta código del repositorio ni baja los submódulos. El resultado queda en el chat. En modo demo se registra una simulación.

### Buscar parches de Ubuntu por SSH

Seleccioná un VPS en **Servidores → Buscar parches → Consultar Ubuntu**. Para una conexión directa podés escribir la contraseña solo para la consulta. La app usa Python 3 y `python3-apt` en el VPS para leer el estado instalado y los índices de seguridad que APT ya tiene. La consulta prescinde de sudo y no refresca los repositorios ni instala paquetes.

El panel distingue la versión instalada, la versión del repositorio de seguridad y la candidata de APT cuando difieren. Muestra la fecha del índice de seguridad más antiguo y avisa si tiene más de 72 h. Ese dato describe los archivos locales, por lo que una consulta reciente puede usar información de repositorios antigua. Un VPS sin índices de seguridad disponibles devuelve un error explícito.

El último informe se conserva en SQLite por servidor. **Abrir informe en el chat** prepara un borrador que podés revisar antes de enviarlo al modelo. La demo permite probar los pasos sin conectarse a un VPS. La programación diaria y la aplicación de parches quedan para entregas posteriores.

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

## Memoria y perfil de proyecto

En un proyecto, abrí **Memoria del proyecto → Nueva observación**. Cargá un hecho, decisión, incidencia, preferencia o traspaso. **Previsualizar** muestra el resultado de la redacción de credenciales de formatos comunes antes de guardar. Podés buscar por título, contenido o etiqueta y abrir un resultado para editarlo o eliminarlo. La búsqueda devuelve extractos del proyecto seleccionado.

En web y Desktop, abrí **Resumen de la conversación** desde un chat, elegí el proyecto y escribí las decisiones o próximos pasos que quieras guardar. Revisá la vista previa redactada antes de guardarlo. En **Memoria del proyecto** podés encontrarlo como traspaso y usar **Abrir conversación de origen** para volver al chat. Desde el chat podés editarlo, cambiarlo de proyecto o eliminarlo. Cada conversación tiene un resumen y su historial permanece en el chat.

Las tareas pueden recuperar observaciones relevantes del mismo proyecto. En el detalle del intento figura el nombre y la versión del perfil, junto con la cantidad de observaciones consultadas. El historial del intento conserva el contexto que se usó. Cuando elegís Codex, las observaciones recuperadas forman parte del contexto enviado al modelo.

El perfil incluido es `lector-proyecto` 1.0.0 y admite hasta cuatro observaciones por ejecución. Para probar un perfil propio, copiá [el TOML de referencia](profiles/lector-proyecto.toml), cambiá la versión y arrancá el daemon con `--profile RUTA`. También podés configurar `ORQUESTOR_PROFILE`. `memory.read = false` desactiva la recuperación automática para las ejecuciones nuevas. Cada intento conserva su propia política registrada.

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
- El motor de proyectos admite planes manuales o propuestos por el modelo, ejecución por dependencias y revisión humana de entregas. La TUI de chat y el escritorio Tauri ya usan la base SQLite del daemon. La memoria de observaciones y el perfil de lectura siguen el [SDD de Rust](../docs/SDD-RUST.md).
- El flujo de Codex requiere que OpenCode llegue a `auth.openai.com` y `chatgpt.com`, y que autorices la cuenta desde el navegador. El entorno Cloud de prueba bloquea esos dominios. Las pruebas de autorización usan un proveedor simulado sin credenciales reales.

## TUI y escritorio

El mismo ZIP incorpora `orquestrator-tui` y `orquestrator-desktop`. El escritorio usa Tauri y el terminal usa Ratatui. Ambos reutilizan la API local, el token y el historial del daemon. Conservá juntos los ejecutables del ZIP. En Windows, los accesos **Probar-TUI.cmd** y **Probar-Desktop.cmd** abren la demo sin cuenta. La interfaz normal usa el puerto 3300; las otras interfaces en demo, el 3301. Las interfaces se adjuntan al daemon que ya levantaste en el mismo puerto y modo. Si una interfaz inicia su propio daemon, lo cierra al salir; para mantener varias interfaces abiertas de forma independiente, iniciá el daemon desde su ejecutable.

El escritorio presenta la lista de sesiones, la conversación y el compositor, con una paleta de comandos que se abre con **Ctrl+P**. La TUI abre con un compositor centrado y muestra un panel de contexto en terminales anchas. Ambas comparten acciones de sesión y modelo. En la TUI tenés **Ctrl+N** para sesión nueva, **Ctrl+O** para sesiones, **Ctrl+T** para modelos y **Esc** para cancelar la ejecución activa. Desde la paleta podés vincular Codex y abrir la página de autorización en el navegador.

Con la misma conversación abierta en dos interfaces conectadas al mismo daemon, los mensajes nuevos aparecen en ambas y se puede seguir la respuesta en curso. La web y el escritorio recuerdan la última conversación abierta en cada cliente. Si se corta la consulta mientras esperás la autorización de Codex, la interfaz vuelve a intentarla. Si la autorización falla o vence, podés solicitar otro código.

Se tomó como referencia la [pantalla inicial, el tema de la TUI y la distribución de escritorio de OpenCode 1.19.6](https://github.com/anomalyco/opencode/tree/v1.19.6/packages). La identidad visual dice Orquestrator. Las vistas de proyectos y planes están disponibles en el escritorio y en el panel web.

En Linux instalá WebKitGTK 4.1 para ejecutar el escritorio. Para compilarlo necesitás los paquetes de desarrollo de GTK y WebKitGTK que aparecen en el workflow. La TUI y el panel web pueden usarse por separado.

### Actualizar Orquestrator Desktop

En Windows x64, instalá una vez el instalador oficial desde **Releases** del repositorio. Las compilaciones oficiales incorporan la clave pública de firma y consultan el manifiesto de GitHub Releases. Abrí **Buscar actualización** y pulsá **Instalar** si hay una versión nueva. La app comprueba la firma y la versión del instalador antes de ejecutarlo. Los chats y la vinculación de Codex se conservan en la carpeta de datos del usuario.

En Linux x64, descargá la **AppImage** oficial de **Releases** cuando figure entre los archivos de la versión. Dale permiso de ejecución con `chmod +x orquestrator-linux-x64.AppImage` y abrila desde una carpeta donde tu usuario pueda escribir. A partir de esa instalación, **Buscar actualización → Instalar** usa el manifiesto de Linux y reemplaza la AppImage después de verificar su firma. El ZIP portátil se actualiza descargando el paquete nuevo.

Si configuraste un servidor de tu red local, se mantiene como canal preferido. Para quitarlo, abrí **Configurar servidor → Restaurar canal predeterminado**. Las compilaciones de prueba del ZIP de CI ofrecen la opción LAN.

#### Publicar instaladores oficiales

Un administrador del repositorio configura la variable de Actions `ORQUESTRATOR_UPDATE_PUBLIC_KEY` con la clave pública de Tauri y el secreto `TAURI_SIGNING_PRIVATE_KEY` con la clave privada. Si la clave tiene contraseña, configura también `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` como secreto. Conservá la misma clave de firma entre versiones y guardá una copia segura de la clave privada.

En cada lanzamiento, actualizá la versión en `desktop/tauri.conf.json`, `desktop/Cargo.toml` y `desktop/Cargo.lock`. Publicá una etiqueta `desktop-v<versión>` sobre un commit de `rust-prototype`. El workflow **Instaladores de Orquestrator** genera el instalador NSIS y la AppImage x64 firmados, prueba que la AppImage arranca y publica ambos paquetes con sus manifiestos en GitHub Releases. Al verificar cambios del flujo en la rama, el workflow usa una clave temporal de prueba.

#### Actualización del escritorio por LAN

Cuando configurás un servidor local, **Buscar actualización** consulta ese manifiesto y ofrece **Instalar** si existe una versión más reciente. Desde ese diálogo, **Configurar servidor** permite ingresar la URL del manifiesto y la clave pública. La app los guarda en `desktop-update.json` dentro de la carpeta de datos. Ejemplo para Windows, en `%LOCALAPPDATA%\orquestrator-rust`:

```json
{
  "endpoint": "http://192.168.1.20:8400/latest.json",
  "public_key": "PEGAR_CLAVE_PUBLICA_DEL_FIRMANTE"
}
```

Usá una dirección IPv4 privada, IPv6 ULA o loopback. El instalador se descarga del mismo origen que el manifiesto; el cliente rechaza redirecciones y exige una firma válida que incluya la versión. La clave privada permanece con el firmante y nunca se coloca en el cliente o el servidor HTTP.

Para publicar una actualización para Windows, prepará `desktop/package-sidecars` con `orquestrator-rust.exe`, `orquestrator-tui.exe`, `opencode.exe` y `OPENCODE-LICENSE.txt`. Aumentá la versión del escritorio, configurá la clave de firma de Tauri y compilá el instalador desde `rust-mvp/desktop`:

```powershell
cargo tauri build --config tauri.lan-windows.conf.json
```

Serví en la LAN el instalador NSIS firmado y el manifiesto estático de Tauri con la versión y la firma del archivo. Para Linux, iniciá desde una AppImage y serví el paquete firmado con su manifiesto y la clave pública configurada para tu red. [Formato, firma y publicación de actualizaciones en Tauri](https://v2.tauri.app/plugin/updater/)


## Ejecutar en un VPS Linux x86_64

Extraé `orquestrator-server-linux-x64.tar.gz` de la versión publicada en una carpeta de tu usuario y ejecutá `./orquestrator-servidor`. Incluye el daemon y OpenCode, sin dependencias de escritorio. Instalá Git y las herramientas de pruebas de los proyectos que vayas a usar. El servicio escucha en **127.0.0.1:3300**. Abrí un túnel SSH desde tu equipo con `ssh -N -L 3300:127.0.0.1:3300 usuario@servidor`, entrá en `http://127.0.0.1:3300/desktop` y usá el token que imprimió el daemon.

En **Conexión con Codex**, vinculá la cuenta principal y luego **Vincular cuenta de reserva**. Autorizá cada código en la cuenta correspondiente. El servidor mantiene los perfiles de OpenCode por separado. Si Codex informa explícitamente que la principal agotó su cuota, Orquestrator reintenta la operación con la reserva cuando tiene el mismo modelo. Reconsulta la principal después de 15 minutos. Si ambas agotan su cuota, la operación termina con ese estado y el chat conserva su historial.

Para trabajar sobre Orquestrator, abrí un chat local en el VPS y pulsá **Mejoras del chat**. Indicá el checkout de Orquestrator, el objetivo y el criterio de aceptación. Al autorizar el agente local, este puede investigar, editar y probar una propuesta en una copia temporal. Volvé al chat para seguir conversando o abrí las tareas del mismo chat más tarde. Revisá la propuesta y aplicala a la copia de la tarea cuando esté lista.


El servidor inicia con dos perfiles de Codex. Pasá `--codex-accounts 3` al lanzador para habilitar tres, o elegí entre uno y ocho. Los perfiles conservan sus vinculaciones por separado y las reservas compatibles se prueban en orden tras un error de cuota. Desde el Dashboard vinculá cada cuenta por su propio código.

Para usar OpenAI por API, arrancá directamente `./orquestrator-rust --no-browser --openai-api-key-file RUTA` sin el lanzador de cuentas Device Code. Guardá la clave en un archivo privado de una línea, fuera del repositorio. El modo API usa un perfil de OpenCode separado y la facturación de OpenAI API. La selección de modelo se hace desde el mismo panel.


### Usuario y contraseña en el panel web

Para configurar el primer usuario del panel, iniciá el servidor con `--web-setup`. Abrí `/desktop` por HTTPS o desde localhost y completá el formulario con el valor de `web-setup-code` de la carpeta de datos. El código se reemplaza al reiniciar antes de configurar la cuenta y se consume al crearla. La contraseña se guarda como hash Argon2id. Las sesiones web usan una cookie HttpOnly y expiran a las ocho horas o al reiniciar. Las integraciones de escritorio y API conservan su autenticación por token.
