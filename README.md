# Orquestrator

**Motor propio de agentes de IA**, similar en propósito a OpenClaw. Planifica objetivos, ejecuta especialistas, coordina dependencias y conserva resultados. No depende de OpenClaw ni de My Virtual Office.

Diseño vigente: [SDD 3.0](SDD.md). El SDD anterior se conserva como referencia histórica. Desarrollo en `main` por decisión del propietario.

> Esta rama contiene el [MVP de Rust](rust-mvp/README.md) y su [diseño y hoja de ruta](docs/SDD-RUST.md). El resto de esta guía describe el orquestador TypeScript.

## Qué funciona

- Coordinador que propone un DAG a partir del objetivo y lo entrega para aceptación.
- Runtime nativo con sesiones/checkpoints, bucle modelo/herramientas y perfiles de agente.
- SQLite: planes versionados, tareas, intentos, archivos, memoria, mensajes, eventos y auditoría.
- Admisión transaccional: tres intentos activos, dos especialistas, dependencias aceptadas y pausa.
- Archivos de texto aislados en base de datos, checksum y descarga autenticada por ID.
- Revisión por propietario, correcciones limitadas y cancelación de descendientes.
- Preguntas al propietario y aprobaciones vinculadas a acción, hash, versión y vencimiento.
- Presupuesto de tokens con reservas y estimaciones conservadoras cuando falta uso real.
- Automatizaciones por intervalo, sin solapamiento ni recuperación masiva de ocurrencias vencidas.
- Webhook firmado, deduplicación, eventos con cursor y SSE.
- Panel web propio, API autenticada, CI, contenedor y procedimientos de backup/restauración.

No están implementados shell, navegador de agentes, canales de mensajería, multimedia, ACP, nodos remotos, plugins dinámicos, RAG vectorial, cron con calendario ni presupuesto monetario. No se han probado inferencias con un proveedor real ni estabilidad de 24 h. Consultar [estado completo](docs/FEATURES.md).

## Probar el MVP

```sh
docker compose -f deploy/demo/compose.yaml up -d --build --wait
docker compose -f deploy/demo/compose.yaml logs demo
```

Abrí **http://127.0.0.1:3030** e ingresá el token de demo de los logs. El [recorrido del MVP](docs/DEMO.md) cubre el panel de VPS, voz y texto, aprobación de parches simulados, planificación, entregas y automatizaciones.

## Arranque con Docker

```sh
cp .env.example .env
```

Completar `ORCHESTRATOR_TOKEN` con un valor generado con `openssl rand -hex 32`. Configurar `MODEL_BASE_URL`, `MODEL_NAME` y, si corresponde, `MODEL_API_KEY` de un proveedor compatible con Chat Completions y herramientas. La URL base suele terminar en `/v1`. Usar HTTPS fuera de loopback. El [runbook](docs/RUNBOOK.md#modelos-y-continuidad-de-conversaciones) describe el modelo de respaldo y la prueba con inferencia real.

```sh
docker compose up --build -d
```

Abrir **http://localhost:3000** e ingresar el token del propietario. Sin proveedor configurado se puede gestionar proyectos/planes pero no se ejecutan agentes; readiness devuelve 503. Las credenciales no se envían al panel.

Crear un objetivo y presupuesto; comienza pausado con una tarea de coordinador. Reanudar para generar la propuesta. Revisar sus entregables y aceptar el plan; se registran las tareas para ejecución. Cada entrega espera revisión antes de desbloquear dependencias. El presupuesto se comparte entre planificación, ejecución y correcciones. Las aprobaciones registran decisiones; no agregan herramientas externas que el sistema no tenga.

## Desarrollo local

Node 24.16+ de la rama 24 o >=26.1, con SQLite incluido.

```sh
npm ci
npm run check
npm run test:integration
```

Las pruebas de integración crean bases SQLite temporales. Para ejecutar también las pruebas de navegador y memoria, configurar `CHROMIUM_PATH` y `TEST_ENGRAM_BINARY` con las rutas de Chromium y Engram 3.8.0.

Para iniciar localmente, exportar `ORCHESTRATOR_TOKEN` y las variables del modelo, y ejecutar `npm start`. Las migraciones versionadas se aplican antes de escuchar. `npm run db:migrate` permite aplicarlas por separado. Escucha en `127.0.0.1:3000` por defecto; `HOST` y `PORT` son configurables.

[API](docs/API.md) · [Funciones](docs/FEATURES.md) · [Aceptación](docs/ACCEPTANCE.md) · [Operación](docs/RUNBOOK.md) · [Decisiones](docs/DECISIONS.md)

## Mantenimiento de servidores

El [agente de seguridad para VPS Ubuntu](docs/VPS.md) consulta diariamente avisos y foros, comprueba parches locales y remotos por SSH y permite activar actualizaciones de seguridad por servidor. Su instalación en el host es independiente del arranque de Compose.

El [criterio de código abierto y autonomía](docs/OPEN_SOURCE.md) cubre la selección de componentes y el control local de licencias con `npm run licenses`.

Compose activa Engram 3.8.0 para memoria de conversaciones por proyecto. El historial operativo se guarda en SQLite. Ambos persisten en el volumen `orquestrator-data`. Para ejecutar fuera de Compose, configurá `ENGRAM_BINARY` con la ruta del binario local y `SQLITE_PATH` para cambiar la ubicación de la base. La [guía de operación](docs/RUNBOOK.md) incluye la importación desde PostgreSQL.

Si usás una suscripción de ChatGPT para acceder a Codex, podés configurar el SDK de OpenCode como proveedor del orquestador. En el panel, **Chat** permite abrir, continuar y recuperar conversaciones guardadas en SQLite. La [guía de OpenCode](docs/OPENCODE.md) incluye la vinculación por código de dispositivo y la selección de modelos desde el panel, con instrucciones para Windows sin Docker.
