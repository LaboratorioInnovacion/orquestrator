# Retomar el desarrollo de Orquestrator

Orquestrator es un orquestador propio con motor Rust, SQLite y clientes web, Desktop y TUI para Windows y Linux. OpenCode se usa como proveedor para Codex. El diseño del motor y los clientes está en [SDD-RUST.md](SDD-RUST.md), y los comandos de instalación y uso están en [rust-mvp/README.md](../rust-mvp/README.md).

## Punto de partida

- El desarrollo del motor Rust está en `rust-prototype`. El tag publicado `desktop-v0.2.18` incluye reanudación del agente y perfiles de pruebas para Cargo, npm y Python. La rama también contiene el inicio de sesión web, hasta ocho cuentas de Codex y el modo OpenAI API. Verificá la rama y el último tag al retomar.
- En **Mejoras del chat**, creá una tarea local y elegí el checkout de Orquestrator. **Ejecutar agente local** necesita un modelo conectado, un commit base limpio y las herramientas de pruebas disponibles. Trabaja sobre copias temporales, corrige a partir de las pruebas y entrega un diff revisable. **Reanudar agente** recupera el último avance guardado de la misma tarea. Aplicar una propuesta requiere aprobación.
- Un chat nuevo arranca con historial propio. Al reabrir un chat, el motor recupera una parte acotada de sus turnos. Las tareas de programación reciben su objetivo y criterio de aceptación, y el agente lee los archivos que descubre en Git. Los resúmenes de proyecto guardados en SQLite y este archivo sirven para transmitir decisiones entre sesiones.
- Al desplegar el servidor, verificá por separado el acceso al panel, la conexión del motor al proveedor de modelos y la disponibilidad de Git y las herramientas de pruebas. Conservá la base de datos y las credenciales en la carpeta de datos de esa instalación.

## Orden de trabajo

1. **Contexto por proyecto al iniciar un chat.** Permitir elegir un repositorio al abrir un chat nuevo, recuperar un resumen breve del proyecto con sus decisiones y próximos pasos, y mostrar qué contexto se cargó. La primera prueba debe demostrar que abrir otro chat del mismo proyecto recupera ese resumen, y que otro proyecto mantiene su contexto separado.
2. **Entrega con Git.** Preparar la rama, el commit y un borrador de pull request desde una propuesta aprobada. Adjuntar el resultado de las pruebas y solicitar autorización antes de publicar.
3. **Probar un ciclo propio completo.** Ejecutar una tarea acotada sobre este repositorio, revisar el diff, integrar el cambio y actualizar esta lista. Tras validar el ciclo en el panel, trasladarlo a la TUI y probarlo en el servidor Linux.

Para retomar una tarea desde la cola de mejoras, usá un objetivo que indique este archivo y el punto específico que querés implementar. Al terminar, registrá el resultado y el siguiente paso en el documento o en el resumen del proyecto.
