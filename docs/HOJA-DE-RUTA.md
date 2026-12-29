# Hoja de ruta de Orquestrator

La prioridad es poder desarrollar Orquestrator desde el propio Orquestrator: un agente que recuerde el proyecto, trabaje con Git, ejecute pruebas y presente el cambio para revisión antes de publicarlo. El segundo flujo principal es administrar VPS con un agente proactivo que detecte novedades, avise y pida aprobación antes de aplicar cambios.

## Prioridad inmediata: desarrollar Orquestrator desde su panel

1. **Cargar contexto por proyecto al abrir un chat.** Recuperar el resumen, las decisiones y los próximos pasos del repositorio elegido, sin mezclar información entre proyectos.
2. **Completar la entrega con Git y preparar un borrador de PR.** Partir de una propuesta aprobada, adjuntar los resultados de las pruebas y solicitar autorización antes de publicar.
3. **Validar el ciclo con una mejora real de Orquestrator.** Elegir una tarea acotada, ejecutarla desde el panel, revisar el diff e integrar el cambio.

El objetivo es que «continuá el desarrollo» permita retomar una tarea con el contexto del proyecto y un criterio de aceptación explícito.

## Referencias y estado de partida

Los estados reflejan el diagnóstico que dio origen a esta hoja de ruta; no son una lista de cambios confirmados en la última versión.

### Motor, clientes y desarrollo

| Área | Referencias | Objetivo | Estado de partida |
| --- | --- | --- | --- |
| Motor y sesiones compartidas | OpenClaw, OpenCode | Compartir chats, tareas, memoria y eventos entre Web, Desktop, TUI y CLI mediante un servicio propio en Rust. | Parcial. Web, Desktop y TUI ya usan el mismo motor y SQLite. Faltan más canales y una CLI operativa completa. |
| Interfaz de programación | OpenCode, Codex Desktop, Claude Code | Ofrecer chats por proyecto, selector de modelo, paleta de comandos, imágenes pegadas en el chat y acceso al editor y la terminal. | Parcial. Web y Desktop cubren los flujos principales. La TUI ofrece menos funciones. |
| Agente de código local | Claude Code, OpenCode, Codex, OpenHands | A partir de un objetivo, localizar archivos, editarlos, ejecutar pruebas, corregir fallos y entregar un diff. | Implementado para tareas acotadas, con copias temporales y perfiles para Cargo, npm, unittest y pytest. |
| Mejoras del propio Orquestrator | Codex, OpenCode, Agent Orchestrator | Trabajar sobre su repositorio, continuar una mejora desde el chat, registrar lo aprendido y llevar el cambio a revisión. | Parcial. Ya puede preparar y probar propuestas sobre su código. Faltan el contexto automático al abrir un chat, la selección autónoma de tareas y la entrega completa por Git. |
| Terminales y espacios de trabajo | Herdr, OpenCode, Paseo | Reabrir terminales locales y SSH, organizar espacios por proyecto y seguir el trabajo desde otra interfaz o dispositivo. | Parcial. Hay terminales locales y SSH y copias de trabajo Git. Falta unificar la experiencia con varias sesiones y agentes. |
| Git de punta a punta | Claude Code, Codex, OpenCode | Clonar, inspeccionar cambios, preparar commits y borradores de PR, y decidir cuándo publicar. | Parcial. Hay clonado SSH, diffs y commits locales desde el panel. Faltan commits remotos desde la interfaz y preparación de PR. |
| Proveedores y cuentas | OpenCode, Codex | Vincular cuentas por código de dispositivo, elegir modelo, pasar a una cuenta de reserva al agotar cuota y admitir una clave de API. | En `rust-prototype`: hasta ocho cuentas y modo OpenAI API separado. Los cambios posteriores aún no tenían un instalador publicado. |
| Memoria por proyecto | Engram, Gentle-AI | Guardar decisiones, incidencias y resúmenes, buscarlos con SQLite y FTS5 y recuperarlos desde otro chat del mismo proyecto. | Parcial. Ya hay memoria, búsqueda, resúmenes manuales y recuperación en tareas. Falta la carga automática en chats nuevos. |

