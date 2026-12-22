# Mantenimiento diario de VPS Ubuntu

El servicio se instala en el host principal. Funciona sin modelo y sin entregar al panel una clave SSH. Cada día a las 07:00 de Catamarca, con hasta cinco minutos de demora aleatoria, consulta los avisos de Ubuntu y los últimos temas de Ubuntu Discourse. Guarda hasta diez titulares por fuente. Los títulos son datos informativos. Las decisiones de actualización dependen de APT, con verificación de firmas, y de la autorización local de cada servidor.

El inventario muestra versiones instaladas y versiones más recientes disponibles en el repositorio oficial de seguridad. No determina si una vulnerabilidad concreta es explotable ni incluye ESM, PPA, Snap, imágenes Docker o dependencias de aplicaciones. Un fallo de RSS se informa y no bloquea APT. Una instalación puede reiniciar servicios. El agente no programa reinicios del sistema.

## Preparación

Ubuntu 22.04 o 24.04 con systemd, Python del sistema, python3-apt, unattended-upgrades, sudo y openssh-client. El satélite necesita además sshd. Ejecutar los comandos desde la raíz de una copia de confianza del repositorio. Instalar dependencias faltantes con el gestor de paquetes del host. Revisar primero los temporizadores existentes de APT y las políticas del proveedor. Este instalador no cambia las tareas automáticas independientes del sistema.

En el principal, con la cuenta dedicada orchguard disponible para crear, ejecutar

```sh
sudo sh deploy/vps/install.sh primary
sudo systemctl start orquestrator-vps.service
sudo cat /var/lib/orquestrator-vps/latest.json
systemctl list-timers orquestrator-vps.timer
```

El primer arranque consulta solo el VPS local. Si una fuente está caída, se conserva el informe y systemd registra un fallo. Consultar también journalctl -u orquestrator-vps.service y /var/log/unattended-upgrades/. El archivo latest.json se sustituye de forma atómica en cada ronda. El modo check actualiza los índices de APT sin instalar paquetes.

## Vincular un satélite

1. Ejecutar en cada satélite `sudo sh deploy/vps/install.sh satellite`. Usar una cuenta orchguard dedicada sin otras claves ni permisos administrativos.
2. Crear en el principal una clave exclusiva por satélite. Por ejemplo, `sudo -u orchguard ssh-keygen -t ed25519 -N '' -f /var/lib/orchguard/web01`. Mantener la clave privada en el principal.
3. En el satélite instalar solo la clave pública en /var/lib/orchguard/.ssh/authorized_keys de orchguard, con directorio 0700 y archivo 0600. Anteponer a la clave el siguiente prefijo en la misma línea.

```text
restrict,command="/usr/local/bin/orquestrator-dispatch" ssh-ed25519 CLAVE_PUBLICA
```

4. En el principal verificar la clave pública del host por la consola del proveedor. Guardarla en /etc/orquestrator-vps/known_hosts. Configurar /etc/orquestrator-vps/ssh_config con un alias explícito por equipo y las direcciones privadas correctas. Los archivos de configuración deben ser propiedad de root y legibles por orchguard.

```sshconfig
Host web01
    HostName 10.0.0.12
    User orchguard
    IdentityFile /var/lib/orchguard/web01
    IdentitiesOnly yes
    UserKnownHostsFile /etc/orquestrator-vps/known_hosts
```

5. Verificar con `sudo -u orchguard ssh -F /etc/orquestrator-vps/ssh_config -oStrictHostKeyChecking=yes web01 check`. Añadir el alias al inventario /etc/orquestrator-vps/inventory.json del principal. No se descubren destinos automáticamente.

```json
{"local":"check","web01":"check"}
```

## Habilitar parches

Tras comprobar el informe y disponer de una copia recuperable, ejecutar en el servidor elegido `sudo touch /etc/orquestrator-vps/allow-security-updates`. En el principal cambiar solo su valor de check a patch. La próxima ronda procesará los servidores en el orden escrito. El agente usa unattended-upgrade con el origen Ubuntu de seguridad de la versión instalada. Se respetan paquetes retenidos y se vuelve a consultar el inventario. Si falla un equipo, o tras parchear quedan paquetes pendientes o un reinicio requerido, los siguientes equipos se consultan sin aplicar cambios durante esa ronda. Antes de reintentar una operación interrumpida consultar los registros de APT.

Para revocar el permiso quitar el archivo allow-security-updates del equipo y devolverlo a check en el inventario. Para detener nuevas rondas ejecutar `sudo systemctl disable --now orquestrator-vps.timer` en el principal. No interrumpir dpkg durante una instalación.

## Panel

Después de la primera ronda, configurar VPS_REPORT_GID con el valor de `id -g orchguard` en el archivo .env del principal. Usar el complemento de Compose que monta exclusivamente el directorio de informes en lectura.

```sh
docker compose -f compose.yaml -f deploy/vps/compose.vps.yaml up -d --build
```

En el panel autenticado, abrir Seguridad de los VPS y consultar el último informe. La ruta GET /api/v1/vps/report requiere el token del propietario y marca como antiguos los informes con más de 30 horas. La sección aparece solo cuando VPS_REPORT_DIR está configurado. El panel no ejecuta comandos SSH.

