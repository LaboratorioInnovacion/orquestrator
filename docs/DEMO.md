# MVP de prueba

La demo inicia con dos VPS Ubuntu de ejemplo y dos proyectos preparados. Usa el panel, la API, el planificador, SQLite en memoria, Engram y la voz local de eSpeak NG. El modelo devuelve respuestas programadas para que el recorrido sea repetible. Los boletines, el inventario de VPS y las operaciones de parches son simulados. Podés probarla sin cuenta de OpenAI, claves SSH ni acceso a ningún VPS.

## Arrancar

Con Docker y Docker Compose, desde la raíz del repositorio ejecutá:

```sh
docker compose -f deploy/demo/compose.yaml up -d --build --wait
docker compose -f deploy/demo/compose.yaml logs demo
```

Abrí **http://127.0.0.1:3030** en el equipo donde ejecutaste Docker e ingresá el **Token de demo** impreso en los logs. La primera construcción descarga dependencias y el binario de Engram. Para cambiar el puerto, definí `DEMO_PORT` antes de arrancar.

## Recorrido

1. En **Seguridad de los VPS**, revisá los dos equipos, el boletín y el aviso escrito. Pulsá **Escuchar aviso** para oírlo o **Activar avisos por voz** para permitir avisos con el panel abierto.
2. Entrá en **Revisar parches de ubuntu-demo**, pulsá **Simular actualizaciones**, revisá las versiones y seleccioná **Aprobar la aplicación simulada**. Abrí **Historial de operaciones** y consultá el comprobante. El informe vuelve a mostrar el estado de los dos equipos.
3. Abrí **Mantenimiento de ejemplo**, pulsá **Reanudar** y luego **Actualizar estado**. En `plan-objective`, podés descargar el plan desde **Ver intentos y entregas** y publicarlo con **Aceptar entrega**. Escribí una evidencia breve al aceptar.
4. Respondé la pregunta de `inventario` y abrí **Ver intentos y entregas** en `mantenimiento` para aprobar la acción exacta. Actualizá el estado, revisá y aceptá ambas entregas. Eso habilita `revision`. Podés descargar los archivos y mirar **Memoria y auditoría** y **Actividad reciente**. SQLite guarda la memoria del proyecto y la auditoría. Engram registra las conversaciones de las ejecuciones con entrega y aporta ese contexto a intentos posteriores.
5. Abrí **Revisión programada**, reanudá el proyecto y en **Automatizaciones** pulsá **Activar automatización**. Tras un minuto, actualizá el estado y revisá la entrega de `resumen`. El intervalo productivo para los informes de VPS se configura por separado en el agente de Ubuntu.
6. Para probar la API, el [contrato de webhook](API.md) usa el **Secreto de webhook de demo** de los logs. Un evento válido crea un proyecto pausado. Repetir el mismo evento devuelve el mismo proyecto.

La demo reinicia sus datos con el contenedor. Para cerrarla:

```sh
docker compose -f deploy/demo/compose.yaml down
```

## Pasar de la demo al piloto

1. Validar la inferencia con una suscripción vinculada según la [guía de OpenCode](OPENCODE.md).
2. Instalar el [agente de mantenimiento](VPS.md) en un Ubuntu de prueba. Validar informes y boletines en vivo antes de habilitar parches.
3. Añadir un segundo Ubuntu de prueba por SSH y completar una aprobación de parche con verificación de versiones, comprobante y aviso de voz. Después, dejar correr el ciclo diario y verificar su recuperación tras un reinicio.

El [estado funcional](FEATURES.md) detalla las capacidades del SDD que todavía tienen alcance pendiente.
