# Código abierto y despliegue autónomo

La instalación de referencia usa el motor propio, PostgreSQL, Node.js y herramientas nativas de Ubuntu. Docker Engine y Compose pueden ejecutarse en Linux sin Docker Desktop. Las pruebas pueden ejecutarse localmente sin GitHub Actions. Los repositorios firmados de Ubuntu y los boletines necesitan conectividad o réplicas locales actualizadas. La cobertura gratuita depende de la versión y de los paquetes que mantiene la distribución.

## Control de dependencias

Ejecutar `npm run licenses` para resumir las licencias declaradas en package-lock.json. El control se incluye en `npm run check` y en CI. Incluye dependencias opcionales, de desarrollo y transitivas. Si falta una licencia o aparece una expresión nueva, revisar el texto del proyecto, sus obligaciones y compatibilidad antes de ampliar la lista en scripts/check-licenses.mjs. Una licencia nueva puede ser abierta aunque todavía no esté en la lista.

Este control revisa metadatos npm. Las imágenes, paquetes de Ubuntu, modelos y servicios externos requieren revisión adicional por versión. Conservar los avisos de copyright y licencias correspondientes al redistribuir.

## Opciones evaluadas

- [PatchMon Community](https://patchmon.net/open-source) ofrece autohospedaje y gestión de parches bajo [AGPLv3](https://github.com/PatchMon/PatchMon/blob/main/LICENSE). Revisar las obligaciones de publicación del código correspondiente al modificar el servicio y ofrecerlo por red.
- [Wazuh](https://github.com/wazuh/wazuh/blob/master/LICENSE) permite correlacionar inventarios con CVE. Sus componentes tienen licencias GPL y AGPL según versión. Verificar cada componente de la distribución elegida.
- [llama.cpp](https://github.com/ggml-org/llama.cpp/blob/master/LICENSE) usa MIT y ofrece un servidor local compatible con Chat Completions. La compatibilidad con las herramientas del orquestador debe probarse con el modelo elegido.

Estos productos son candidatos. El módulo de mantenimiento actual utiliza las herramientas de Ubuntu. Se puede acceder al modelo autohospedado desde el proceso local mediante una URL de loopback o desde otro host mediante HTTPS. Dentro de Compose, loopback identifica el propio contenedor.
