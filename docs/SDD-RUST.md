# Orquestrator en Rust

Estado: hoja de ruta de `rust-prototype`. El [MVP actual](../rust-mvp/README.md) describe cómo instalarlo y probarlo. El [SDD anterior](../SDD.md) sigue siendo la referencia de la implementación TypeScript.

## Objetivo

Un daemon local es dueño de sesiones, ejecuciones, decisiones y memoria. El panel web, la CLI, la TUI y escritorio consultan la misma API autenticada y recuperan el estado desde SQLite. Los adaptadores de canales futuros reutilizarán este contrato. Windows y Linux son las plataformas de referencia.

OpenCode aporta el acceso a los modelos como proveedor externo opcional. El motor y los clientes están en Rust. El paquete portátil incluye ejecutables separados que comparten un daemon y una base de datos. La demo usa un proveedor determinista dentro del daemon.

## Capacidad implementada

| Área | Estado en el MVP |
| --- | --- |
| Daemon y sesiones | HTTP autenticado en loopback. SQLite guarda chats, ejecuciones, eventos, proyectos, borradores y decisiones de revisión. Web, escritorio y TUI detectan los cambios en la conversación abierta y retoman el flujo de eventos de la ejecución. |
| Eventos | SSE con cursor de reanudación. El daemon escribe eventos y estado de ejecución en la misma transacción. La reconstrucción completa del estado desde el log es un objetivo de diseño posterior. |
| Orquestación | Planes manuales o propuestos por el modelo, validación de dependencias, ejecución en paralelo, cancelación y reintento explícito. Las tareas dependientes esperan la aprobación de las entregas. |
| Interfaces | Panel web, TUI de chat con Ratatui y escritorio Tauri v2. El escritorio comparte las vistas de chat y proyectos. |
| Proveedor | Sesiones temporales de OpenCode con herramientas nativas denegadas. El usuario vincula Codex por código de dispositivo y selecciona un modelo. |
| Actualización de escritorio | Búsqueda y confirmación desde el panel. Requiere un manifiesto en red local y paquetes firmados con la clave pública de confianza configurada en el cliente. |
| Memoria y perfil | Observaciones editables por proyecto, FTS5 con extractos, redacción antes de guardar y un perfil TOML de lectura con política registrada por intento. |

## Arquitectura objetivo

El daemon conserva el contrato HTTP/SSE mientras maduran los consumidores. La CLI de operación podrá enviar comandos y seguir ejecuciones por ese mismo contrato. Unix sockets, Named Pipes y JSON-RPC se evaluarán cuando exista una necesidad concreta de transporte. La división en crates se hará por módulos probados y límites de dependencias. Los clientes nunca abrirán la base del daemon de forma directa.

Las escrituras de ejecución llevan un cursor monotónico y un tipo de evento estable. Las proyecciones materializadas sirven para consultas rápidas. La compatibilidad de esquema y eventos se prueba con bases de versiones anteriores y con reconexión desde un cursor.

Los procesos iniciados por el daemon pasan por un adaptador de plataforma. El MVP cierra el proceso administrado durante el apagado ordenado. El control de árboles completos ante caída requiere Job Objects en Windows y grupos de procesos en Linux. ConPTY se evaluará para flujos interactivos que lo requieran.

## Memoria local y perfiles

### Memoria de proyecto

- Las observaciones admiten decisiones, hechos, incidencias, preferencias y traspasos. Cada observación registra el proyecto y la fecha de actualización. Cada chat admite un resumen manual editable. Al elegir un proyecto y guardar, el daemon registra el resumen como un traspaso con enlace a la conversación de origen. La edición, el traslado de proyecto y la eliminación actualizan la memoria y su índice FTS5.
- Guardar en memoria solo observaciones y resúmenes derivados. El historial de chat existente conserva su propósito operativo. Aplicar la redacción antes de insertar tanto el texto como las etiquetas indexadas. Los campos que activen la detección pueden revisarse antes de guardar.
- Buscar con SQLite FTS5 en dos pasos. La primera consulta devuelve identificadores y extractos cortos del proyecto autorizado. La segunda recupera el detalle y vuelve a validar el proyecto. Las observaciones se pueden consultar y eliminar desde la interfaz.
- Verificar aislamiento con dos proyectos, sincronización de FTS5 después de editar o borrar, reapertura y ausencia en el índice de valores redactados.

### Perfil declarativo inicial

- Cargar un perfil versionado con misión, capacidades y límites. Registrar la versión y la política resuelta en cada ejecución para poder auditarla después de cambios de configuración.
- Las skills describen sus capacidades. El daemon compara cada solicitud con el perfil y registra las decisiones de autorización en el momento de ejecutar. El primer perfil puede operar con entregas de texto y consultas de memoria del proyecto.
- Ampliar los permisos en entregas posteriores. Las solicitudes fuera de política deben quedar en espera de una decisión explícita, con alcance y vencimiento. Esta aprobación de capacidades es independiente de la revisión de una entrega del proyecto.
- Verificar que un perfil cambiado no altera las reglas de una ejecución ya iniciada y que un agente lee solo la memoria de su proyecto.

## Próximas entregas

1. Completar la CLI de operación, los controles de ejecución y su auditoría.
2. Incorporar adaptadores externos con sesión compartida, control de identidad y eventos de ingreso. Probar que dos canales recuperan el mismo historial con el mismo identificador.
3. Ampliar las integraciones de mantenimiento y voz mediante acciones acotadas que el daemon pueda auditar y confirmar.

Las referencias de diseño son el control central de OpenClaw, el modelo de clientes y eventos de OpenCode, los perfiles de Gentle-AI y la memoria local de Engram. La bitácora de eventos y sus proyecciones siguen el patrón descrito en el SDD compacto aportado para orch-rs.
