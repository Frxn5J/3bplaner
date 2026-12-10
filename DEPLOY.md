# Despliegue en Coolify

La app son dos contenedores definidos en `docker-compose.yml`:

| Servicio | Qué es | Puerto |
|---|---|---|
| `frontend` | La app (nginx). También reenvía `/api` al backend. | 80 |
| `backend` | El servidor en Rust y su base de datos SQLite. | 3100, solo interno |

Todo se sirve desde **un solo dominio**: la app llama a `/api/...` y nginx lo manda al backend. Por eso no hace falta configurar CORS ni una segunda dirección.

## Pasos

1. Sube el proyecto a un repositorio de Git (GitHub, GitLab, etc.). La carpeta raíz debe contener `docker-compose.yml`, `backend/` y `frontend/`.
2. En Coolify: **Projects → tu proyecto → New Resource → Docker Compose** y elige el repositorio.
3. En **Build Pack** deja *Docker Compose* y en **Docker Compose Location** `/docker-compose.yml`.
4. Abre el servicio **`frontend`** y en **Domains** escribe tu dominio con `https://`, por ejemplo `https://tuapp.com:80`. El `:80` le dice a Coolify a qué puerto del contenedor mandar el tráfico.
5. **No pongas dominio al servicio `backend`.** Debe quedar sin acceso desde fuera (ver "Por qué importa" abajo).
6. Pulsa **Deploy**. La primera vez tarda varios minutos porque compila el backend.

