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

## Variables del backend

Ya vienen con valores correctos en el compose. Solo cámbialas si sabes por qué.

| Variable | Valor en el compose | Para qué |
|---|---|---|
| `HOST` | `0.0.0.0` (en el Dockerfile) | Que nginx pueda llegar al backend. En tu equipo es `127.0.0.1`. |
| `PORT` | `3100` | Puerto interno. Si lo cambias, cambia también `nginx.conf`. |
| `DATABASE_PATH` | `/data/3bplaner.db` | Dónde se guarda la base. Debe estar dentro del volumen. |
| `TRUST_PROXY` | `1` | Ver arriba. |
| `RUST_LOG` | `info` | Nivel de registro (`debug` para más detalle). |

## Límites a tener en cuenta

- **Una sola réplica del backend.** SQLite no admite varios procesos escribiendo, y el límite de publicaciones vive en memoria.
- **Sin moderación todavía.** Cualquiera puede publicar recetas con texto y fotos que verán todos. Antes de abrir la app al público conviene un botón de reportar y alguien que revise.
- **Actualizar la app:** cada despliegue nuevo cambia los archivos con hash, y el service worker detecta la versión nueva. Las personas ven los cambios la siguiente vez que abren la app con conexión.