## Avisos por paquete

El informe cruza los paquetes pendientes con los últimos 50 avisos publicados por Ubuntu para cada versión presente en la flota. Un aviso se vincula cuando identifica el paquete binario y la versión instalada es anterior a la corrección, con una actualización disponible que alcanza esa corrección. El panel muestra el enlace al aviso y sus identificadores CVE cuando están publicados.

El cruce es informativo y acotado a avisos recientes. Pueden faltar avisos anteriores, vulnerabilidades sin un parche disponible y paquetes que no aparecen en el repositorio estándar de seguridad. Si la API de Canonical no responde, el inventario APT sigue disponible. Tras actualizar el agente principal, reinstalá también el agente en los satélites para que reporten la versión de Ubuntu.

## Avisos en texto y voz

Instalá el agente desde una copia del repositorio en el VPS principal mediante el instalador de esta guía. Desde Windows, podés abrir la sesión SSH con PowerShell y ejecutar allí el instalador de Ubuntu. El panel se levanta con Compose, escucha en el puerto 3000 local de forma predeterminada y se puede abrir desde tu equipo mediante un túnel SSH al VPS.

El temporizador del agente funciona con el panel cerrado. Al iniciar sesión, el panel carga el último informe y busca uno nuevo cada minuto mientras está abierto. Si hay parches pendientes, muestra una solicitud en texto para revisarlos y aplicarlos. La app genera el mismo mensaje en español con eSpeak NG, incluido en la imagen. Para una ejecución sin contenedor, instalá el paquete espeak-ng en el sistema que ejecuta Node.js.

El botón **Escuchar aviso** reproduce el mensaje. **Activar avisos por voz** habilita también la lectura de avisos nuevos durante la sesión, cuando el navegador permite reproducir audio. La voz requiere que el panel permanezca abierto y autenticado. La reproducción es una notificación. La aplicación de parches sigue la política por servidor.

## Simular y aprobar desde el panel

Actualizá el agente principal y cada satélite con `sudo sh deploy/vps/install.sh primary` o `sudo sh deploy/vps/install.sh satellite`, respectivamente. Si el agente de parches ya estaba instalado, reinicialo con `sudo systemctl restart orquestrator-vps-patches.service` cuando esté inactivo. No detengas una instalación de APT en curso.

1. En el inventario del principal, configurá `"manual"` para los VPS que quieras aprobar desde el panel. El ciclo diario los sigue revisando sin instalar. Autorizá la instalación en cada equipo mediante el archivo local `/etc/orquestrator-vps/allow-security-updates`.
2. Levantá el panel con los dos complementos. El de acciones agrega acceso al socket local del agente. La configuración SSH, sudo y las claves permanecen en el host.

   ```sh
   docker compose -f compose.yaml -f deploy/vps/compose.vps.yaml -f deploy/vps/compose.vps-actions.yaml up -d --build
   ```

3. Generá un informe nuevo con el servicio diario para que el panel muestre los cambios de inventario. En **Seguridad de los VPS**, abrí **Revisar parches** para un equipo y pulsá **Simular actualizaciones**. Revisá las versiones antes de pulsar **Aprobar e instalar estas versiones**.

La aprobación dura 30 minutos y se consume una vez. El agente vuelve a consultar APT y compara las versiones del plan en ese VPS antes de instalar. Solo aplica actualizaciones de seguridad a paquetes ya instalados, con descarga autenticada. Si el conjunto cambia o las dependencias exigen cambios adicionales, la operación se detiene. Los paquetes retenidos quedan fuera. La instalación normal puede reiniciar servicios y el resultado indica si Ubuntu recomienda un reinicio del equipo.

El panel vuelve a consultar la operación hasta recibir su resultado. Podés reabrir la revisión para ver la última operación del servidor. Una operación interrumpida queda **sin confirmar** y requiere revisar el VPS antes de repetirla. Los registros se guardan en `/var/lib/orquestrator-vps-patches` del principal. El informe general se actualiza en la siguiente ronda. El resultado de la instalación muestra la verificación inmediata.

El modo `patch` continúa aplicando actualizaciones según su programación. Elegí `manual` para que la instalación dependa de aprobación. Revisá también cualquier política de actualización administrada fuera del orquestador.

## Historial y comprobación del piloto

El historial del panel muestra las operaciones por VPS, con la fecha de solicitud, aprobación y resultado cuando estén disponibles. Podés abrir un comprobante anterior para consultar sus versiones. Para aplicar un plan, la aprobación debe corresponder a la simulación más reciente del equipo.

Con el panel desplegado y un informe reciente, ejecutá desde el repositorio del VPS principal

```sh
npm run check:vps-pilot -- local
```

Reemplazá `local` por el alias de inventario para validar un satélite. El comando lee el token del entorno o de `.env` y usa `http://127.0.0.1:3000` salvo que configures `ORCHESTRATOR_URL`. Comprueba el informe, la política manual, la autorización local registrada y el acceso al historial. Solo hace consultas. Un resultado correcto permite iniciar una simulación desde el panel. Las versiones instaladas se verifican después de una aprobación explícita.

Reinstalá el agente antes de generar el informe del piloto. Las versiones anteriores del agente no registraban la autorización local de parches en el informe.
