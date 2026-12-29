# Orquestrator en Rust

Estado: hoja de ruta de `rust-prototype`. El [MVP actual](../rust-mvp/README.md) describe cómo instalarlo y probarlo. El [registro de referencias y entregas](REFERENCIAS-ORQUESTACION.md) conserva la investigación de diseño. El [SDD anterior](../SDD.md) sigue siendo la referencia de la implementación TypeScript.

## Objetivo

Un daemon local es dueño de sesiones, ejecuciones, decisiones y memoria. El panel web, la CLI, la TUI y escritorio consultan la misma API autenticada y recuperan el estado desde SQLite. Los adaptadores de canales futuros reutilizarán este contrato. Windows y Linux son las plataformas de referencia.

OpenCode aporta el acceso a los modelos como proveedor externo opcional. El motor y los clientes están en Rust. El paquete portátil incluye ejecutables separados que comparten un daemon y una base de datos. La demo usa un proveedor determinista dentro del daemon.

## Capacidad implementada

| Área | Estado en el MVP |
| --- | --- |
| Daemon y sesiones | HTTP autenticado en loopback. SQLite guarda chats, ejecuciones, eventos, proyectos, borradores y decisiones de revisión. Web, escritorio y TUI detectan los cambios en la conversación abierta y retoman el flujo de eventos de la ejecución. |
| Eventos | SSE con cursor de reanudación. El daemon escribe eventos y estado de ejecución en la misma transacción. La reconstrucción completa del estado desde el log es un objetivo de diseño posterior. |
| Orquestación | Planes manuales o propuestos por el modelo, validación de dependencias, ejecución en paralelo, cancelación y reintento explícito. Las tareas dependientes esperan la aprobación de las entregas. |
| Interfaces | Panel web instalable, TUI de chat con Ratatui y escritorio Tauri v2. El escritorio comparte las vistas de chat y proyectos. |
| Proveedor | Sesiones temporales de OpenCode con herramientas nativas denegadas. El usuario vincula Codex por código de dispositivo y selecciona un modelo. |
| Actualización de escritorio | Búsqueda y confirmación desde el panel. Requiere un manifiesto en red local y paquetes firmados con la clave pública de confianza configurada en el cliente. |
| Memoria y perfil | Observaciones editables por proyecto, FTS5 con extractos, redacción antes de guardar y un perfil TOML de lectura con política registrada por intento. |
| Conexiones SSH | Inventario en web y Desktop, detección de clave con confirmación de huella, prueba autenticada con OpenSSH por clave o contraseña de un solo uso en conexiones directas, bastión opcional y resultado persistido. |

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

## Directorios y administración de VPS por SSH

El daemon conserva el estado por usuario en `%LOCALAPPDATA%\orquestrator-rust` en Windows y en `$XDG_DATA_HOME/orquestrator-rust` o `~/.local/share/orquestrator-rust` en Linux. Estas rutas siguen siendo las predeterminadas para mantener el acceso a la instalación existente. El usuario puede elegir otra ruta con `--data`. Una futura carpeta opcional `.orquestador/` en la raíz de un proyecto podrá alojar perfiles y políticas declarativas versionables. La base SQLite, las credenciales y el inventario personal pertenecen al daemon. En una instalación permanente, el daemon se podrá ejecutar bajo una cuenta de servicio con un directorio de datos propio.

El panel **Servidores** administra varias conexiones de VPS del usuario. Cada entrada tiene un nombre, usuario, host, puerto, clave pública de host y, si corresponde, un bastión registrado. El daemon usa OpenSSH con verificación estricta de la identidad del servidor. Las claves privadas permanecen bajo el control del sistema operativo o de `ssh-agent`. Para conexiones directas, la contraseña opcional se solicita de nuevo para cada prueba y se mantiene en memoria durante esa operación. SQLite registra solo el resultado. La conexión por bastión usa `ProxyJump` con verificación de ambas máquinas. El registro y las comprobaciones se limitan a los destinos que da de alta el usuario.

Durante el alta, OpenSSH obtiene la clave candidata del destino en un archivo temporal con la autenticación de usuario deshabilitada para ese destino. Si hay un bastión, se mantiene su verificación estricta con la clave ya guardada. El panel muestra la huella SHA‑256 para que el usuario pueda compararla y confirmarla antes de guardar el servidor.

