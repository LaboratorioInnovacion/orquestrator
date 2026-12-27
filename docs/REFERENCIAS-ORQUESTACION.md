# Referencias para Orquestrator

Este documento reúne las referencias de las conversaciones de diseño. El [SDD de Rust](SDD-RUST.md) describe el alcance del proyecto y el [SDD original](../SDD.md) conserva el diseño de la etapa TypeScript. Las ideas de esta página son referencias de diseño. Su adopción se decide por entrega.

## Asistentes y plataforma

| Proyecto | Idea para estudiar |
| --- | --- |
| [OpenClaw](https://github.com/openclaw/openclaw) | Gateway con sesiones compartidas entre canales. |
| [OpenCode](https://github.com/anomalyco/opencode) | Separación entre servidor y clientes, experiencia de chat y reanudación de eventos. El MVP ya lo integra como proveedor opcional de modelos. |
| [ZeroClaw](https://github.com/zeroclaw-labs/zeroclaw) | Motor Rust con autonomía supervisada y procedimientos programados. |
| [Hermes Agent](https://github.com/NousResearch/hermes-agent) | Proactividad, memoria, tareas programadas y notificaciones por voz. |
| [IronClaw](https://github.com/nearai/ironclaw) | Aislamiento de herramientas y credenciales fuera del contexto del modelo. |
| Gentle-AI y Gentle Shell | Perfiles, personas y habilidades declarativas. La referencia llegó de la conversación del proyecto. |
| [Engram](https://github.com/Gentleman-Programming/engram) | Memoria por proyecto, búsqueda por extracto y recuperación del detalle. El MVP aplica estas ideas con SQLite y FTS5. |
| DeepSeek Harness | Bitácora de eventos y proyecciones separadas. La referencia llegó del SDD compacto compartido en el proyecto. |
| [Aptwarden](https://github.com/ramhee98/aptwarden) | Inventario SSH, correlación de avisos, simulación de parches y comprobaciones posteriores. Su recuperación documentada mediante Proxmox es específica de ese entorno. |

## Agentes, ejecución y automatización

| Proyecto | Idea para estudiar |
| --- | --- |
| [LangGraph](https://github.com/langchain-ai/langgraph) | Estado persistente, pausas para aprobación y reanudación de flujos. |
| [CrewAI](https://github.com/crewAIInc/crewAI), [AutoGen](https://github.com/microsoft/autogen), [Agno](https://github.com/agno-agi/agno) y [MetaGPT](https://github.com/FoundationAgents/MetaGPT) | Roles y delegación cuando una tarea justifique varios agentes. |
| [OpenAI Agents SDK](https://github.com/openai/openai-agents-python) | Trazabilidad de herramientas y delegación. |
| [Paseo](https://github.com/getpaseo/paseo) | Seguimiento remoto del estado y continuidad de sesiones entre dispositivos. |
| [OpenHands](https://github.com/OpenHands/OpenHands) | Aislamiento y supervisión de sesiones de código. |
| [Agent Orchestrator](https://github.com/ComposioHQ/agent-orchestrator), [Oh My ClaudeCode](https://github.com/Yeachan-Heo/oh-my-claudecode) y [Claude Flow](https://github.com/ruvnet/claude-flow) | Paralelismo y separación de espacios de trabajo en tareas de programación. |
| [Temporal](https://github.com/temporalio/temporal) y [Conductor](https://github.com/conductor-oss/conductor) | Ejecuciones durables, intentos persistidos y reanudación sin repetir operaciones ya aplicadas. |
| [n8n](https://github.com/n8n-io/n8n) | UX de configuración de automatizaciones. Su licencia comunitaria permite acceso al código con restricciones de uso. |
| [Airflow](https://github.com/apache/airflow), [Prefect](https://github.com/PrefectHQ/prefect) y [Dagster](https://github.com/dagster-io/dagster) | Programación, dependencias y seguimiento como referencia para flujos de datos futuros. |

## Orden de entrega y criterio de prueba

1. **SSH en Windows y Linux.** Detectar y confirmar la huella, probar con clave o contraseña puntual en conexiones directas y mostrar errores accionables. Probar un servidor propio desde Desktop antes de pasar a la siguiente etapa.
2. **Consulta manual de parches en Ubuntu.** Mostrar paquetes, versiones, fecha de consulta y origen de seguridad verificable. Usar el mismo adaptador SSH y una operación predeterminada de solo lectura. Guardar el resultado por servidor.
3. **Revisión programada.** Ejecutar la misma consulta, conservar el estado y emitir alertas deduplicadas en texto y voz. Un modo servidor podrá ejecutarlas cuando la computadora personal esté apagada.
4. **Aplicación supervisada.** Mostrar simulación, pedir aprobación del servidor y los paquetes concretos, registrar intentos y verificar el resultado. Ante una desconexión, consultar el estado antes de reintentar.
5. **Acceso remoto y más canales.** Extender el panel y las sesiones compartidas a otros dispositivos con acceso autenticado y cifrado. Evaluar clientes nativos adicionales con pruebas por plataforma.

El daemon Rust conserva el estado en SQLite. Tauri v2 y la web reutilizan la interfaz. La TUI consume la misma API. Los proyectos de referencia orientan decisiones puntuales dentro de esta arquitectura.
