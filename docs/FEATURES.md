# Estado funcional — SDD 3.0

Esta matriz distingue implementación local de validación con un modelo real. El objetivo completo no se declara terminado.

| Capacidad | Implementación | Evidencia / límite |
| --- | --- | --- |
| Perfiles de agentes | Coordinator/researcher/executor/reviewer con misión y catálogo | Código propio; perfiles estáticos |
| Planificación | Objetivo crea coordinador; propose_plan valida y publica DAG | Proveedor determinista local; aceptación humana registra plan |
| Sesiones | Intento, historial, herramientas, checkpoints y consulta | SQLite real; no se conserva razonamiento privado |
| Delegación | Coordinador propone tareas; scheduler central despacha | DAG; no árbol ilimitado de subagentes |
| Paralelismo | Transacción con lock global; límites 3/2 | Claims concurrentes probados con SQLite |
| Dependencias | Esperan aceptación; fallo bloquea descendientes | Fan-in/fan-out probados |
| Revisión | Propietario registra evidencia/defectos; máximo 3 intentos | CAS por versión, decisiones concurrentes probadas |
| Comunicación | Mensajes/handoffs correlacionados y preguntas al propietario | Handoff informa contexto; no reasigna por sí solo |
| Contexto | Dependencias aceptadas, revisión, decisiones y mensajes | Recorte automático por presupuesto sin alterar el historial SQLite |
| Memoria | Proyecto, procedencia, revisiones, expiración y corrección | Sin índice vectorial ni memoria global de usuario |
| Herramientas | Lectura/escritura de textos en DB, memoria, mensajes, planes | Sin filesystem host, shell, navegador ni plugins instalables |
| Modelos | Chat Completions con herramientas y SDK de OpenCode con acceso de Codex | Contrato HTTP y cambio de modelo ante 429 probados; inferencia con pesos reales pendiente |
| Automatizaciones | Intervalos, pausa, deduplicación, skip de solapamientos | Sin calendario cron ni múltiples zonas de calendario |
| Ingreso externo | Webhook HMAC/timestamp y pedido idempotente | Requiere secreto propio; proyecto empieza pausado |
| Chat web | Conversaciones persistentes en SQLite, memoria por sesión en Engram y modelos configurados | Contexto acotado, chat de texto |
| Canales | Web y API propia | Telegram/email/etc. no implementados |
| Archivos | Artefactos de texto aislados, checksum y descarga por ID | Sin archivos binarios, navegador ni multimedia |
| ACP y dispositivos | Deshabilitados | No implementados |
| Aprobaciones | Acción/hash/versión/expiración y resolución única | No ejecuta por sí misma acciones externas inexistentes |
| Panel | Objetivos, tareas, entregables, aceptación, cancelación, retry | Probado en Chromium a 390px; automatizaciones, memoria y auditoría visibles |
| Eventos | Log durable con cursor; SSE y snapshots consistentes | Sin expiración/retención automática ni broker externo |
| Auditoría | Acciones de propietario con objeto y fecha | Sin exportación/cifrado específico |
| Presupuesto | Tokens globales por proyecto, reserva antes de llamada | Uso desconocido estimado; sin coste monetario, daily reset ni ajuste desde panel |
| Fallos | Lease/checkpoint, estado ambiguo, retry explícito reconciliado | No prometer exactamente una vez; no relanzar por timeout |
| Operación | Compose privado, CI, migraciones checksum, backup y restore aislado | Sin CD automático, alertas externas, HA ni prueba 24 h |

El [MVP de prueba](DEMO.md) reúne estos flujos en un Compose aislado. Los VPS, boletines y decisiones del modelo se simulan. El runtime, SQLite, Engram y eSpeak NG se ejecutan en el contenedor.

Los límites avanzados del documento original no se habilitan por analogía con OpenClaw. Falta implementar y probar cada integración antes de declararla soportada.

El mantenimiento de VPS Ubuntu es una capacidad específica de host, independiente de los nodos de ejecución general. Incluye consulta local y SSH restringido, boletines diarios, parches optativos y reporte en el panel. Se probó APT en Ubuntu 24.04 aislado. Quedan pendientes la validación en 22.04, SSH entre VPS reales y la consulta en vivo de los RSS desde el principal.

Engram 3.8.0 guarda como memoria local los pedidos y las respuestas finales de nuevas ejecuciones con entrega. El agente consulta recuerdos recientes del mismo proyecto y los recibe como datos. SQLite conserva el historial operativo completo, incluso si Engram está temporalmente inaccesible.

Los VPS con política manual pueden simular y aprobar versiones de parches desde el panel. El agente comprueba el plan bajo el bloqueo de APT antes de instalar y verifica las versiones resultantes. El historial de operaciones queda en el VPS principal. El flujo APT se probó en un Ubuntu 24.04 aislado.

El historial manual de parches ofrece comprobantes por VPS con paginación, horarios y versiones. `npm run check:vps-pilot` comprueba el informe, la autorización local y la conexión entre el panel y el agente mediante consultas autenticadas.
