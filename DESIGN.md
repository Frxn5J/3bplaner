# Dirección de diseño de 3bPlaner

Escrito el 2026-12-10 a partir de tus respuestas. Cada apartado indica de dónde viene: **tuyo** (lo dijiste), **ya existía** (está en el código y no lo cambiaste) o **pendiente** (falta tu decisión). Nada de lo que está aquí fue inventado por el agente.

## Producto (tuyo)

Una app para la comunidad que ayuda a planear las compras en la tienda y a cuidar la economía de las familias. Es **independiente**: no tiene relación oficial con 3B.

## Relación con la marca de la tienda (tuyo)

Quieres que **se parezca, pero que no sea igual**. Eso se traduce en estas reglas de trabajo:

- Se puede evocar la tienda con el color rojo y un trato cercano y familiar.
- No se copia nada distintivo de la tienda: logotipo, eslóganes, textos ni composiciones propias de su sitio.
- La app no debe dar a entender que es oficial.

**Aviso de independencia (decidido por ti, ya implementado):** la primera vez que se abre la app aparece un aviso que hay que aceptar para poder usarla: no tiene botón de cerrar, y ni tocar fuera ni la tecla Escape lo saltan. La aceptación se recuerda en ese dispositivo y se puede volver a leer siempre en **Configuración, "Acerca de", "Aviso de independencia"**.

- Dice, en esencia: que la app es independiente y sin relación oficial con 3B ni tiendas3b.com; que los productos salen del catálogo público de la tienda en línea; que los precios los pone la tienda o los reporta la comunidad y son una guía; que las recetas las publican otras personas; y que las marcas pertenecen a sus dueños.
- Si el texto cambia y quieres que todas las personas lo vuelvan a aceptar, hay que subir `NOTICE_VERSION` en `frontend/src/noticeState.ts`.
- El texto es un borrador escrito por el agente a partir de lo que me dijiste. **No es asesoría legal**; conviene que alguien con conocimiento legal lo revise antes de publicar.

## Personalidad (tuya)

Práctica, familiar, rápida, moderna, usable y cercana.

**Tono del texto:** cercano. El texto actual ya le habla de "tú" a la persona, y eso se mantiene.

## Color

- **Principal (tuyo):** rojo `#d7121e`, se mantiene.
- **Color de apoyo (tuyo):** **naranja cálido**, valor de partida `#F28C28`. Es el valor que se mostró como opción, aproximado; se puede ajustar al aplicarlo.
- **Prohibido (tuyo):** verdes, azules y colores contrarios al rojo (cian, turquesa y similares). Los de apoyo deben quedarse en la familia cálida.

**Cómo se puede usar el naranja** (esto sale del contraste calculado, no es opinión; es una restricción, no una elección de diseño):

| Uso | Resultado | Regla |
|---|---|---|
| Texto blanco sobre naranja | 2,45:1, no pasa | No se usa nunca |
| Texto oscuro sobre naranja (`#2b1a14` o la tinta actual) | 6,8 a 6,9:1, pasa | Es la forma correcta de poner texto en un fondo naranja |
| Naranja como color de texto o ícono sobre blanco | 2,45:1, no pasa | No se usa. El naranja oscuro `#B85500` pasa sobre blanco (4,84:1), pero **no** sobre el gris claro (4,35:1) ni sobre el tinte de los avisos (4,33:1): ahí tampoco se usa como texto |
| Naranja solo como forma o borde sobre blanco | 2,45:1, menos de 3:1 | No puede ser el único indicador de algo: lleva texto o un contorno oscuro |
| Naranja `#F28C28` sobre el fondo oscuro | 7,1:1, pasa | Se puede usar tal cual en tema oscuro |
| Naranja frente al rojo | 2,14:1 | Se distinguen, pero no mucho: no deben ser los dos únicos signos de un estado |

**Dónde se usa el naranja (aprobado por ti el 2026-12-10):**

1. **Avisos** ("Receta guardada", "Agregado a la lista"): fondo naranja muy claro (`#fff0df`; en tema oscuro `#3a2516`) con contorno naranja y texto oscuro.
2. **"Me gusta" activo:** relleno naranja con texto oscuro (6,8:1). El corazón cambia de forma (♡ a ♥), así que no depende solo del color.

El rojo sigue siendo el color de las acciones principales. Tu criterio para la etiqueta de existencias: no hace falta, porque lo que no está disponible no se lista (ver "Pendiente" abajo).

**Neutros sin tinte frío (aprobado por ti, ya aplicado):**

| | Antes | Ahora |
|---|---|---|
| Texto, tema claro | `#04211f` (verdoso) | `#2a201c` |
| Gris claro | `#f2f2fb` (azul-lavanda) | `#f6f2ee` |
| Borde, tema claro | `#ebebeb` | `#ebe5e0` |
| Texto, tema oscuro | `#eef3f2` | `#f4eeea` |
| Superficie, tema oscuro | `#131b1a` | `#1b1613` |
| Gris, tema oscuro | `#1e2827` | `#27201b` |
| Borde, tema oscuro | `#2e3b39` | `#3b322c` |
| Velo tras las hojas | `rgba(4,33,31,.5)` | `rgba(42,32,28,.5)` |
| Interruptor apagado | `rgb(120,128,128)` | `rgb(128,122,118)` |

