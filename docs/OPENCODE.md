# Usar la suscripción de Codex mediante OpenCode

El SDK se conecta al servidor de OpenCode. La cuenta de OpenAI se vincula en OpenCode con su flujo oficial, y el uso queda sujeto al plan de ChatGPT y a los modelos que OpenCode muestra para esa cuenta. El token de sesión queda en el almacenamiento de OpenCode.

## VPS con Docker Compose

En `.env`, configurá `ORCHESTRATOR_TOKEN` y un `OPENCODE_SERVER_PASSWORD` distinto. Este último protege la comunicación local entre el SDK y OpenCode. Es un valor que generás para tu servidor, independiente de tu cuenta de ChatGPT.

Iniciá primero OpenCode y vinculá tu cuenta por código de dispositivo.

```sh
docker compose -f compose.yaml -f deploy/opencode/compose.opencode.yaml up -d --build opencode
docker compose -f compose.yaml -f deploy/opencode/compose.opencode.yaml exec opencode \
  opencode --pure auth login --provider openai --method 'Codex device code (legacy)'
```

Abrí en tu navegador la dirección que muestra OpenCode. Completá la vinculación allí. Para ver los modelos habilitados en tu cuenta, ejecutá

```sh
docker compose -f compose.yaml -f deploy/opencode/compose.opencode.yaml exec opencode \
  opencode --pure models openai
```

Establecé `MODEL_NAME` en `.env` con el ID elegido, quitando el prefijo `openai/`. Reiniciá OpenCode para que su servidor lea la credencial actualizada y levantá el conjunto.

```sh
docker compose -f compose.yaml -f deploy/opencode/compose.opencode.yaml restart opencode
docker compose -f compose.yaml -f deploy/opencode/compose.opencode.yaml up -d --build
```

El complemento ejecuta OpenCode 1.19.6 con su propio volumen. Solo publica el puerto del panel en el loopback del VPS. Podés combinarlo con los complementos de VPS descritos en [la guía de mantenimiento](VPS.md).

## Abrir el chat web

Abrí el panel e ingresá el token del propietario. Elegí **Chat**, poné nombre a una conversación y enviá un mensaje. La cabecera muestra el modelo configurado. La primera respuesta confirma que la cuenta y el modelo funcionan.

Podés crear varias conversaciones y volver a abrirlas desde la lista. El historial se guarda en SQLite y, si Engram está activo, las conversaciones con respuesta se guardan como recuerdos aislados por chat. El contexto que se envía al modelo tiene un límite de tamaño. La sesión de autenticación sigue en OpenCode. El chat permite consultar al modelo. Las acciones de VPS se gestionan desde **Proyectos y VPS**.

## Vincular por navegador en un equipo con OpenCode instalado

Usá una instalación de OpenCode 1.19.6 y la misma cuenta del sistema para vincular y servir. Elegí el método **Codex browser (legacy)** o, si tu cuenta lo ofrece, **Sign in with ChatGPT**.

```sh
opencode --pure auth login --provider openai --method 'Codex browser (legacy)'
opencode --pure models openai
opencode --pure serve --hostname 127.0.0.1 --port 4096
```

Si el servidor está en un VPS sin navegador, el flujo de código de dispositivo permite completar la autorización en tu equipo. Los nombres de los métodos pueden variar entre versiones. El selector normal de `opencode auth login --provider openai` muestra los disponibles.

Para ejecutar el orquestador con ese servidor, configurá `MODEL_PROVIDER=opencode`, `MODEL_NAME` y `OPENCODE_BASE_URL=http://127.0.0.1:4096` en el proceso del orquestador. Si protegiste OpenCode con `OPENCODE_SERVER_PASSWORD`, usá el mismo valor para el SDK. De preferencia, usá una instancia dedicada de OpenCode, un directorio vacío y permisos nativos denegados. La integración exige que el servidor confirme la denegación en cada sesión. Fuera de loopback, usá HTTPS y autenticación.

## Verificar la conexión

Con el servidor local ya vinculado, ejecutá el chequeo de inferencia desde la raíz del repositorio.

```sh
MODEL_PROVIDER=opencode MODEL_NAME=ID_SIN_PREFIJO \
  OPENCODE_BASE_URL=http://127.0.0.1:4096 npm run test:model
```

La prueba crea un proyecto temporal e intenta guardar un archivo usando una herramienta del orquestador. Consume capacidad de la suscripción desde el servidor configurado. Con el complemento de Compose, el puerto de OpenCode queda dentro de los contenedores y podés probar creando un objetivo corto desde el panel.

El orquestador conserva en SQLite y Engram el historial que ya administra. OpenCode recibe el contexto necesario en una sesión temporal por llamada. El SDK no ofrece un tope estricto de salida por llamada. El orquestador solicita una respuesta acotada y revisa el uso reportado antes de ejecutar más pasos. La disponibilidad, los cupos y la elegibilidad de los métodos de acceso los controla el proveedor.

Fuentes oficiales de OpenCode para [autenticación](https://opencode.ai/docs/cli/providers), [proveedores](https://opencode.ai/docs/providers/) y [SDK](https://opencode.ai/docs/sdk/).