El panel admite alta, edición, eliminación y prueba explícita de conexiones, con estado individual por VPS, cuatro pruebas simultáneas y una activa por destino. La consulta manual de parches de Ubuntu lee la caché de APT por SSH y guarda el último informe por servidor. El panel lo puede preparar como borrador en el chat. Quedan pendientes la ejecución periódica y las acciones de mantenimiento. La instalación de parches requerirá una aprobación que identifique el servidor y los paquetes propuestos. El daemon ejecutará operaciones predeterminadas de mantenimiento y registrará el resultado por servidor. Los comandos remotos y los permisos quedan definidos en el daemon, fuera del texto que genera el modelo.

## Entorno de desarrollo

La primera entrega integra una terminal humana local con directorio seleccionable, una terminal SSH en conversaciones vinculadas a un VPS y un panel local de estado y diffs de Git. El daemon conserva las PTY mientras están abiertas y las interfaces pueden volver a acoplarse por cursor. El motor usa un búfer en memoria de tamaño limitado. Las verificaciones de identidad SSH se comparten con el inventario y el clonado. El contexto del modelo y el terminal humano están separados.

**Desarrollo** integra un editor local con revisiones de archivo y un panel local para preparar cambios y confirmar commits. Los chats vinculados a servidores permiten abrir el editor en una carpeta absoluta del VPS. El editor remoto usa el mismo OpenSSH y las huellas guardadas, y envía operaciones tipadas a un auxiliar por la entrada estándar. Puede listar carpetas, abrir y guardar texto, y mostrar diffs por archivo. SQLite conserva el vínculo al VPS. La carpeta abierta y la contraseña puntual viven en memoria en la interfaz. El daemon comprueba la revisión del destino en cada operación.

### Hoja de ruta del agente de desarrollo

| Entrega | Recorrido que debe poder probarse |
| --- | --- |
| Proyecto local y SSH | Abrir archivos, editarlos y revisar diffs. La preparación y confirmación de commits desde el panel está disponible para Git local. |
| Herramientas del agente | Pedir a Codex un cambio sobre un archivo abierto en el editor local o por SSH. En SSH, buscar texto y adjuntar coincidencias como contexto. La revisión compara el contenido anterior y el propuesto, y exige aprobación y una revisión vigente. Las propuestas viven en memoria y caducan tras 15 minutos. Quedan pendientes las propuestas de varios archivos y el registro persistente de aprobaciones. |
| Ejecución y Git | Ejecutar compilaciones o pruebas con límites, salida en vivo y cancelación. Revisar el índice, hacer commits por SSH y confirmar el push por separado. |
| Contexto y extensiones | Cargar instrucciones y skills versionadas del proyecto, habilitar herramientas MCP por perfil y guardar resúmenes para retomar sesiones largas. |
| Delegación y automatización | Delegar tareas acotadas con su propio contexto, revisar sus resultados y programar ejecuciones con avisos por texto y voz. |

La [comparación entre Herdr y OpenCode](INVESTIGACION-HERDR-OPENCODE.md) documenta las referencias consultadas para estas decisiones.

## Mejoras del propio Orquestrator

El SDD describe el producto y sus límites. El ciclo de mejora requiere una lista de tareas elegibles y un ejecutor que registre, pruebe y entregue cada cambio. El flujo disponible permite crear una copia Git desde `HEAD` en el directorio de datos y abrirla directamente en **Desarrollo**. Cada copia tiene una rama local `orq/mejora-*`.

1. Elegir una tarea acotada con resultado observable. Para un primer ciclo, usar un error reproducible o una mejora de documentación con criterio de aceptación.
2. Crear la copia desde el último commit y registrar la revisión base. El contenido sin guardar o sin confirmar de la carpeta original queda fuera de la copia.
3. Solicitar a Codex una propuesta sobre el archivo seleccionado. Revisar el antes y después, aprobar el cambio y verificar la revisión al escribir.
4. Ejecutar las pruebas del proyecto desde la terminal de la copia, revisar el diff y confirmar el commit local. La integración en la rama de desarrollo y la publicación firmada son decisiones separadas.