Coolify pone el certificado HTTPS solo (Let's Encrypt), siempre que el dominio apunte a tu servidor.

## Después del primer despliegue

- El backend descarga el catálogo al arrancar. Tarda cerca de 20 segundos, y después se repite cada 3 horas. Comprueba `https://tudominio/api/status`: debe mostrar `"status":"ok"` y unos 580 productos.
- La base de datos vive en el volumen `backend-data`. Coolify lo conserva entre despliegues. **Respáldalo** (Coolify permite programar respaldos de volúmenes) porque ahí están las recetas de la comunidad.
- Prueba la PWA desde un iPhone con Safari: Compartir → Añadir a pantalla de inicio.

## Por qué importa que el backend no tenga dominio

`TRUST_PROXY=1` hace que el backend crea en la cabecera `X-Real-IP` para saber quién publica (el límite es de 5 recetas por hora por visitante). nginx siempre sobrescribe esa cabecera, así que nadie puede falsearla, **pero solo si todo el tráfico pasa por nginx**. Si le das al backend un dominio o un puerto público, cualquiera podría saltarse el límite poniendo la cabecera que quiera.

## Cómo se protegen los precios reportados

Los precios que da la comunidad alimentan el "Total estimado", así que reportarlos tiene varias barreras. No hay nada que configurar: funcionan solas, sin cuentas, sin dominio y sin servicios externos.

- **Prueba de trabajo (estilo Altcha).** Antes de enviar un precio, el teléfono resuelve un pequeño cálculo (de uno a tres segundos, mientras la persona escribe). Cada prueba vale una sola vez, unos 5 minutos y solo desde la misma conexión. Encarece los scripts, pero no los detiene: un programa hecho a propósito lo resuelve rápido.
- **Personas distintas, no tokens.** Para que un rango se publique, las personas que lo respaldan deben venir de direcciones de red distintas **y** de navegadores distintos (huella del dispositivo: pantalla, gráficos, idioma…). Cambiar solo la IP (una VPN) o solo el navegador sigue contando como una persona.
- **Una huella no es una persona.** Dos teléfonos del mismo modelo, versión y configuración pueden dar la misma huella y contar como uno. Y quien llame a la API sin la app puede inventar huellas. Por eso es una capa más, no la defensa principal.
- **Rangos que se retiran.** Si quienes respaldan un rango cambian su precio y quedan menos de 3 personas, el rango se quita.

Las claves se generan al arrancar el servidor, así que reiniciar anula las pruebas pendientes (la app pide otra sola).

**Aviso de privacidad:** la huella se guarda como un hash, no el dato original, pero sigue siendo un identificador del dispositivo. Si publicas la app, menciónalo en tu aviso de privacidad.

## Abusos al publicar recetas y cómo revisarlos

**Lo que se hace solo:**
- Publicar pide la misma prueba de trabajo y huella que los precios.
- Límites: 5 recetas por hora por conexión, 10 al día por dispositivo y 500 al día para toda la comunidad.
- Se rechazan enlaces, correos, usuarios (`@`), teléfonos (8 o más dígitos) y una lista corta de insultos. Se quitan los caracteres invisibles.
- No se acepta dos veces la misma receta (mismo nombre e ingredientes). Las fotos deben ser JPEG completos de entre 16 y 4096 píxeles por lado.
- Cada receta de la comunidad tiene un botón **Reportar**. Cuando **3 personas distintas** (conexiones y navegadores distintos) la reportan, se oculta para todos hasta que tú la revises.

**Revisión (la haces tú):**
1. En Coolify, define la variable `ADMIN_TOKEN` con una clave larga (20 caracteres o más) y redespliega. Sin ella no existe la página de revisión.
2. Abre `https://tudominio/api/admin` e ingresa la clave.
3. Verás las recetas reportadas u ocultas, con su foto, ingredientes y motivos. Para cada una:
   - **Dejar visible:** descarta los reportes. Para ocultarla de nuevo hacen falta 3 reportes nuevos.
   - **Eliminar:** la borra.
   - **Bloquear dispositivo y eliminar todo lo suyo:** borra lo que ese dispositivo publicó y le impide publicar. Se bloquea por su token y por su navegador en esa conexión (no a todos los teléfonos del mismo modelo). Se deshace desde la misma página, en "Dispositivos bloqueados".

Revisa los reportes de vez en cuando: una receta oculta solo vuelve si tú la dejas visible. Quien quiera volver tras un bloqueo puede borrar los datos del navegador y cambiar de conexión: no hay cuentas, así que el bloqueo frena pero no es definitivo.

## Revisión de fotos (OpenAI)

Cada foto se envía a la API de moderación de OpenAI (`omni-moderation-latest`, gratuita) **antes** de publicarse. Si la marca como inapropiada, la receta no se publica y quien la envió ve un mensaje.

1. Crea una clave en <https://platform.openai.com/api-keys>.
2. En Coolify, define `OPENAI_API_KEY` y redespliega.

Cómo se comporta:
- **Sin clave, las fotos no se aceptan** (las recetas sin foto siguen funcionando). Es intencional: ninguna foto se publica sin haberse revisado.
- **Si OpenAI no responde**, la receta con foto no se publica y la persona ve "No pudimos revisar la foto en este momento". Las recetas sin foto no se afectan.
- Solo se envía la imagen: ni el texto, ni el autor, ni nada que identifique a quien la subió. Lo que OpenAI guarda de lo que recibe no lo dice esa página; revisa sus políticas de datos y menciónalo en tu aviso de privacidad (la app ya avisa al usuario antes de publicar una foto).
- Para trabajar en local sin clave, puedes poner `PHOTO_CHECK=off` y las fotos se aceptarán sin revisar. No lo uses en producción.

**Lo que no cubre.** En imágenes, este modelo evalúa contenido sexual, violencia, violencia gráfica y autolesiones. **No evalúa contenido sexual con menores, símbolos de odio ni actividades ilegales en imágenes**, y OpenAI pide no enviarle material sospechoso de ese tipo. Un resultado limpio no garantiza que la foto sea aceptable. Por eso siguen importando los reportes y tu revisión.

## Datos de ejemplo (para ver la app con contenido)

**En la comunidad (servidor).** Pon `SEED_DEMO=1` y arranca el backend: si la comunidad está **vacía**, agrega 8 recetas de ejemplo con pasos, me gusta y vistas distintas (para probar los filtros de nuevas, más vistas y más gustadas). Si ya hay recetas, no toca nada. Se reconocen porque pertenecen a un dispositivo inventado, y para quitarlas pon `SEED_DEMO=clear` y reinicia: borra solo esas, no las de personas reales. Las recetas de ejemplo no llevan foto (se ve el 🍽️), y si el catálogo ya está cargado, cada una incluye también un producto real. Para que nadie las confunda con recetas de verdad, todas llevan "(ejemplo)" en el nombre y "Autor de ejemplo" como autor: los nombres, los me gusta y las vistas que se ven en ellas son inventados.

No lo dejes puesto en producción: publicaría recetas falsas en tu comunidad. Quítalo después de mirar.

**En tu teléfono o navegador.** Con la app en desarrollo (`npm run dev`), en Configuración aparece "Datos de ejemplo": carga recetas con pasos, dos de ellas en "De la semana" con su lista de compras, y una marcada como "de la comunidad" (solo para ver cómo luce; no viene de la comunidad). Todas llevan "(ejemplo)" en el nombre. También se quitan desde ahí. En la versión de producción ese bloque no aparece, salvo que la construyas con `VITE_DEMO=1`.

## Excluir ingredientes

En Comunidad, el botón **🚫 Excluir ingredientes** abre una ventana donde eliges lo que no quieres ver, con los mismos selectores que al armar una receta: **＋ Producto** (del catálogo) y **＋ Verdura / otro** (la lista de verduras, frutas y despensa, o un ingrediente que escribas). Lo elegido se muestra como fichas bajo la búsqueda y se quita con un toque en su ✕.

- **Productos:** se descartan por su identificador, así que solo desaparecen las recetas que usan ese producto exacto. Hasta 30.
- **Verduras y otros:** se descartan por nombre. Basta con que el nombre de un ingrediente contenga la palabra, sin importar mayúsculas ni acentos (`jalapeno` encuentra "Jalapeño"), y también se aplica a los productos del catálogo que tengan esa palabra. Hasta 10.

## Irrepetibles

En Comunidad hay una pestaña **Irrepetibles** para las ofertas de la sección Los irrepetibles de la tienda, que son productos que no aparecen en el catálogo. Las publica la comunidad.

**Publicar.** Hacen falta tres cosas: **foto** (obligatoria), **descripción** (de 8 a 400 caracteres) y **precio**.

**"Yo también lo vi".** Cualquier otra persona puede decir que también vio la oferta. Entonces elige entre "al mismo precio" o "a otro precio" y escribe cuál. Puede cambiar su respuesta o quitarla.

**El precio que se muestra.** Se calcula con la misma regla que los productos del catálogo:
- El precio publicado cuenta como el primero, y cada respuesta suma otro.
- Con **3 personas distintas** (conexión y navegador distintos) y precios parecidos (hasta 20 % de diferencia entre el más bajo y el más alto) se forma un **rango**.
- Un rango nuevo lo reemplaza cuando **5 personas** coinciden en precios más altos o más bajos.
- Si un rango se queda con menos de 3 personas que lo respalden, se retira.
- **Mientras no haya rango, se muestra el precio que se publicó.**

**Protecciones.** Son las mismas que las de las recetas: prueba de trabajo y huella al publicar y al responder, límites (5 ofertas por hora por conexión, 10 al día por dispositivo y 300 al día en total), filtro de enlaces, correos, teléfonos e insultos, y no se acepta la misma foto dos veces. La foto pasa por la revisión de OpenAI antes de publicarse. Cada oferta tiene el botón **Reportar**, y con 3 personas distintas se oculta hasta que la revises en `/api/admin`, en la sección "Irrepetibles reportados u ocultos". Bloquear un dispositivo desde ahí borra también todo lo que publicó.

**Cosas a tener en cuenta:**
- **Sin `OPENAI_API_KEY` no se puede publicar ninguna oferta**, porque la foto es obligatoria y sin clave no se aceptan fotos.
- Las ofertas **no caducan**: una oferta que ya terminó en la tienda sigue apareciendo hasta que su autor la borre o tú la elimines.
- No hay datos de ejemplo para esta pestaña, porque cada oferta necesita una foto real.

## Variables del backend

Ya vienen con valores correctos en el compose. Solo cámbialas si sabes por qué.

| Variable | Valor en el compose | Para qué |
|---|---|---|
| `HOST` | `0.0.0.0` (en el Dockerfile) | Que nginx pueda llegar al backend. En tu equipo es `127.0.0.1`. |
| `PORT` | `3100` | Puerto interno. Si lo cambias, cambia también `nginx.conf`. |
| `DATABASE_PATH` | `/data/3bplaner.db` | Dónde se guarda la base. Debe estar dentro del volumen. |
| `TRUST_PROXY` | `1` | Ver arriba. |
| `ADMIN_TOKEN` | vacía | Clave de la página de revisión `/api/admin` (20 caracteres o más). Vacía: no hay página. |
| `OPENAI_API_KEY` | vacía | Clave para revisar las fotos antes de publicarlas. Vacía: no se aceptan fotos. |
| `PHOTO_CHECK` | no está | `off` acepta fotos sin revisar. Solo para trabajar en local. |
| `SEED_DEMO` | vacía | `1` agrega recetas de ejemplo a una comunidad vacía; `clear` las quita. Ver "Datos de ejemplo". |
| `RUST_LOG` | `info` | Nivel de registro (`debug` para más detalle). |

## Límites a tener en cuenta

- **Una sola réplica del backend.** SQLite no admite varios procesos escribiendo, y el límite de publicaciones vive en memoria.
- **La moderación es posterior.** Una receta aparece al publicarse y se oculta solo si la reportan 3 personas distintas, así que algo ofensivo puede verse un rato. Las fotos sí se revisan antes de publicarse, pero esa revisión no ve todo (ver "Revisión de fotos"): el resto depende de los reportes y de tu revisión.
- **Actualizar la app:** cada despliegue nuevo cambia los archivos con hash, y el service worker detecta la versión nueva. Las personas ven los cambios la siguiente vez que abren la app con conexión.
