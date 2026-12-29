# Lumineria y SKlauncher

## Acceso con Microsoft

En **Iniciar sesión → Continuar con Microsoft**, el flujo de dispositivo abre el navegador. Copiá el código de la ventana de Lumineria, introducilo únicamente en Microsoft y autorizá la cuenta. Podés volver a abrir el navegador sin pedir otro código. Al cancelar, el launcher descarta las respuestas tardías.

Si ya autorizaste en el móvil y aparece un aviso de reintento, dejá la ventana abierta. Lumineria vuelve a consultar el mismo código hasta tres veces ante HTTP 500, 502, 503 o 504 mientras siga vigente. Si cerrás la ventana de acceso con la X, se cancela ese intento.

El acceso se renueva al jugar si queda un minuto o menos. Un error de red conserva la cuenta. Si el llavero rechaza el guardado, la sesión nueva queda disponible temporalmente. Al cambiar de cuenta o cerrar Lumineria tendrás que volver a autorizarla.

Para una distribución con registro propio, definí `LUMINERIA_MICROSOFT_CLIENT_ID` en el entorno **al compilar**. Es el identificador público de la aplicación. Si se omite, se mantiene el identificador anterior. Ante el rechazo del identificador en el flujo de dispositivo, Lumineria intenta la ventana de acceso heredada. La autorización del registro y los permisos de Minecraft requieren verificación real. Consultá el [flujo de dispositivo de Microsoft](https://learn.microsoft.com/es-es/entra/identity-platform/v2-oauth2-device-code).

## Cómo mover un pack

1. En **Nueva instancia**, usá **Crear** para elegir Minecraft y el cargador, **Archivo** para elegir un paquete o **Código** para canjear una invitación de Lumineria. Si ya existe la instancia, abrila directamente.
2. En **Shaders** y **Paquetes de recursos** buscá en Modrinth, importá ZIP o abrí la carpeta. Habilitar hace que el archivo esté disponible. Seleccioná los shaders y el orden de recursos dentro de Minecraft.
3. En **Crear modpack**, elegí los archivos. Sin archivos se exportan las versiones de Minecraft y el cargador. Las configuraciones se dejan desmarcadas. Revisalas antes de compartirlas.
4. Marcá los mods exclusivos de cliente. Si activás la consulta a Modrinth, se envían las firmas SHA-512 de los JAR y ZIP seleccionados para identificar las descargas. Para una copia local sin conexión, desmarcá la consulta y autorizá incluir los archivos que podés compartir. Elegí un nombre de archivo nuevo.
5. Para un servidor, usá **Descubrir → Importar .mrpack o .skpack** en un Manager y agente actualizados. El envío incluye el índice y las configuraciones admitidas de `config/`. El agente respeta los archivos existentes, omite los mods desactivados y requiere que Minecraft y el tipo de cargador coincidan. Los JAR incrustados sin enlace de Modrinth quedan fuera.

| Formato | Launcher | Manager y agente |
|---|---|---|
| Modrinth .mrpack | Importación y exportación. Sin Quilt en el launcher | Importación de enlaces de Modrinth y configuraciones |
| SKlauncher .skpack v1 | Importación con descargas de Modrinth y cargadores compatibles | Importación a través del mismo lector |
| CurseForge ZIP | Manifiesto y archivos incluidos. Descargas manuales en `descargas-curseforge.txt` | Sin importador directo |
| MultiMC ZIP | Versión, cargador y archivos compatibles de la instancia | Sin importador directo |

El archivo de entrada admite hasta 512 MiB. El Manager reduce el envío al índice y hasta 32 MiB de configuraciones descomprimidas. La transferencia comprimida al agente admite hasta 40 MiB. La instalación de Forge consulta la lista de versiones y puede requerir red.

## Mantener una instancia

En Mods, Shaders y Paquetes de recursos, filtrá y seleccioná archivos para copiarlos, habilitarlos, deshabilitarlos o eliminarlos. Revisá el contador de seleccionados ocultos antes de confirmar. La copia conserva el origen y omite duplicados. Para mods de CurseForge, abrí la búsqueda web y descargá el JAR correspondiente a tu versión de Minecraft y cargador. Importalo desde Mods. La lectura del descriptor del JAR no garantiza compatibilidad.

En una instancia propia, cerrá el juego y elegí **Reparar o actualizar**. Para una instalación antigua sin inventario, usá **Desde archivo** con el paquete original. Revisá los conflictos en la vista previa. Las actualizaciones requieren la misma versión de Minecraft y del cargador. Los perfiles gestionados por el estudio o Packwiz conservan su propio sistema de sincronización.

**Verificar y reparar** usa copias locales verificadas. **Volver a la versión anterior** recupera la entrega previa del pack. Reservá espacio para ambas copias y los archivos temporales. Conservá las carpetas ocultas `.lumineria-pack` y `.lumineria-previous`. Hacé una copia independiente de tus mundos y archivos personales.

## Comparación y prioridades

La inspección estática de SKlauncher 4.0.59 identificó nombres de funciones y textos de interfaz. La tabla describe esos indicios y el código de Lumineria. No se ejecutó el AppImage.

| Evidencia en SKlauncher | Lumineria | Próximo paso propuesto |
|---|---|---|
| `login_browser_hint`, `login_error_rate_limited` | Navegador para código de dispositivo, cancelación y errores por servicio | Alta. Validar cuentas reales en Linux y Windows |
| `repairModpackInstance` | Reparación local por archivo | Probar con disco lleno |
| `previewModpackUpdate`, `applyModpackUpdate` | Vista previa y reversión de packs importados | Probar cortes de descarga |
| `content_bulk_copy`, `content_bulk_disable` | Gestión por lotes y copia entre instancias | Comprobar en Windows |
| `import_modpack_format_curseforge`, `import_modpack_format_mmc` | Conversión de ZIP probada con ejemplos sintéticos | Verificar ZIP reales de ambos formatos |

Se comprobó localmente un SKpack de Forge 47.4.32 para Minecraft 1.20.1 con 25 mods. La prueba leyó y transformó el índice y filtró las configuraciones sin publicar archivos ni ejecutar el juego. No se encontró una muestra local de CurseForge para la prueba comparativa.

## Compartir con un código temporal

1. En la instancia elegí **Crear modpack**. Escribí una versión, por ejemplo `1.2.0`. Marcá los archivos de cliente y usá enlaces de Modrinth para reducir el tamaño. Autorizá incluir solo los JAR locales que tengas permiso de distribuir. Revisá el contenido de las configuraciones antes de incluirlas. El filtro de nombres no puede detectar todas las credenciales.
2. En el Manager conectado, entrá en **Publicar → Compartir un .mrpack por código**. Elegí el plazo y los canjes, pulsá **Elegir archivo y compartir** y seleccioná el archivo guardado. El código se selecciona para copiarlo. Guardalo para consultar los canjes o revocarlo. La operación comparte una copia independiente del paquete de cliente. El servidor de juego conserva su configuración.
3. En el otro launcher, elegí **Nueva instancia → Importar por código**. Revisá el origen y la lista antes de instalar. Los mods ejecutan código. Aceptá únicamente paquetes de confianza.
4. Para actualizar una instancia compatible, exportá otra versión, generá un código nuevo y usá **Reparar o actualizar → Actualizar por código**. Revisá los cambios antes de confirmar. Si cambia Minecraft o el cargador, creá una instancia nueva.

El [servidor web del agente](manager-README.md) debe estar activo y accesible por HTTPS. El launcher usa `https://lumineria.duckdns.org` por defecto. Para otro servidor, definí `LUMINERIA_INVITE_ORIGIN` con el origen HTTPS de confianza antes de abrir el launcher. Solo el agente que emitió el código puede canjearlo. GitHub Pages por sí solo no admite esta función.

Cada archivo tiene un límite de 40 MiB. El agente guarda las invitaciones hasta siete días en `.invitaciones`, fuera de la web pública. Reiniciar conserva el vencimiento y los canjes restantes. Hay un máximo de 500 invitaciones y 256 MiB de paquetes activos por agente. El canje cuenta al iniciar la entrega, incluso si después se cancela o se interrumpe la instalación. Revocar impide nuevos canjes. Los jugadores conservan sus copias descargadas.

## Apariencia

Abrí **Apariencia** o pulsá el personaje en la pantalla de inicio. Elegí una miniatura de capa para ver la espalda y activá **Vista previa con élitros** para probar el diseño. El visor admite zoom, giro y animación. Elegir un diseño no cambia el perfil. **Aplicar capa**, **Aplicar skin** y **Restablecer** requieren confirmación y una sesión Microsoft guardada y vigente.

La galería de skins se conserva localmente por cuenta. El visor utiliza skinview3d 3.4.2 empaquetado localmente para mostrar las dos capas del modelo, las capas equipables y los élitros. Las licencias están en `apps/launcher/src/assets/vendor`. Si falta WebGL, se muestra una vista frontal en 2D. Los temas del launcher se eligen al pie de la ventana.

**Ely.by** permite consultar una skin pública por nombre y abrir su web. La consulta envía el nombre que introduzcas a ese servicio. La autenticación con Ely.by y la distribución de texturas en el juego requieren integración adicional.

## Mundos, capturas y Discord

En una instancia propia sin sincronización Packwiz, abrí **Mundos y capturas**. Cerrá Minecraft antes de modificar archivos. Las copias se guardan en `world-backups` por instancia. Al restaurar se crea otra carpeta de mundo. Los paquetes de datos ZIP deben incluir `pack.mcmeta` en la raíz. Verificá su compatibilidad con tu versión de Minecraft. Las notas se guardan en el dispositivo y no se exportan.

En **Ajustes → Discord Rich Presence**, elegí actividad oculta, básica o detallada antes de iniciar el juego. La básica muestra instancia, versión y duración. La detallada usa eventos reconocidos del registro de vanilla o, con LumineriaMod, el estado comunicado por el cliente. Los formatos desconocidos conservan la actividad genérica. En modo detallado, ambas opciones de servidor están activadas por defecto. **Compartir nombre del servidor** muestra Hypixel o el dominio detectado. **Consultar logo y jugadores en MCStatus** comparte dominio y puerto con ese servicio al conectar y cada 60 segundos mientras la conexión siga detectada. Hypixel tiene respaldo en mcsrvstat.us. El launcher conserva la referencia al logo durante la partida y usa su URL de imagen en Discord. La cifra representa el total anunciado por la red en esa consulta. Las direcciones IP y los nombres locales habituales se omiten. El tiempo de las tarjetas se acumula al cerrar partidas iniciadas con esta versión del launcher.

## Puente de eventos y compatibilidad

La presencia básica en Discord la gestiona el launcher mientras el juego está abierto. La opción de puente pertenece al pack publicado para cada evento. El servidor sigue tomando las decisiones de autenticación. Exigir el puente en Lumineria solo controla el arranque desde este cliente. Otros clientes y versiones antiguas pueden omitir esa comprobación.

1. En LumineriaMod ejecutá la compilación de Gradle en 1.20.1 y 1.21.1. Desde la raíz de ese repositorio, ejecutá `python3 scripts/verify_bridge.py puentes` con Python 3.11 o posterior.
2. Copiá las variantes verificadas a `puentes/` en la raíz privada del agente, junto a `lumineria_database/`. Usá solo compilaciones de confianza. El agente comprueba el descriptor y el launcher coteja el SHA-256 del catálogo. En Fabric incluí Fabric API en el pack.
3. En el Manager abrí la publicación del pack y elegí **Puente de eventos**. **Conservar configuración** mantiene la política anterior. **Opcional** pregunta al jugar. **Obligatorio** comprueba la variante antes de preparar Minecraft. **Desactivado** retira el JAR gestionado al jugar. Los JAR agregados a mano se mantienen. Si hay dos copias, revisá la carpeta de mods.
4. Usá HTTPS para el catálogo y los archivos. El puente se sirve desde `images/puente-<sha256>.jar` junto a las portadas. La caché local permite volver a jugar con la misma versión. Actualizá el agente y el Manager si el selector está deshabilitado.

### Arranques locales comprobados

| Minecraft | Cargador | Sin puente | Con puente |
| --- | --- | --- | --- |
| 1.21.1 | Vanilla | 2 | No corresponde |
| 1.20.1 | Fabric 0.16.14 | 2 | 2 |
| 1.21.1 | Fabric 0.19.5 | 2 | 2 |
| 1.20.1 | Forge 47.4.21 | 2 | 2 |
| 1.21.1 | NeoForge 21.1.267 | 2 | 2 |

Cada prueba utilizó una cuenta local temporal en Linux y comprobó la carga del atlas gráfico y la continuidad del proceso durante cuatro segundos. La segunda tanda repitió además los dos arranques de Vanilla. Queda comprobar la conexión a un servidor de eventos y la presencia visible en Discord de escritorio.

Las instalaciones leen la versión de Java del manifiesto resuelto. En perfiles antiguos sin `java_auto`, el launcher interpreta como automática una versión ausente o igual a la recomendación histórica. Para mantener una elección manual idéntica a esa recomendación, el perfil debe indicar `java_auto: false`.


## Exportar y compartir

Al terminar la exportación, **Abrir carpeta** muestra el directorio del último archivo guardado. El resumen distingue los archivos incluidos en el paquete de los que se descargarán al instalarlo.

En el Manager, abrí **Publicar → Compartir un .mrpack por código**. Elegí la duración y la cantidad de canjes antes de seleccionar el archivo. Usá **Copiar código** para compartir la invitación. **Consultar** actualiza los usos y el tiempo restante.

En el launcher, abrí **Nueva instancia → Código** y pegá la invitación. **Canjear y revisar** consume un uso al iniciar la descarga. Podés revisar el paquete antes de instalar. Para un ZIP de CurseForge, usá **Archivo**.

## Biblioteca del Manager

1. Elegí «Crear modpack» para trabajar sin servidor. Configurá Minecraft y el cargador y agregá los mods.
2. Para distribuirlo por el catálogo, marcá «Mostrar en el catálogo del launcher al publicar» y revisá destino, versión y cambios antes de confirmar. La casilla indica la intención para esa publicación. Retirar el pack conserva el proyecto local y no revoca copias descargadas ni vuelve privado el historial de un repositorio público.
3. Para compartir sin catálogo, exportá un archivo .mrpack o generá un código temporal con un agente HTTPS accesible. La exportación incluye contenido de cliente de mods, recursos y shaders de primer nivel. Revisá las configuraciones personalizadas por separado. El código sirve para importar el pack, no para entrar a la red.
4. «Crear servidor desde el pack» toma una copia independiente. Actualizar el pack después no modifica los servidores existentes. Antes de actualizar un servidor, respaldá el mundo y probá el cambio en una copia.
5. En «Jugar juntos», elegí LAN en la misma red o configurá [Tailscale](https://tailscale.com/pricing) o [ZeroTier](https://www.zerotier.com/pricing/) en cada equipo. Compartí la IP privada y el puerto con los invitados. Para sesiones con autenticación oficial, consultá [Essential](https://essential.gg/wiki/essential-network-error) o [e4mc](https://modrinth.com/mod/e4mc). Este último expone una dirección pública temporal.
6. Para grupos mixtos, configurá el servidor privado con una versión compatible de LumineriaMod y comprobá el registro local y la verificación de cuentas Microsoft antes de abrir la partida. La red privada controla el acceso a la red y el servidor controla la identidad. El Manager conserva la autenticación oficial por defecto.

## Puertos y cuotas del Manager

Al crear o editar un servidor podés repetir un puerto. El aviso identifica los demás proyectos que comparten ese puerto. Detené el servidor activo antes de iniciar otro desde el agente. El control cubre los servidores registrados en ese agente. Un proceso ajeno aún puede ocupar el puerto del sistema.

En la pestaña de publicación para GitHub, el indicador suma los archivos de `_jars/` y los archivos locales `.jar` y `.zip` de cada pack. Las referencias externas de Packwiz no consumen esta cuota. Podés ajustar los límites con enteros positivos en el entorno del agente y reiniciarlo.

| Variable | Valor inicial en MiB |
| --- | ---: |
| `LUM_GITHUB_FILE_MIB` | 10 |
| `LUM_GITHUB_PACK_MIB` | 30 |

El agente conserva además un tope de 95 MiB por archivo de GitHub. Los límites se aplican al publicar y permiten seguir editando localmente. Cada publicación comprueba solo los archivos que va a enviar. Las cuotas por pack no limitan el tamaño combinado de varios packs, el historial ni el tráfico. Usá un repositorio dedicado para el catálogo.

### Publicar entre varias personas

#### Entrar con GitHub

Descargá el Manager de la [release `manager`](https://github.com/Duk3lo/lumineria_launcher/releases/tag/manager), abrilo y pulsá **Conectar con GitHub** en la primera pantalla. El Manager inicia el agente, elige el repositorio que ya tiene web y trae lo publicado. Si hay varios o ninguno, abre **Publicación** para elegir:

1. En **Publicación** pulsá **Conectar con GitHub** y escribí el código en la página que se abre.
2. Quien administra la organización pulsa una vez **Dar permiso a mi organización** y elige el repositorio en GitHub. Las demás personas necesitan permiso de escritura en ese repositorio.
3. Elegí el repositorio y pulsá **Publicar aquí**. No hace falta instalar GitHub CLI ni crear tokens.

La sesión se guarda en el llavero del sistema. El acceso vence a las 8 horas y el Manager lo renueva solo en los agentes donde pulsaste **Publicar aquí**. Al desconectar, los agentes conservan el último acceso hasta que venza.

El Client ID de la GitHub App está en `CLIENT_ID` (`apps/manager/src-tauri/src/core/github.rs`). La App debe llamarse `lumineria-manager`, tener **Device Flow** activado, ser pública y pedir solo **Contents** y **Actions** con lectura y escritura. No uses ni guardes un client secret.

#### Cómo se combinan los cambios

Cada publicación agrega un commit que solo cambia su pack, el catálogo y las imágenes. Los packs de otras personas no se tocan y el historial permite recuperar una versión anterior.

El Manager conectado revisa el repositorio cada dos minutos y trae los packs nuevos y los cambios ajenos. **Traer lo publicado** lo hace al momento y recupera también los packs que borraste de tu equipo. Tus cambios sin publicar se conservan. Si otra persona publicó el mismo archivo que cambiaste, queda la versión publicada y la tuya va a la papelera. Un pack retirado del catálogo conserva la copia local. Si dos personas publican a la vez, la segunda recibe un aviso y debe reintentar.

Los cambios de versión de Minecraft o del cargador no se aplican a proyectos con servidor: el Manager avisa para que actualices el servidor.

Para jugar sin publicar, elegí «Exportar o compartir sin GitHub». El archivo comprimido admite hasta 40 MiB. Los códigos guardan una copia en el agente con hasta 256 MiB compartidos y 500 invitaciones. Requieren HTTPS accesible para el canje remoto. El límite de usos y el vencimiento solo afectan a futuras descargas.

### Publicar una versión del Manager

Subí `version` en `apps/manager/src-tauri/tauri.conf.json` y lanzá el flujo **Release Lumineria Manager** desde Actions o con una etiqueta `manager-v…`. Cada versión queda como prerelease para no interferir con el actualizador del launcher, que lee la última release. Al terminar, el flujo renueva los enlaces fijos de la release `manager`, de donde se actualizan los Managers instalados.

## Cambiar el tipo de instancia

Abrí la instancia en Biblioteca, detené el servidor si está activo y elegí el destino en **Tipo de instancia**. Requiere un agente que anuncie `project_modes` y un cargador Fabric, Forge o NeoForge.

- **Solo modpack** desactiva el arranque desde el agente y conserva el motor, los mundos, los ajustes y las copias. Para recuperarlo elegí un modo con servidor y pulsá **Reactivar servidor**. Verificá los mods antes de iniciar si editaste el pack mientras estaba desactivado.
- **Modpack + servidor** aparece en ambos filtros. Si es la primera instalación, pulsá **Añadir servidor** y revisá puerto, RAM y ejecución. Se usa la versión del pack y se conserva su identificador. Para crear otra instancia con su propio identificador, usá **Crear servidor independiente** desde el modpack.
- **Solo servidor** conserva el contenido de Packwiz y oculta la publicación de la ficha. Volvé a habilitar el modpack para gestionarla. Los cambios de tipo conservan el catálogo publicado.

Al habilitar un modpack en un servidor se usa el contenido de Packwiz. Si el servidor no tenía manifiesto, se prepara un pack inicial. Revisá en Mods cuáles son de cliente, comunes o exclusivos de servidor y añadí manualmente los archivos sueltos que quieras distribuir. Los mundos y secretos del servidor quedan fuera del pack. Una carpeta Packwiz con archivos sin manifiesto requiere revisión antes de convertir.

## Mods de una organización de GitHub

En el Manager, abrí el modpack y buscá **Mods de tu estudio** en la pestaña de mods. La primera vez escribí la organización de GitHub, o `cuenta/repositorio` para un mod suelto, y pulsá **Añadir estudio**. Si el equipo no tiene sesión, **Iniciar sesión en GitHub** muestra un código para escribir en la web de GitHub. La sesión se guarda en el llavero del sistema y determina qué repositorios podés ver.

La lista muestra los JAR de las releases publicadas y propone la última versión de cada mod. Desmarcá los que no quieras: la elección se recuerda por pack en ese equipo. El pack cambia al pulsar **Aplicar cambios al modpack**. Una actualización añade el JAR nuevo y después quita el anterior.

**Incluir y actualizar automáticamente** viene activado y se puede apagar en cada modpack. Al abrir el Manager, y cada 5 minutos, revisa todos los modpacks: incluye los mods nuevos del estudio y aplica las versiones nuevas, también si se vuelve a subir un JAR con el mismo nombre y otro contenido. Un mod nuevo solo se incluye si su JAR declara el cargador del pack y no declara otra versión de Minecraft. Lo que desmarques o quites del pack no vuelve solo. Nunca publica: cuando hay algo sin publicar, la tarjeta del modpack en la **Biblioteca** muestra **Publicar cambios**.

En esa misma tarjeta, **Destacar** elige el pack que se ve en «Jugar ahora» y **Marca** abre el editor del estudio para ese modpack. Un pack sin marca propia usa la general.

En el launcher, los mods de una organización enlazan a la página de la organización en GitHub. Si borrás la copia pública de un mod que también está en un repositorio privado, el Manager guarda el JAR en el pack en la siguiente revisión. Publicá después para que los jugadores lo descarguen de ahí.

Si a un mod privado le falta su archivo, el Manager lo repone al abrir el pack aunque esta opción esté apagada, y no se puede publicar hasta que esté completo. Si una release trae varios JAR del mismo mod, y más de uno sirve para el pack, elegí la variante a mano.

Una release pública añade una referencia al JAR. Para una release privada, el Manager pide confirmación y envía una copia del JAR al agente. Los jugadores podrán descargar esa copia cuando publiques el pack. La importación privada admite hasta 30 MiB por JAR y la publicación aplica las cuotas del destino. Usá el JAR de distribución correspondiente al cargador y a la versión de Minecraft.

En una instancia individual, abrí **Crear modpack**. Junto a cada mod seleccionado podés pegar la URL pública de descarga del mismo JAR en GitHub Releases, GitLab o el CDN de Modrinth. Lumineria calcula SHA-1 y SHA-512 del archivo local y escribe el enlace en el índice del paquete. Al instalar, el launcher verifica los bytes descargados. El enlace debe acabar en `.jar` y funcionar sin iniciar sesión. El importador de archivos del Manager sigue admitiendo referencias de Modrinth. Para añadir un JAR de GitHub al Manager, usá **Mods de tu estudio** o **Buscar o añadir**.

### Compilar varios repositorios

El flujo **Compilar mods del estudio** de GitHub Actions admite una matriz de repositorios. Instalalo en el repositorio de distribución del estudio y abrí **Actions → Compilar mods del estudio → Run workflow**. Para leer código privado, configurá allí el secreto `STUDIO_REPOS_READ` con lectura de contenido de los proyectos seleccionados. Las compilaciones se ejecutan en GitHub. Cada proyecto indica el commit completo, Java, tarea de Gradle y patrón de los JAR de distribución.

Ejemplo para el campo **proyectos** con dos variantes del mismo mod. Sustituí el repositorio y ambas revisiones por valores del estudio.

```json
[
  {"repo":"mi-mod","ref":"SHA_COMPLETO","java":"21","tarea":":fabric:build","jars":"fabric/build/libs/*.jar"},
  {"repo":"mi-mod","ref":"SHA_COMPLETO","java":"21","tarea":":neoforge:build","jars":"neoforge/build/libs/*.jar"}
]
```

Para un proyecto de un módulo usá `build` y `build/libs/*.jar`. Si el repositorio carece de `gradlew`, agregá el campo `gradle` con la versión del proyecto. Elegí el patrón del JAR jugable cuando Gradle produzca varias salidas. Para repetir la misma selección guardá el JSON en la variable de Actions `STUDIO_BUILD_MATRIX` y dejá vacío el campo **proyectos**. Desde **Mi estudio**, seleccioná el repositorio donde instalaste el flujo y pulsá **Compilar la matriz en este repositorio** para ejecutar esa selección. Tu cuenta necesita permiso de escritura en Actions. Cada entrada genera un artefacto. Si indicás una **etiqueta**, el flujo además prepara una release en borrador en el repositorio de distribución. Revisá los archivos y publicá la release para que aparezca en el Manager. Los artefactos de Actions tienen la visibilidad del repositorio donde corre el flujo.

### Estructura de archivos iniciales

En **Subir custom → Carpeta**, elegí el destino inicial o usá **Carpeta personalizada** para subdirectorios. El launcher aplica el árbol una vez después de sincronizar el pack.

| Ruta en el pack | Destino en la instancia |
|---|---|
| `lumineria-defaults/options.txt` | `options.txt`, mezcla las claves indicadas |
| `lumineria-defaults/notas.txt` | `notas.txt` |
| `lumineria-defaults/config/estudio/ajustes.toml` | `config/estudio/ajustes.toml` |
| `lumineria-defaults/shaderpacks/luz.zip` | `shaderpacks/luz.zip` |
| `lumineria-defaults/resourcepacks/texturas.zip` | `resourcepacks/texturas.zip` |

La raíz y `config/` admiten archivos de texto y configuración. Las carpetas de shaders y recursos admiten ZIP. El launcher conserva los archivos de destino existentes, con la mezcla especial de `options.txt`. Después de la instalación inicial, el jugador puede modificar o eliminar esos archivos.