**Cola de mejoras** registra en SQLite el objetivo, el criterio de aceptación, la revisión base y la copia de Git de cada tarea. El operador inicia el perfil de pruebas de la tarea desde el panel. Puede elegir Cargo, npm, unittest o pytest al crear la tarea, o usar la detección automática. El daemon conserva el resultado y la salida acotada de cada intento. Una ejecución interrumpida por un cierre inesperado se marca como interrumpida al iniciar de nuevo. La copia aísla los cambios de Git y el perfil ejecuta código de repositorios que el operador elige como confiables.

El operador puede iniciar una propuesta de varios archivos desde una tarea. El daemon restringe el contexto de Codex a las rutas existentes seleccionadas, valida la respuesta estructurada y guarda el diff por archivo en SQLite. Al aprobar, comprueba todas las revisiones y aplica el conjunto con Git en la copia de la tarea. El operador puede iniciar Cargo desde esa misma aprobación. El estado, la fecha de revisión y el resultado de cada prueba quedan asociados a la tarea. Las aplicaciones interrumpidas requieren revisar el diff de la copia antes de volver a intentar.

La búsqueda local puede sugerir archivos de texto versionados a partir de términos de la tarea. El operador revisa esas sugerencias y decide qué contenido enviar a Codex. También puede declarar rutas nuevas en carpetas existentes. La revisión muestra las altas junto con las ediciones y verifica que esas rutas sigan libres al aplicar. La prueba previa clona el commit de una copia de trabajo limpia, aplica la propuesta allí y registra la salida de Cargo junto a la revisión probada. El operador puede descartar la propuesta después de ver el resultado. El agente local admite un conjunto tipado de acciones de listado, búsqueda, lectura, edición y ejecución del perfil de pruebas. El daemon ejecuta las acciones en copias temporales de un commit limpio, filtra rutas sensibles y aplica límites de turnos, tiempo y tamaño. Envía a Codex los resultados de cada acción para que pueda corregir la propuesta. SQLite guarda la actividad y el resultado asociados al commit. Un cambio del agente solo queda pendiente de aprobación si las pruebas pasaron después de la última edición. La aplicación vuelve a verificar el commit de la tarea. Cada acción del modelo recibe el historial acotado. SQLite guarda los pasos completados, las ediciones y el estado de validación del agente. Tras un cierre, el operador puede reautorizar las pruebas y continuar en una copia nueva del mismo commit. Un intento de prueba interrumpido se repite. El motor conserva el número de pasos y pruebas completadas. Cada chat local puede agrupar sus propias tareas de mejora. Un VPS puede alojar el daemon y el checkout para ejecutar allí el ciclo local. La selección autónoma de tareas, la preparación de PR y el despliegue de los cambios del agente quedan para entregas posteriores.

## Cambio de cuenta de Codex

El panel muestra **Cambiar cuenta de Codex** cuando OpenCode está vinculado. El flujo solicita un código nuevo y actualiza el proveedor al completar su autorización en OpenAI. El daemon evita iniciar el cambio mientras haya ejecuciones o generación de propuestas y no despacha más trabajo de modelo durante el cambio. Los chats siguen en SQLite y la selección de modelo se muestra si también figura en el catálogo vigente. El daemon mantiene el cambio manual y, con `--codex-backup`, ejecuta instancias de OpenCode con credenciales y carpetas separadas. El lanzador admite entre una y ocho cuentas. Las reservas se prueban en orden. El modo API de OpenAI se configura mediante un archivo privado y usa un perfil de OpenCode propio. Una señal estructurada de cuota de Codex puede redirigir el turno al mismo modelo de la cuenta de reserva. El turno conserva la sesión de Orquestrator. La recuperación reenvía únicamente turnos sin salida parcial. Errores de autenticación, red y límites transitorios se reportan en su turno.

## Próximas entregas

El [punto de partida para retomar el desarrollo](CONTINUIDAD-ORQUESTOR.md) registra el estado verificado, las tareas pendientes y cómo abrir una tarea desde el propio Orquestrator.

La conexión SSH por contraseña y la consulta manual de parches forman la primera entrega de mantenimiento. El siguiente paso es validar la consulta con VPS reales de los usuarios e incorporar avisos programados por texto y voz. La aplicación supervisada llegará después. La [secuencia por etapas](REFERENCIAS-ORQUESTACION.md#orden-de-entrega-y-criterio-de-prueba) registra los criterios de cada entrega. La CLI de operación y los canales externos podrán ampliar la cobertura del contrato compartido.