El contraste de todos se calculó (mínimo 4,5:1 para texto; el interruptor 3,8:1).

**El verde ya no existe:** la etiqueta "Disponible / Agotado" de los productos se quitó, y con ella `--ok` (`#1a7f37` y `#4ade80`).

**Pendiente, verificar con la tienda:** se quitó la etiqueta porque dices que lo que no está disponible no se lista. El código **no lo garantiza**: el catálogo se descarga del API de la tienda y se muestra lo que ese API devuelva, sin filtrar por existencias. Si la tienda sí devuelve productos agotados, aparecerán sin ninguna marca. Si quieres que sea cierto por construcción, hay que filtrar `in_stock` en el servidor (decisión tuya).

## Tipografía (tuya)

**Montserrat.** Tu razón: "se ve bien". Ya existe con pesos de 400 a 800.

**Reglas de uso** (aplicadas el 2026-12-10 a partir de la auditoría, para que se lea bien en un teléfono):

- Tamaño mínimo de cualquier texto: 12 px (antes había textos de 10 a 11 px).
- Mayúsculas con espaciado solo en encabezados cortos (el título de cada pantalla, los títulos de grupo y de sección). Las etiquetas pequeñas, como las de la barra de navegación y la marca de un producto, van en minúsculas.
- El espaciado de esas mayúsculas se bajó de 0,08 a 0,04 em.

## Zoom (decisión tuya, 2026-12-10)

El zoom con los dedos (pellizcar y doble toque) está **bloqueado**, porque se activaba sin querer. Se hizo de dos formas: la etiqueta de pantalla (`maximum-scale=1, user-scalable=no`) y `touch-action: pan-x pan-y`.

**Costo que aceptaste:** una persona con poca visión no puede agrandar la pantalla con los dedos. La alternativa que sí existe es el **tamaño de texto** en Configuración, "Apariencia" (normal, grande y muy grande). Esta decisión choca con la recomendación de la auditoría (que el texto se pueda ampliar al 200 %); se registra aquí para que sea consciente y se pueda revertir.

**Límite técnico:** el navegador de iPhone ignora `user-scalable=no` desde iOS 10, y `touch-action` lo respeta solo en versiones recientes, así que en algunos iPhones el pellizco puede seguir funcionando.

## Forma, íconos y referencias

**No respondiste estas preguntas.** Mientras tanto, la dirección es lo que ya existe, sin tocarlo:

- Radio muy redondeado (25 px) en botones, campos y fichas; 12,5 px en tarjetas y miniaturas.
- Íconos de línea fina, y emojis en algunos lugares (🍽️, ♥, 👁, 🚫).
- Sin referencias visuales declaradas.

**Por qué se mantienen** (esto responde a la regla de que cada decisión lleve una razón):

- **Radios:** botones, campos y fichas son muy redondeados y las tarjetas y miniaturas lo son menos; esa diferencia marca qué es un control y qué es contenido. Es lo que ya había y no pediste cambiarlo.
- **Íconos de línea fina:** cada uno representa lo que nombra (carrito para la lista, personas para la comunidad, caja para los productos, engranaje para la configuración). Se mantienen mientras no pidas otro estilo; que se parezcan a un set conocido no es el criterio, la claridad sí.
- **Emojis y símbolos (♥, 👁, 🚫):** son decoración que acompaña un texto. Quien usa un lector de pantalla oye "14 me gusta" y "63 vistas", no el símbolo.

Cuando decidas algo aquí, se actualiza este apartado.

## Diales (inferidos, confirma o cambia)

**ENERGÍA 2 / RITMO 1 / MOVIMIENTO 1.**

Razón: pediste "práctica, rápida y usable", que pide pocas sorpresas (ritmo y movimiento mínimos: es una app de listas y formularios), y "moderna, familiar y cercana", que pide algo de carácter, así que la energía queda en un nivel medio. Es una inferencia del agente a partir de tus palabras; no la dijiste tú.

## Razones de las decisiones (R-31)

| Decisión | Razón |
|---|---|
| Rojo `#d7121e` como principal | Lo pediste mantener; evoca la tienda sin copiarla |
| Sin verdes, azules ni colores contrarios | Regla tuya |
| Montserrat | Tu criterio: se ve bien |
| Tono cercano y de "tú" | Pediste "cercano" y "familiar" |
| Ritmo y movimiento mínimos | Pediste "práctica, rápida y usable" |
| Naranja cálido como color de apoyo | Lo elegiste de entre cuatro opciones; es cálido, no choca con el rojo y respeta tu regla de colores |
| Forma e íconos | Se mantiene lo existente hasta que decidas (razones arriba) |
| Texto de 12 px como mínimo y mayúsculas solo en encabezados | Pediste una app "usable": se tiene que leer bien en un teléfono |
| Aviso de independencia obligatorio al inicio | Lo pediste: no es oficial de 3B y debe quedar claro desde el primer uso |
| Página de moderación con la paleta de la marca | Es parte de la misma app y la usas tú; los colores ya estaban definidos |