### Agentes y automatización

| Área | Referencias | Objetivo | Estado de partida |
| --- | --- | --- | --- |
| Skills, personas y permisos | Gentle-AI, Gentle Shell, IronClaw, OpenAI Agents SDK | Usar perfiles versionados y reglas por proyecto, habilitar herramientas MCP por perfil, separar credenciales y pedir aprobación fuera de alcance. | Parcial. Hay un perfil TOML inicial y acciones controladas. Faltan más skills, integración MCP y permisos por herramienta. |
| Planes y delegación | LangGraph, CrewAI, AutoGen, Agno, MetaGPT, OpenAI Agents SDK | Dividir objetivos en tareas con dependencias, asignar roles a varios agentes y revisar sus entregas. | Parcial. El motor admite planes, dependencias, paralelismo y revisión. Falta la delegación dinámica entre agentes especializados. |
| Programación en paralelo | Oh My ClaudeCode, Claude Flow, Agent Orchestrator, OpenHands | Ejecutar varios agentes en copias separadas, con contexto propio, y revisar y combinar sus resultados. | Parcial. Hay copias Git por tarea. Falta coordinar agentes de código y reconciliar sus cambios. |
| Ejecuciones durables y trazabilidad | Temporal, Conductor, DeepSeek Harness | Registrar las acciones de cada agente, reanudar tras un reinicio y evitar repetir operaciones ya aplicadas. | Parcial. Hay eventos persistidos y reanudación del agente local. Falta extender la recuperación a operaciones remotas y flujos más largos. |
| Automatizaciones configurables | n8n, Airflow, Prefect, Dagster | Configurar horarios, dependencias y avisos desde el panel, y distinguir qué se ejecutó, falló o espera aprobación. | Parcial. Existe la base de planificación y dependencias. Falta el flujo completo de tareas recurrentes y notificaciones. |

### VPS, mantenimiento y acceso

| Área | Referencias | Objetivo | Estado de partida |
| --- | --- | --- | --- |
| Varios VPS por SSH | Herdr, Paseo, Aptwarden | Registrar servidores, detectar y confirmar su huella, probar credenciales y abrir una terminal o un proyecto desde el chat vinculado. | Flujo básico implementado: inventario, terminal, clonado y editor por SSH. Falta llevar al VPS el ciclo completo del agente de código. |
| Mantenimiento supervisado | Aptwarden, OpenClaw, Dot | Consultar avisos y paquetes vulnerables, mostrar una simulación, pedir aprobación y verificar el resultado después de instalar parches. | Parcial. Ya hay una consulta manual de parches de Ubuntu por SSH. Faltan la revisión periódica, la simulación y la instalación aprobada desde el panel. |
| Agente proactivo y avisos | Dot, Hermes Agent, OpenClaw, ZeroClaw | Consultar fuentes de seguridad, revisar los VPS y avisar por texto y voz cuando haya parches para aprobar. | Flujo completo pendiente. La consulta manual a Ubuntu es el punto de partida. |
| Instalación y acceso desde el celular | OpenCode, OpenClaw, Paseo | Ofrecer Desktop actualizable para Windows y Linux, un servidor Linux sin escritorio y un panel web privado accesible desde el celular. | Parcial. Hay instaladores firmados, botón de actualización y paquete Linux para VPS. El inicio de sesión web está en la rama. Falta completar el despliegue como servicio y probar el flujo desde el celular. |

## Para continuar

- [Guía para retomar el desarrollo](CONTINUIDAD-ORQUESTOR.md): punto de partida y siguiente tarea.
- [Diseño del motor Rust y sus clientes](SDD-RUST.md): arquitectura y referencias técnicas.
