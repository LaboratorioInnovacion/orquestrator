# Usar la suscripción de Codex mediante OpenCode

El SDK se conecta al servidor de OpenCode. La cuenta de OpenAI se vincula en OpenCode con su flujo oficial, y el uso queda sujeto al plan de ChatGPT y a los modelos que OpenCode muestra para esa cuenta. El token de sesión queda en el almacenamiento de OpenCode.

## Vincular y elegir un modelo desde el panel

1. Ingresá al panel con el token del propietario y abrí **Chat**.
2. Pulsá **Vincular Codex**. El panel muestra un código y el botón **Abrir OpenAI**. Ingresá el código en la página oficial con tu cuenta de ChatGPT.
3. Volvé al panel, elegí un **Modelo para el chat** y pulsá **Usar modelo**. Si el catálogo tarda en aparecer, usá **Actualizar modelos**.
4. Creá un chat y enviá un mensaje. La primera respuesta confirma el acceso al modelo elegido.

OpenCode necesita conectividad a `auth.openai.com` para vincular y a `chatgpt.com` para inferencia con la suscripción. Si OpenAI pide habilitar la autorización por dispositivo, activala desde la configuración de seguridad de tu cuenta. El código se muestra en el panel durante la solicitud y las credenciales quedan en OpenCode. La selección se guarda en SQLite y se usa para los próximos mensajes del chat. El modelo de las tareas de proyectos sigue configurándose con `MODEL_NAME`.

## Windows sin Docker

Instalá Node.js 24.16 o superior de la rama 24. Abrí PowerShell en la raíz del repositorio y ejecutá:

```powershell
npm.cmd ci
npm.cmd install -g opencode-ai@1.19.6
$env:ORCHESTRATOR_TOKEN = [guid]::NewGuid().ToString('N')
$env:OPENCODE_SERVER_PASSWORD = [guid]::NewGuid().ToString('N')
$env:MODEL_PROVIDER = 'opencode'
$env:MODEL_NAME = ''
$env:OPENCODE_BASE_URL = 'http://127.0.0.1:4096'
Start-Process powershell.exe -ArgumentList '-NoExit', '-Command', 'opencode.cmd --pure serve --hostname 127.0.0.1 --port 4096'
$env:ORCHESTRATOR_TOKEN
npm.cmd start
```

Abrí **http://127.0.0.1:3000** con el token impreso en PowerShell y seguí el flujo web. Usá una instancia dedicada de OpenCode y mantené su puerto en loopback.

## VPS con Docker Compose

En `.env`, configurá `ORCHESTRATOR_TOKEN` y un `OPENCODE_SERVER_PASSWORD` distinto. Son valores locales, independientes de tu cuenta de ChatGPT. Podés dejar `MODEL_NAME` vacío para elegir el modelo del chat desde el panel.

```sh
docker compose -f compose.yaml -f deploy/opencode/compose.opencode.yaml up -d --build --wait
```

El complemento ejecuta OpenCode 1.19.6 con su propio volumen y publica el panel en el loopback del VPS. Podés combinarlo con los complementos de la [guía de mantenimiento](VPS.md).

## Historial del chat

Podés crear varias conversaciones y volver a abrirlas desde la lista. El historial se guarda en SQLite y, si Engram está activo, las conversaciones con respuesta se guardan como recuerdos aislados por chat. El contexto que se envía al modelo tiene un límite de tamaño. La sesión de autenticación sigue en OpenCode. El chat permite consultar al modelo. Las acciones de VPS se gestionan desde **Proyectos y VPS**.

## Vincular por navegador en un equipo con OpenCode instalado

Usá una instalación de OpenCode 1.19.6 y la misma cuenta del sistema para vincular y servir. El selector de OpenCode muestra los métodos compatibles con la versión instalada.

```sh
opencode --pure auth login --provider openai
opencode --pure models openai
opencode --pure serve --hostname 127.0.0.1 --port 4096
```

Si el servidor está en un VPS sin navegador, el flujo de código de dispositivo permite completar la autorización en tu equipo. Los nombres de los métodos pueden variar entre versiones. El selector normal de `opencode auth login --provider openai` muestra los disponibles.

Para ejecutar el orquestador con ese servidor, configurá `MODEL_PROVIDER=opencode` y `OPENCODE_BASE_URL=http://127.0.0.1:4096` en el proceso del orquestador. Si protegiste OpenCode con `OPENCODE_SERVER_PASSWORD`, usá el mismo valor para el SDK. De preferencia, usá una instancia dedicada de OpenCode, un directorio vacío y permisos nativos denegados. La integración exige que el servidor confirme la denegación en cada sesión. Fuera de loopback, usá HTTPS y autenticación.

## Verificar la conexión

Con el servidor local ya vinculado, ejecutá el chequeo de inferencia desde la raíz del repositorio.

```sh
MODEL_PROVIDER=opencode MODEL_NAME=ID_SIN_PREFIJO \
  OPENCODE_BASE_URL=http://127.0.0.1:4096 npm run test:model
```

La prueba crea un proyecto temporal e intenta guardar un archivo usando una herramienta del orquestador. Consume capacidad de la suscripción desde el servidor configurado. Con el complemento de Compose, el puerto de OpenCode queda dentro de los contenedores y podés probar creando un objetivo corto desde el panel.

El orquestador conserva en SQLite y Engram el historial que ya administra. OpenCode recibe el contexto necesario en una sesión temporal por llamada. El SDK no ofrece un tope estricto de salida por llamada. El orquestador solicita una respuesta acotada y revisa el uso reportado antes de ejecutar más pasos. La disponibilidad, los cupos y la elegibilidad de los métodos de acceso los controla el proveedor.

Fuentes oficiales de OpenCode para [autenticación](https://opencode.ai/docs/cli/providers), [proveedores](https://opencode.ai/docs/providers/) y [SDK](https://opencode.ai/docs/sdk/).
