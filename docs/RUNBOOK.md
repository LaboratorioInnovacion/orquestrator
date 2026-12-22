# Operación

## Arranque

Seguir README y .env.example. Usar credenciales separadas, proveedor de modelo con tools y presupuesto explícito. Compose aplica migraciones al iniciar; falla si cambia el checksum de una migración aplicada. No editar migraciones aplicadas; añadir una versión nueva.

Solo se publica loopback. Para acceso remoto usar túnel o el proxy privado existente con TLS. SQLite persiste en el volumen de datos. Engram escucha en el loopback privado del proceso con un token generado al arrancar. Las imágenes no utilizan latest; la API corre como usuario node, sin capabilities, filesystem de contenedor de solo lectura y tmpfs temporal.

`health/live` confirma el proceso. `health/ready` autenticado exige DB accesible y configuración de modelo; **no certifica que credenciales o cuota del proveedor funcionen**. Sin modelo, el panel/gestión persisten y el worker permanece apagado.

## Modelos y continuidad de conversaciones

Configurá `MODEL_BASE_URL` y `MODEL_NAME` para el proveedor principal. Un modelo autohospedado debe ofrecer una API compatible con Chat Completions y soportar llamadas a herramientas. Con la aplicación y el modelo ejecutados en el mismo equipo fuera de Compose, la URL puede ser `http://127.0.0.1:8080/v1`. Desde Compose usá una URL HTTPS alcanzable para el servidor de modelos si corre fuera del contenedor.

Para tener respaldo, especificá también `MODEL_FALLBACK_BASE_URL`, `MODEL_FALLBACK_NAME` y, si corresponde, `MODEL_FALLBACK_API_KEY`. Ante HTTP 429 o una conexión rechazada antes de enviar la solicitud, el orquestador puede cambiar de proveedor una vez dentro del mismo intento y registra el motivo en `run.model_fallback`. El proveedor de respaldo recibe el contexto del proyecto, así que elegí un destino que esté autorizado a procesarlo. Los tiempos de espera, los cortes durante una respuesta y otros fallos ambiguos van a reconciliación.

El contexto enviado al modelo se ajusta al saldo del intento. Conserva el objetivo y los criterios. Cuando hace falta recorta datos de contexto y resultados extensos de herramientas, y puede omitir intercambios antiguos. El último intercambio conserva juntas la llamada y su respuesta. El historial guardado en SQLite conserva todos los mensajes y los resultados originales. El recorte usa una estimación conservadora del tamaño del contexto.

Con un servidor local y un modelo que admita herramientas en funcionamiento, ejecutá desde la raíz del repositorio

```sh
MODEL_BASE_URL=http://127.0.0.1:8080/v1 MODEL_NAME=tu-modelo npm run test:model
```

La prueba usa una base SQLite en memoria y verifica que el modelo llame a una herramienta, genere el archivo esperado y deje la tarea lista para revisión. La reserva de la prueba es de 16.000 tokens. Cualquier consumo corresponde al proveedor configurado explícitamente en el comando.

## Fallos y reconciliación

Pausar proyecto impide claims nuevos. Cancelar una tarea propaga descendientes y aborta peticiones en proceso al siguiente tick. Abort/timeout no garantiza ausencia de consumo o efectos ya completados.

Leases de 3 minutos se renuevan en checkpoints. Ante expiración, la tarea queda needs_reconciliation y conserva su reserva. Comprobar historial, archivos y estado del proveedor. Solo entonces enviar retry con evidencia y versión vigente. Lo desconocido se carga conservadoramente a tokens antes de reservar otro intento. No hay reintento ciego ni fallback que duplique efectos.

Entregas requieren revisión; waiting_approval/reviewing/needs_reconciliation retienen capacidad de admisión por diseño conservador. Expiración de aprobación bloquea tarea. Las correcciones y continuaciones tienen límite de tres intentos. Detener el proceso envía abort y deja lo ambiguo para reconciliación.

## Pasar una instalación existente a SQLite

Detené el orquestador anterior para congelar escrituras. Conservá su volumen PostgreSQL y mantené la base anterior disponible durante la exportación. Estos comandos se ejecutan desde una máquina con Node, las dependencias del repositorio y el cliente `psql`. Configurá la conexión al origen con las variables estándar de PostgreSQL o con un servicio de `pg_service.conf`.

```sh
umask 077
npm run --silent db:import -- --export-sql > exportar.sql
psql -XqAt -v ON_ERROR_STOP=1 -f exportar.sql > export.json
npm run db:import -- export.json ./data/orquestrator.sqlite
```

El importador exige una base sin datos de negocio. Conserva identificadores, intentos, eventos, conversaciones y artefactos. Deja pausados los proyectos y automatizaciones, y pone los intentos que estaban en curso en reconciliación. Revisá el resultado antes de apuntar la aplicación a esa base. Para Compose, colocá el archivo en el volumen `orquestrator-data` como `orquestrator.sqlite` con acceso de escritura para el usuario `node` del contenedor. Los historiales anteriores siguen accesibles desde SQLite y las nuevas conversaciones del agente pueden añadir memoria a Engram.

## Backups

```sh
mkdir -p work/backups
sh scripts/operations/backup.sh work/backups/orquestrator.sqlite
sh scripts/operations/restore.sh work/backups/orquestrator.sqlite restore_verificacion.sqlite
```

El respaldo en línea de SQLite conserva tablas, sesiones, eventos y artefactos. La restauración crea una base separada en el volumen. Antes de apuntar un worker a una copia, pausar proyectos y automatizaciones y reconciliar ejecuciones interrumpidas.

Para respaldar también Engram, detené la aplicación y copiá el directorio `engram` completo del volumen junto con el archivo principal. Esto conserva juntos los archivos de la base y su registro WAL. Guardá las copias en almacenamiento protegido.

## Construcción en Cloud

Dockerfile normal usa npm ci con TLS. En este entorno el proxy requiere CA de sesión: la prueba se hizo con copia temporal del Dockerfile y BuildKit secret `proxy_ca`, montado solo durante npm ci mediante NODE_EXTRA_CA_CERTS. No incluir certificados ni credenciales de sesión en el repositorio o imagen. Conservar verificación TLS.

## Limitaciones operativas

Sin HA, retención automática, observabilidad Prometheus, alertas externas ni prueba de estabilidad 24 h. Eventos y artefactos crecen hasta que se defina política de retención. No activar operación desatendida como si esas pruebas estuvieran completas. Consultar FEATURES.md.
