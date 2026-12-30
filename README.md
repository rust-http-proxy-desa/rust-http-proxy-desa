# http-proxy

Proxy HTTP/HTTPS local que **guarda las respuestas** que recibe tu app para que puedas
seguir desarrollando sin internet. Se controla desde una interfaz de escritorio o desde la
línea de comandos.

- Escucha **solo en `127.0.0.1`** (no hay opción para cambiarlo).
- **Nunca guarda** cookies ni cabeceras `Authorization`/`Proxy-Authorization`.
- Las respuestas se guardan como archivos JSON que puedes leer y editar a mano.

## Modos

| Modo | CLI | Qué hace |
|------|-----|----------|
| Grabar | `record` | Si la petición ya está guardada, devuelve lo guardado sin ir a la red; si no, la reenvía a la red y guarda la respuesta |
| Solo caché | `replay` | Responde solo desde lo guardado; sin respuesta guardada devuelve `504` con `X-Proxy-Cache: MISS` |
| Caché si falla la red | `fallback` | Prueba la red; si falla, sirve lo guardado (o `502` con `X-Proxy-Cache: ERROR`) |
| Red y actualizar caché | `refresh` | Prueba la red y [guarda lo que llega](#modo-red-y-actualizar-caché); si falla, sirve lo guardado |
| Selectivo | `selective` | Lo [marcado](#modo-selectivo) sale del caché; el resto va al servidor |
| Pasar | `passthrough` | Reenvía sin leer ni escribir la caché |

El modo se puede cambiar en cualquier momento desde la interfaz y afecta a las peticiones nuevas.

### Modo Grabar

- **Todo se guarda solo.** La respuesta de cada petición que el servidor contesta aparece en
  *Respuestas guardadas* sin pulsar nada, sea cual sea el método y el estado (también `404` y
  `500`) y **lleve o no `Cookie`, `Authorization` o `Proxy-Authorization`**: la petición nunca se
  guarda, y de la respuesta solo las cabeceras permitidas (sin `Set-Cookie`).
- **Repetir devuelve lo guardado.** Si una petición coincide en método, dirección completa y
  cuerpo con una respuesta guardada (o con tu edición), el proxy la devuelve **sin ir a la red**,
  con `X-Proxy-Cache: HIT` (u `OVERRIDE`), también con el wifi apagado y para `POST`, `PUT`,
  `PATCH` y `DELETE`: el servidor no ve la repetición.
- **La copia no se refresca sola.** Para volver a pedirla al servidor, bórrala de *Respuestas
  guardadas* (o usa *Pasar*). Un `401` o un `500` guardado se sigue devolviendo hasta que lo
  borres.
- **Una respuesta ligada a una sesión se devuelve también a otra sesión** que haga la misma
  petición: si cambias de usuario, usa un [conjunto](#conjuntos) distinto por usuario o sesión.
- **Los cuerpos de las respuestas se guardan tal cual.** La protección cubre las cookies y las
  cabeceras de autorización, no el contenido: si el servidor devuelve un token o datos personales
  en el cuerpo, quedan guardados.
- En **Tráfico**, cada entrada de este modo lleva una etiqueta: «guardada», «servida de lo
  guardado» o «no guardada: motivo» (demasiado grande, error al guardar, sin respuesta del
  servidor). En *Solo caché*, *Caché si falla la red* y *Pasar* no aparece.

### Modo Red y actualizar caché

Cada petición va **siempre** al servidor y la app recibe lo que este responda. La copia guardada
se mantiene al día, así que al caer la red recibes la última versión que llegó.

| Qué responde el servidor | Qué pasa con lo guardado |
|--------------------------|--------------------------|
| Correcta (`2xx`, `3xx`) | Se guarda o sustituye a la anterior |
| Error (`4xx`, `5xx`) y había una copia correcta | Se conserva la copia y se **marca** |
| Error sin copia correcta | Se guarda el error |
| `304` | No cambia el contenido (y quita la marca) |
| `206` (parcial) | No se guarda |
| Nada: falla la red | Se sirve tu edición o la copia; sin ninguna, `502` |

- **La marca.** Una copia marcada aparece en *Respuestas guardadas* con `[falló: 500]` y, al
  abrirla, la fecha del intento. Desaparece con la siguiente respuesta correcta. La app sigue
  recibiendo la copia sin cambios.
- **Tus ediciones no se tocan** y siguen teniendo prioridad cuando falla la red: mientras exista
  una edición, los datos nuevos no se ven sin red.
- **No hay historial**: cada actualización sustituye a la anterior. Para fijar una versión usa
  una edición u otro [conjunto](#conjuntos).
- **Ojo con el `304`.** Si tu app o el navegador ya tenían los datos, el servidor puede contestar
  sin enviarlos. Si el proxy tampoco tenía copia, no habrá nada que servir sin red.
- Las escrituras (`POST`, `PUT`…) llegan siempre al servidor. Sin red se sirve la respuesta de
  una petición idéntica anterior, aunque la escritura no se haya hecho.
- Vale lo mismo que en *Grabar* sobre credenciales, sesiones y tamaño máximo.
- En **Tráfico**: «guardada», «actualizada», «no actualizada: error del servidor», «sin
  cambios», «servida de lo guardado: falló la red» o «no guardada: motivo».

### Modo Selectivo

Sirve para fijar unas pocas llamadas y seguir usando el servidor real para las demás.

- **Marcar:** con el botón «marcar» de cualquier fila de *Tráfico* o *Respuestas guardadas*, en cualquier modo. La lista completa está en *Configuración → End-points marcados*.
- **Qué cubre una marca:** método, servidor y ruta, con cualquier parámetro o cuerpo. Cada variante guarda su propia copia. `/users/1` y `/users/2` son end-points distintos.
- **Marcado:** como en *Grabar*. Si hay copia o edición, no se contacta con el servidor; si no, se pide y se guarda.
- **Sin marcar:** como en *Pasar*. No se lee ni se guarda nada, así que sin red falla aunque haya una copia.

Las marcas son de cada conjunto (`endpoints.json`). La línea de comandos las usa con `--mode selective`, pero no tiene órdenes para editarlas.

## Uso rápido

```bash
cargo build --workspace

# Línea de comandos
cargo run -p proxy-cli -- run --port 8080 --mode record   # o replay, fallback, refresh, selective, passthrough
curl -x http://127.0.0.1:8080 http://example.com/

# Interfaz de escritorio (PROXY_PORT cambia el puerto, por defecto 8080)
cargo run -p proxy-gui
```

Configura tu app para usar `http://127.0.0.1:8080` como proxy HTTP y HTTPS.

### Otros comandos de la CLI

```bash
proxy-cli sets list | create <nombre> | delete <nombre>   # conjuntos de respuestas
proxy-cli responses list [--set <nombre>]                 # respuestas guardadas
proxy-cli ca export <ruta.pem>                            # certificado para HTTPS
proxy-cli ca env [--port N] [--shell posix|powershell]   # fragmentos para Node, curl y Python
```

Los datos viven en `~/.http-proxy/data`, o en la
[carpeta que elijas](#carpeta-de-datos), y la CA en `~/.http-proxy/config`
(en la CLI se cambian con `--data-dir` y `--config-dir`).

## Back-end simulado

La pestaña **Back-end simulado** abre un servidor propio en `127.0.0.1` que responde con lo que tú
escribes, para avanzar antes de que exista el back-end real.

1. Elige un puerto (1024–65535; por defecto `3001`, distinto del del proxy) y pulsa
   **Iniciar servidor**. La dirección se copia con **Copiar**. Arranca siempre detenido.
2. Con **+ Nuevo end-point** indica verbo (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`), ruta
   (`/usuarios`), estado (200–599) y cuerpo. El cuerpo se envía exactamente como lo escribes: como
   `application/json` si es JSON válido y como texto plano si no.
3. Guardar se aplica desde la siguiente petición, sin reiniciar el servidor.

- **Parámetros:** `/usuarios/:id` responde a `/usuarios/1` o `/usuarios/abc`, un segmento por
  parámetro. Si también existe `/usuarios/activos`, gana la ruta fija.
- **Sin end-point:** responde `404` con `mock back-end: no endpoint for GET /ruta`.
- **Coincidencia:** distingue mayúsculas, ignora la barra final y los parámetros de consulta.
- **CORS:** las apps de `localhost` o `127.0.0.1` pueden leer las respuestas desde el navegador.
- **Peticiones:** la lista muestra las últimas 500 (hora, verbo, ruta y estado), solo en memoria y
  sin cabeceras ni cuerpo; desde una sin end-point se puede crear.
- **Independiente del proxy:** funcionan a la vez. El modo, la caché, las marcas y la simulación de
  red no le afectan, y sigue disponible aunque el puerto del proxy esté ocupado.
- **Conjuntos:** los end-points son del conjunto activo, que es el mismo para los dos.
- **Límites:** no hay cabeceras a medida, demoras, respuestas según el cuerpo o la consulta, ni
  HTTPS. Solo existe en la interfaz de escritorio, no en la línea de comandos.

## Conjuntos

Las respuestas se organizan en **conjuntos con nombre** (por ejemplo, uno por proyecto). Solo
hay uno activo y cada petición se guarda y se busca únicamente en él. Los **destinos** (ver
más abajo) también pertenecen al conjunto: al cambiar de conjunto cambian los destinos.

El conjunto activo se ve en la **barra inferior**, y ahí mismo se puede **cambiar**: pulsa su
nombre y elige otro de la lista, sin ir a *Configuración*. Si tienes cambios sin guardar, la
aplicación pregunta antes, igual que al cambiar de conjunto desde *Configuración*. A la derecha
de esa barra está la **versión** de la aplicación.

### Vaciar la caché

En el panel *Respuestas guardadas*, **Vaciar caché…** elimina de una vez todas las respuestas
del conjunto activo, las grabadas y tus ediciones, aunque el filtro oculte algunas. Antes pide
confirmación y dice cuántas son y cuántas tienen edición. **No se puede deshacer.** Se
conservan los conjuntos, sus destinos, el modo, el certificado y el tráfico; las respuestas de
otros conjuntos no se tocan. En *Grabar*, la siguiente petición vuelve al servidor.

La pestaña **Configuración** (destinos, conjuntos y certificado HTTPS) usa todo el ancho de la
ventana y se reparte en columnas según su tamaño: una en una ventana estrecha (menos de 900 px),
dos en una normal (los destinos a la izquierda; conjuntos y certificado a la derecha) y tres en
una muy ancha (desde 1400 px). Así, en una ventana normal no hace falta desplazarse.

## Usar el proxy como dirección base de tu SPA

Además del modo proxy clásico, puedes apuntar tu app al proxy **como si fuera el servidor**:
usa `http://127.0.0.1:8080` como dirección base de tu API (por ejemplo, el `baseURL` de axios
o `VITE_API_URL` en una SPA de Vue) y el proxy completa cada petición con el **destino** que
le hayas configurado. La barra de estado de la interfaz muestra la dirección exacta
(«Usa en tu app: …») con un botón *Copiar*.

Usa `127.0.0.1` y no `localhost`: el proxy escucha solo en IPv4 y en algunos sistemas
`localhost` se resuelve primero a `::1`.

### Destinos

Un destino une un **prefijo** de ruta con la **dirección** de un servidor real. Se gestionan
en el panel *Destinos* de la interfaz (añadir, editar, borrar); el cambio vale desde la
petición siguiente, sin reiniciar. Puede haber uno o varios por conjunto:

| Prefijo | Dirección | Tu app pide | El proxy pide |
|---------|-----------|-------------|---------------|
| `/` | `https://api.ejemplo.com` | `/users?page=2` | `https://api.ejemplo.com/users?page=2` |
| `/api` | `https://api.ejemplo.com` | `/api/users` | `https://api.ejemplo.com/users` |
| `/auth` | `https://auth.ejemplo.com/v2` | `/auth/login` | `https://auth.ejemplo.com/v2/login` |

- Se quita el prefijo y el resto de la ruta, con la consulta tal cual, se añade a la dirección.
- Si varios prefijos coinciden, gana el más largo; `/` sirve de comodín.
- El prefijo coincide por segmentos completos: `/api` cubre `/api` y `/api/x`, no `/apiv2`.
  Se distinguen mayúsculas.
- Si ningún destino cubre la ruta, el proxy responde `404` con `X-Proxy-Cache: NO-TARGET` sin
  tocar la red, en cualquier modo. Si el destino apunta al propio proxy, responde `508`.
- La caché se identifica por la dirección **real**, así que lo grabado a través de un destino
  también sirve a las peticiones hechas en modo proxy clásico, y al revés.
- El servidor real recibe su propia cabecera `Host`.

Los destinos de un conjunto están en `<data-dir>/sets/<conjunto>/targets.json`, que puedes
editar a mano (se relee en cada petición):

```json
{
  "schema_version": 1,
  "targets": [
    { "prefix": "/api", "address": "https://api.ejemplo.com" },
    { "prefix": "/auth", "address": "https://auth.ejemplo.com/v2", "verify_tls": true }
  ]
}
```

La dirección empieza por `http://` o `https://` y no puede llevar usuario, contraseña,
parámetros ni fragmento. Si el archivo está dañado, el proxy avisa y lo trata como si no
hubiera destinos.

### Llamar al proxy desde el navegador (CORS)

Una SPA servida desde `http(s)://localhost`, `127.0.0.1` o `[::1]` (cualquier puerto) puede
leer las respuestas aunque el servidor real no autorice su origen y aunque no haya red:

- La comprobación previa (`OPTIONS` con `Access-Control-Request-Method`) la responde el propio
  proxy con `204`, sin contactar ningún servidor ni guardar nada.
- A las respuestas se les sustituyen las cabeceras `Access-Control-*` por
  `Access-Control-Allow-Origin` con el origen de la app, `Access-Control-Expose-Headers: *` y
  `Vary: Origin`. Nunca se permiten credenciales (`Access-Control-Allow-Credentials`) ni `*`.
- Solo afecta a las peticiones de ruta relativa con un único `Origin` local. Cualquier otro
  origen, y todo el modo proxy clásico, se deja exactamente como lo envía el servidor.
- Lo que se guarda en la caché no incluye las cabeceras que añade el proxy.

### Servidores con certificado autofirmado

Cada destino `https://` tiene la casilla *No verificar el certificado*, **desactivada por
defecto**. Márcala solo para un servidor de desarrollo con certificado propio: el proxy
aceptará cualquier certificado de ese destino y la lista lo marca con «⚠ sin verificar
certificado». Con la casilla desactivada, un certificado no fiable da `502` con
`X-Proxy-Cache: ERROR` y un aviso que explica la opción. La excepción es solo de ese destino:
las peticiones en modo proxy clásico siguen verificando el certificado.

### Límites conocidos

- No hay soporte de WebSocket.
- Las cabeceras `Origin` y `Referer` de tu app se reenvían tal cual al servidor real.
- La cabecera `Location` de una redirección no se reescribe: apunta al servidor real.

## Simular la red

Para probar indicadores de carga, mensajes de error y reintentos, cada destino tiene en su fila
de *Configuración → Destinos* una **latencia** y un **fallo**:

- **Latencia (ms)**, de 0 a 60000: se añade a todo lo que responde ese destino, también a lo
  servido desde la caché. Se aplica con Intro o al salir del campo.
- **Fallo**: *Ninguno*, *Error 500*, *Timeout* (espera de 1 a 300 s, 30 por defecto) o *Sin red*.

Qué recibe tu app con cada fallo, según el modo:

| Modo | Error 500 | Timeout | Sin red |
|------|-----------|---------|---------|
| Grabar, Solo caché, Pasar | `500` | espera y corte | corte |
| Caché si falla la red o Red y actualizar caché, con guardada | `500` | espera y la guardada | la guardada |
| Caché si falla la red o Red y actualizar caché, sin guardada | `500` | espera y corte | corte |

El `500` lleva `X-Proxy-Cache: SIMULATED`. En un **corte** la conexión se cierra sin enviar nada,
como en un fallo de red. Con un fallo activo la petición no llega al servidor y la caché no
cambia. Con *Timeout* la latencia no se suma.

Mientras haya algo activo, una franja bajo la barra superior lo avisa y **Apagar todas** quita las
simulaciones de todos los conjuntos. En el tráfico, cada petición afectada dice qué se le aplicó,
también si tu app se cansó de esperar.

- Las simulaciones **no se guardan**: al cerrar la aplicación desaparecen.
- No afectan al modo proxy clásico ni a las comprobaciones previas (CORS); solo a las peticiones
  que pasan por un destino, y a sus reenvíos.
- Cada petición usa el conjunto activo **cuando llega**: si cambias de conjunto mientras espera,
  se busca y se guarda en el de antes. Si lo borras o lo renombras, la app recibe la respuesta,
  pero no se guarda.

## Inspeccionar el tráfico

La columna izquierda muestra **un panel a la vez**: *Tráfico* o *Respuestas guardadas*, con
todo el alto. Arriba, un selector indica cuántas entradas tiene cada uno y permite cambiar con
un clic. Al cambiar de modo se muestra el que corresponde: *Respuestas guardadas* en *Solo
caché* y *Tráfico* en los demás. Si eliges otro a mano, se respeta hasta el siguiente cambio de
modo. Cambiar de panel no cierra lo que tienes abierto en el centro.

**Tráfico** y **Respuestas guardadas** se dibujan como un árbol: cada **destino** (el servidor
real, con su esquema y puerto, por ejemplo `http://127.0.0.1:9000`) es una carpeta que se
pliega con un clic y muestra entre paréntesis cuántas entradas tiene; dentro van las **rutas**
(`/session`, `/message?id=3`), cada una con su método (de color según sea lectura, alta,
cambio o borrado), su estado (también de color) y, en el borde izquierdo, una franja del color de
dónde salió la respuesta (red, caché, edición o error). Los destinos salen en el
orden en que aparecieron, y la dirección completa se ve al dejar el ratón sobre la ruta. Los
dos paneles tienen su propio **filtro** (por método, dirección o estado, sin distinguir
mayúsculas), que oculta los destinos que se quedan sin coincidencias y avisa cuando no coincide
nada. Lo que el propio
proxy contesta sin llegar a ningún servidor (por ejemplo, una ruta sin destino configurado)
cuelga de «sin destino».

Haz clic en cualquier entrada de la columna **Tráfico** y el panel central muestra la
**petición y la respuesta** completas: método, dirección, estado, cabeceras y cuerpo de cada
una, con botón *Copiar* para el cuerpo. Sirve en **todos los modos**, también en *Pasar* y con
peticiones autenticadas.

El cuerpo se ve **completo**, sin cortes ni cajas con barra de desplazamiento propia: la
petición y la respuesta se desplazan juntas con la ventana. El JSON se muestra con sangría y
**colores** (claves, textos, números, booleanos, `null` y signos). Por encima de 512 KiB el
cuerpo sigue viéndose entero, pero como texto plano y sin colores, para que la ventana no se
ponga lenta; la interfaz lo avisa.

- El inspector **vive solo en memoria**: no escribe nada en disco y se vacía al cerrar la app.
  Recuerda las últimas 1000 peticiones (y como mucho 64 MB de cuerpos); de una más antigua
  dirá que ya no está disponible. Un cuerpo de más de 8 MB se corta y se avisa; ese cuerpo
  incompleto no se puede editar ni reenviar.
- Los valores de `Authorization`, `Cookie`, `Set-Cookie` y similares **nunca entran**: la
  cabecera aparece con «oculto» en lugar de su valor.
- La respuesta es la que dio el servidor (o la caché), **sin** las cabeceras CORS que el proxy
  añade para las apps locales.
- Si el cuerpo venía comprimido (`gzip`, `deflate`, `br` o `zstd`) se muestra descomprimido;
  el JSON se muestra con sangría, sin cambiar el orden de sus claves. Otras compresiones y los
  cuerpos binarios se indican, pero no se pueden mostrar como texto.
- Si la petición también está en *Respuestas guardadas*, el botón *Abrir en respuestas
  guardadas* salta a ella para editarla: cambia al panel *Respuestas
  guardadas* y la deja marcada y a la vista.

**Borrar tráfico** (pestaña *Tráfico*) vacía la lista y olvida lo que el inspector tenía en
memoria. Las respuestas guardadas no se tocan.

## Editar una respuesta

Desde la interfaz hay dos sitios:

- **En el propio inspector**: abre una entrada del tráfico y pulsa *Editar respuesta*. El
  formulario trae el estado, las cabeceras (una por línea, `nombre: valor`) y el cuerpo; al
  guardar, la edición queda en el conjunto activo. El botón está desactivado, con el motivo
  al lado, cuando la respuesta no se puede editar (la dio el proxy sin procesar la petición,
  el cuerpo está incompleto o viene en una compresión que no se sabe leer).
- **En *Respuestas guardadas***: selecciona una respuesta, cambia estado, cabeceras o cuerpo y
  pulsa *Guardar edición*.

La edición **tiene prioridad** sobre la grabada y no se pierde si vuelves a grabar; *Descartar
edición* recupera la grabada.

Detalles del editor:

- Las cabeceras con valor secreto (`Set-Cookie` y similares) y `X-Proxy-Cache` **no aparecen**
  en el texto; el formulario dice cuáles se omiten. Escribir una cabecera secreta a mano se
  rechaza: no se guardan sesiones.
- *Respuestas guardadas* muestra y edita también lo que se guardó comprimido (`gzip`,
  `deflate`, `br` o `zstd`). Si el cuerpo no se puede editar, dice por qué (binario, texto que
  no es UTF-8, demasiado grande, compresión desconocida o dañada) y deja cambiar el estado y
  las cabeceras.
- Si **no tocas el cuerpo**, se conserva tal cual estaba (con su compresión, o sus bytes si era
  binario o no era UTF-8). Si lo cambias, se guarda como texto sin compresión y la cabecera
  `content-encoding` desaparece. Cambiar esa cabecera sin tocar el cuerpo se rechaza: tu app no
  podría leer la respuesta.
- Un JSON que supera los 512 KiB solo por la sangría se muestra compacto, para que se pueda
  seguir editando.
- Un cuerpo JSON se colorea mientras lo escribes, aunque todavía esté a medias (por encima de
  512 KiB se edita como texto plano, sin colores).
- En un cuerpo JSON, *Dar formato* lo reindenta y *Compactar* lo deja en una línea; solo cambian
  los espacios, no el orden de las claves ni los valores (un JSON anidado a miles de niveles no
  se puede indentar: la interfaz lo dice y lo deja como está). Junto a los botones, un aviso dice
  si el JSON es válido o dónde falla («JSON no válido: línea 3, columna 7 — …»). **Un JSON
  inválido se puede guardar igualmente**: el aviso no lo impide.
- Si hay cambios sin guardar y vas a otra entrada, a otro conjunto, a otra pantalla o borras el
  conjunto activo, la interfaz pregunta antes de descartarlos. Cambiar de modo o recibir
  tráfico nuevo no toca el formulario abierto.

A mano: copia `sets/<conjunto>/responses/<clave>.json` a `sets/<conjunto>/overrides/<clave>.json`
y edítalo. El proxy lo relee en cada petición, sin reiniciar.

```text
<data-dir>/sets/<conjunto>/responses/<clave>.json   # grabadas
<data-dir>/sets/<conjunto>/overrides/<clave>.json   # ediciones (prioritarias)
```

Cada archivo guarda `request` (`method`, `url`, `body_sha256`), `response` (`status`,
`headers`, `body`, `body_encoding`: `utf8` o `base64`), `recorded_at`/`edited_at` y
`url_warning`. Un archivo con cabeceras prohibidas (`Set-Cookie`, `Cookie`, `Authorization`…)
se rechaza como dañado. El contrato completo está en el repositorio de especificaciones
(`specs/001-local-caching-proxy/contracts/cache-format.md`).

## Reenviar una petición editada

En el inspector, *Editar y reenviar* (junto a **Petición**) abre un formulario con el método, la
dirección, las cabeceras y el cuerpo de la petición. Cambia lo que quieras y pulsa *Reenviar*: la
petición sale como si la hubiera hecho tu app, y **el resultado aparece como una entrada nueva
del tráfico**, marcada como *reenviada*.

- **Se trata según el modo activo**, igual que cualquier otra petición: en *Pasar* va al
  servidor real; en *Grabar* devuelve lo guardado si coincide método, dirección y cuerpo con una
  respuesta guardada y, si no, va al servidor real y guarda su respuesta (para llegar al servidor
  con una petición ya guardada, usa *Pasar* o borra la respuesta guardada); en *Solo caché*
  responde lo guardado (o una edición) y, si no hay nada, `504`; en *Caché si falla la red*
  prueba la red y, si falla, sirve lo guardado. La entrada original no cambia.
- El método y la dirección se validan antes de enviar (`http://` o `https://`, sin usuario ni
  contraseña ni fragmento `#`, y que no apunte al propio proxy); si algo no vale, el formulario
  lo dice con el motivo y no se envía nada.
- Las cabeceras `Authorization`, `Cookie` y `Proxy-Authorization` **sí se pueden escribir y se
  envían**, pero **no se guardan** en ningún sitio; la respuesta sí, sin ellas (ver
  [qué se guarda](#qué-se-guarda-y-qué-no)). Las de la petición original no aparecen en el
  texto, porque el inspector nunca guardó su valor: si las necesitas, escríbelas.
- Si no tocas el cuerpo, sale con los mismos bytes que el original. Si lo cambias, sale como el
  texto que ves (sin `Content-Encoding` ni `Content-Length` heredados). Un cuerpo incompleto
  (cortado al capturarlo) o en una compresión desconocida no se puede reenviar.
- El *No verificar* del certificado de la petición original solo se hereda si la nueva va al
  **mismo servidor** (esquema, nombre y puerto); en cualquier otro caso se verifica.
- Si hay cambios sin guardar en la respuesta de la entrada abierta, la interfaz pregunta antes
  de abrir el resultado del reenvío.

## HTTPS

El proxy descifra el HTTPS con una **CA propia** generada en tu máquina la primera vez
(`~/.http-proxy/config/ca/`). La clave privada solo la puede leer tu usuario y nunca sale de la
máquina. Para que tu app acepte el HTTPS del proxy:

1. Exporta el certificado público: `proxy-cli ca export ca.pem` (o el botón en la interfaz).
2. Haz que tu sistema confíe en él: en macOS y Windows, con el botón *Instalar certificado en el
   sistema* de la interfaz (ver [más abajo](#instalar-el-certificado-en-el-sistema)); si prefieres
   hacerlo a mano, importa el archivo y márcalo como de confianza (por ejemplo, en macOS, *Acceso a
   Llaveros* → importar → «Confiar siempre»).

Si la app fija un certificado concreto del servidor (*certificate pinning*), no se podrá grabar
ese tráfico; la interfaz avisa cuando un cliente rechaza el certificado.

### Instalar el certificado en el sistema

En macOS y Windows, la tarjeta *Certificado HTTPS* de la interfaz dice si el sistema ya confía en el
certificado y ofrece **Instalar certificado en el sistema** o **Quitar certificado del sistema**.
Antes de cambiar nada pide confirmación y explica qué se va a hacer; cerrar el aviso (*Cancelar*,
Escape o un clic fuera) no cambia nada.

- **Solo para tu usuario, sin administrador.** No se toca el llavero ni el almacén del equipo: las
  demás cuentas del equipo no se ven afectadas. El sistema puede pedirte tu contraseña, tu huella o
  una confirmación; esa ventana es del sistema y la aplicación no ve lo que escribes.
- **Qué ejecuta por debajo**, solo con la ruta del certificado público (nunca la clave):

  | | Instalar | Quitar |
  |---|---|---|
  | macOS | `security add-trusted-cert -r trustRoot <certificado>` | `security delete-certificate -Z <huella> -t` |
  | Windows | `certutil -user -addstore Root <certificado>` | `certutil -user -delstore Root <huella>` |

  Instalar de nuevo un certificado que ya está instalado no lo duplica: el botón ni se ofrece.
- **Cómo comprobar el resultado** desde una terminal, sin la interfaz. En macOS,
  `security verify-cert -c ca-cert.pem` termina con código `0` si el sistema confía en él y con `1`
  si no, y `security find-certificate -a -Z -c "HTTP cache proxy local CA"` lista las copias que
  haya en tus llaveros. En Windows, `certutil -user -store Root` o `certmgr.msc` → *Entidades de
  certificación raíz de confianza*.
- **Si algo falla** la interfaz lo dice con el motivo que dio el sistema (o «Cancelado: no se
  cambió nada» si cerraste la ventana de contraseña) y muestra los pasos manuales. Si tras quitarlo
  el certificado sigue siendo de confianza es porque otra persona lo instaló para todo el equipo:
  hay que quitarlo a mano con permisos de administrador.
- **Pasos manuales.** macOS: *Acceso a Llaveros* → importar el archivo exportado → abrirlo →
  desplegar *Confiar* → *Confiar siempre*; para quitarlo, buscar «HTTP cache proxy local CA» y
  suprimirlo. Windows: `certmgr.msc` → *Entidades de certificación raíz de confianza* →
  *Importar*; para quitarlo, borrar «HTTP cache proxy local CA» de *Certificados*.
- **En Linux no hay botón**: cada distribución lo hace distinto y pide permisos de administrador.
  La tarjeta muestra las órdenes ya preparadas para Debian y Ubuntu, Fedora y RHEL y Arch, con la
  ruta real del certificado y un botón *Copiar* en cada una; hay que ejecutarlas tú.

Límites que conviene conocer:

- **Firefox y las aplicaciones Java** tienen su propio almacén de certificados: instalar el
  certificado en el sistema no los cubre.
- **Node, Python y `curl` no usan el almacén del sistema** (en Linux, a veces tampoco): para ellos
  usa los fragmentos de la sección siguiente.
- **Estado de las pruebas:** el flujo de instalar y quitar está probado con un sistema simulado
  (todos los resultados posibles) y la consulta del estado, contra el `security` real de macOS, en
  solo lectura. La instalación y la baja sobre el llavero real de macOS y sobre Windows todavía no
  se han comprobado a mano.
- **Quien pueda leer `ca-key.pem` podría hacerse pasar por cualquier sitio web** ante las
  aplicaciones que confían en este certificado. Esa clave solo la puede leer tu usuario y nunca sale
  de la máquina: no la copies, no la compartas y no la subas a ningún repositorio. Si dejas de
  usar el proxy, quita el certificado.

### En Linux, a mano

Cada distribución guarda sus autoridades de confianza en un sitio distinto y cambiarlas requiere
permisos de administrador, así que la aplicación no lo hace por ti. Exporta el certificado
(`proxy-cli ca export ca-cert.pem`) y, desde la carpeta donde lo dejaste, ejecuta las órdenes de tu
familia. La tarjeta *Certificado HTTPS* de la interfaz las muestra ya con la ruta real y un botón
*Copiar*.

| Familia | Instalar | Quitar |
|---|---|---|
| Debian y Ubuntu | `sudo cp ca-cert.pem /usr/local/share/ca-certificates/http-proxy-ca.crt && sudo update-ca-certificates` | `sudo rm /usr/local/share/ca-certificates/http-proxy-ca.crt && sudo update-ca-certificates --fresh` |
| Fedora y RHEL | `sudo cp ca-cert.pem /etc/pki/ca-trust/source/anchors/http-proxy-ca.pem && sudo update-ca-trust` | `sudo rm /etc/pki/ca-trust/source/anchors/http-proxy-ca.pem && sudo update-ca-trust` |
| Arch | `sudo trust anchor ca-cert.pem` | `sudo trust anchor --remove ca-cert.pem` |

En Debian y Ubuntu el archivo tiene que acabar en `.crt`. Como en macOS y Windows, **Node, Python y
`curl` pueden no leer ese almacén** (Node trae el suyo, y Python con `requests` usa el de `certifi`):
para ellos usa los fragmentos de la sección siguiente. Firefox tiene su propio almacén. Y las mismas
precauciones con `ca-key.pem` de arriba valen aquí: quien pudiera leerla podría hacerse pasar por
cualquier sitio.

### Node, `curl` y Python

Node (SSR, scripts, el proxy de Vite), `curl` y Python no usan el almacén de certificados del
sistema, así que instalarlo ahí no les sirve. Para ellos, la tarjeta *Certificado HTTPS* de la
interfaz (sección *Otras herramientas*) y la CLI dan fragmentos listos para pegar, con el puerto y la
ruta del certificado reales:

```bash
proxy-cli ca env --port 8080                     # bash o zsh (en Windows, PowerShell)
proxy-cli ca env --port 8080 --shell powershell  # otra sintaxis a mano
```

Imprime cuatro bloques (Node, `curl`, Python y solo las variables de proxy). Pega **el que necesites
en la terminal de tu app, no en la que ejecuta el proxy**: el propio proxy lee `HTTPS_PROXY` para
salir a internet, y con la variable puesta ahí se llamaría a sí mismo. Cada bloque solo afecta a la
terminal donde lo pegas; no se escribe nada en tu perfil ni en el registro.

- **Node** necesita la versión 22.21 o 24.5 (o posterior) y `NODE_USE_ENV_PROXY=1`, que el
  fragmento ya incluye. Con una versión anterior Node **ignora** `HTTPS_PROXY`: la petición va
  directa y el tráfico no se graba.
- **`curl` y Python sustituyen** la lista de autoridades de confianza (`--cacert`,
  `REQUESTS_CA_BUNDLE`): en esa terminal solo confían en este certificado, no en el resto. Para
  una llamada suelta es lo que quieres.
- Firefox y las aplicaciones Java tienen su propio almacén: ni el sistema ni estos fragmentos los
  cubren.

## Carpeta de datos

En **Configuración → Carpeta de datos** se ve dónde se guardan las respuestas, las ediciones, los
destinos y los end-points simulados (`sets/<conjunto>/mock-endpoints.json`), y se puede elegir otra carpeta (escribiendo la ruta completa o con «Examinar…») sin
reiniciar.

- Si la carpeta elegida **no tiene datos**, se copia en ella todo lo guardado. Si **ya los tiene**,
  se usan tal como están y no se copia nada. Antes de hacerlo se pide confirmación, y la carpeta
  anterior nunca se borra ni se modifica.
- No sirven las carpetas que contienen a la actual o están dentro de ella, las que se mezclan con
  la del certificado, ni las que ya tienen un `sets` o un `state.json` ajenos.
- La elección se recuerda en `settings.json`, en la carpeta de configuración. La CLI la usa
  también, salvo que se indique `--data-dir`.
- Si al arrancar la carpeta elegida no está (un disco sin conectar, por ejemplo), se usa la
  predeterminada, se avisa en todas las pantallas y la elección se conserva.
- **Las direcciones guardadas pueden incluir claves o tokens**: tenlo en cuenta si la carpeta se
  comparte, se sincroniza o se versiona.
- La aplicación y la CLI abiertas a la vez no se enteran de que la otra cambió de carpeta.

## Qué se guarda y qué no

- **No se guarda**: cookies, `Set-Cookie`, `Authorization`, `Proxy-Authorization`, ni las
  cabeceras ni el cuerpo de las **peticiones** (solo método, dirección y un hash del cuerpo).
  (El [inspector](#inspeccionar-el-tráfico) sí muestra la petición completa, pero solo en memoria.)
  La respuesta a una petición que lleva cookies o autorización **sí se guarda**, pero sin esas
  cabeceras ni las cookies de la respuesta.
- **Sí se guarda tal cual**: la dirección completa, incluidos los parámetros
  (`?api_key=...`), porque forman parte de la identidad de la petición. La interfaz marca con ⚠
  las direcciones cuyos parámetros parecen secretos. **Cuidado al compartir una caché.**
- Dos peticiones son la misma si coinciden método, dirección completa y cuerpo; las cabeceras
  no cuentan.
- Un [reenvío](#reenviar-una-petición-editada) en modo *Grabar* se trata como cualquier otra
  petición: devuelve lo guardado si ya lo hay y, si no, guarda **su respuesta**; nunca la
  petición: ni las cabeceras que escribiste ni el cuerpo.

## Si macOS no deja abrirlo

Los ejecutables de las releases no están firmados por Apple. Si los descargas con el
navegador, al abrir `proxy-gui` macOS avisa de que «proviene de un desarrollador no
identificado». Hay que autorizarlo una sola vez.

1. Opcional: comprueba que el zip es el de la release comparando su suma con
   `SHA256SUMS.txt`:

   ```bash
   shasum -a 256 http-proxy-<versión>-<arquitectura>.zip
   ```

2. Quita la marca de cuarentena de la carpeta descomprimida (vale para `proxy-gui` y
   `proxy-cli`):

   ```bash
   xattr -dr com.apple.quarantine ~/Downloads/http-proxy-<versión>-<arquitectura>
   ```

Sin terminal: hasta macOS 14, haz clic derecho sobre `proxy-gui` → *Abrir* → *Abrir*. En
macOS 15 o posterior, intenta abrirlo una vez y luego ve a *Ajustes del Sistema* →
*Privacidad y seguridad* → *Abrir igualmente*.

`<arquitectura>` es `aarch64-apple-darwin` en Apple Silicon (M1 y posteriores) y
`x86_64-apple-darwin` en Intel.

## Instalar en Linux

Cada release incluye un paquete para Linux de 64 bits (`x86_64-unknown-linux-gnu`) con `proxy-cli`
y `proxy-gui`. Está compilado en Ubuntu 22.04, así que necesita **glibc 2.35 o posterior**
(`ldd --version` te dice cuál tienes; la cumplen, por ejemplo, Ubuntu 22.04, Debian 12 y Fedora 36
o posteriores).

```bash
# Opcional: compara esta suma con la línea de ese archivo en SHA256SUMS.txt
sha256sum http-proxy-<versión>-x86_64-unknown-linux-gnu.tar.gz

tar -xzf http-proxy-<versión>-x86_64-unknown-linux-gnu.tar.gz
cd http-proxy-<versión>-x86_64-unknown-linux-gnu
./proxy-cli run --port 8080 --mode record
```

- **`proxy-cli`** es lo que necesitas en un servidor o un contenedor: no abre ninguna ventana.
- **`proxy-gui`** abre la interfaz de escritorio y necesita una **sesión gráfica** (X11 o Wayland:
  las variables `DISPLAY` o `WAYLAND_DISPLAY`) y un controlador gráfico con Vulkan u OpenGL. Si la
  ventana no abre, mira [Si la interfaz no abre](#si-la-interfaz-no-abre).
- El paquete no está firmado ni se instala con el gestor de paquetes: descomprímelo donde quieras.
- **Estado de las pruebas:** todavía no se ha probado en ninguna distribución de Linux; el paquete
  está pendiente de su primera ejecución en el CI y la interfaz, de una prueba en un escritorio real.
  Si algo no funciona, el log (`proxy-gui.log`) y `proxy-cli` siguen siendo el camino.
- En Linux el certificado **no se instala con un botón**: los pasos están [más abajo](#en-linux-a-mano).

## Si la interfaz no abre

Si `proxy-gui` se cierra sin mostrar nada, el motivo queda en `proxy-gui.log`, **en la misma
carpeta que el ejecutable** (`proxy-gui.exe` en Windows). En Windows, además, aparece un
cuadro de diálogo con el error y la ruta del log. Si la carpeta del ejecutable no admite
escritura (por ejemplo, `C:\Program Files`), el diálogo lo dice; mueve el ejecutable a una
carpeta propia.

Cada ejecución anota en ese log los pasos que va completando, con su hora:

| Línea | Significa |
|-------|-----------|
| `[start]` | El programa arrancó. Indica versión, ruta del ejecutable, carpeta de datos (`home`) y `WGPU_BACKEND`. |
| `[init]` | La ventana y los gráficos se crearon bien. |
| `[core]` | El proxy escucha en la dirección indicada, o dice por qué no pudo arrancar. |
| `[ready]` | Se dibujó el primer cuadro: la ventana ya se ve. |
| `[stall]` | Pasaron 15 s sin dibujar nada: el programa sigue vivo pero atascado. |
| `[exit]` | Se cerró con normalidad. |
| `[panic]` / `[fatal]` | Error: el motivo está en esa misma línea. |

Cómo leerlo:

- **No hay `proxy-gui.log`:** el programa ni siquiera llegó a ejecutarse. Windows lo bloqueó
  (SmartScreen o el antivirus: mira el historial de protección de Windows Defender) o falta
  una DLL del sistema (Visual C++ Redistributable).
- **El log termina en `[start]`:** falló al crear la ventana o los gráficos. Si además no hay
  `[stall]`, el proceso murió, normalmente por el controlador gráfico (mira el Visor de
  eventos → *Registros de Windows* → *Aplicación*, entrada «Error de aplicación»). Prueba otro
  backend, como se explica abajo.
- **Termina en `[init]` o `[core]` con `[stall]`:** los gráficos funcionan; se atascó al
  arrancar el proxy.

En Windows la interfaz usa DirectX 12 por defecto: con Vulkan, el backend que elige wgpu si
no se le dice otro, algunos equipos (portátiles con dos GPU, capas de Vulkan de terceros) se
cuelgan o cierran el programa sin mostrar nada.

Si aun así no abre, lo más habitual es que no haya una tarjeta gráfica compatible, por
ejemplo en una máquina virtual sin aceleración 3D o por Escritorio remoto. Activa la
aceleración 3D o prueba otro backend gráfico con la variable `WGPU_BACKEND` (`dx12`,
`vulkan` u `opengl`); el valor que definas sustituye al de Windows:

```powershell
$env:WGPU_BACKEND="opengl"; .\proxy-gui.exe
```

El paso `[init]` del log indica el backend y la GPU con los que se abrió la ventana.

**En Linux**, si `proxy-gui` termina diciendo «No hay una sesión gráfica (faltan `DISPLAY` y
`WAYLAND_DISPLAY`)», estás en una terminal sin escritorio (un servidor, un contenedor o una sesión
SSH sin reenvío gráfico). Usa `proxy-cli`, que hace lo mismo sin ventana. En Linux no hay cuadro de
diálogo: el error se escribe en la terminal y en `proxy-gui.log`.

## Desarrollo

```bash
scripts/check.sh   # fmt, clippy -D warnings, tests y comprobación de que proxy-core no depende de la GUI
```

En el perfil `dev` las dependencias de la interfaz (egui y su entorno) se compilan
**optimizadas**: sin eso, dibujar un JSON grande con colores sería demasiado lento al depurar. La
consecuencia es que la **primera compilación tarda más**; las siguientes no lo notan. Los tests
de rendimiento del dibujo (`cargo test -p proxy-gui --release --test render_perf`) conviene
correrlos en `release`.

### Versión

La versión que muestra la barra inferior de `proxy-gui` (y `proxy-cli --version`) es la **de la
etiqueta** de la release, no la de `Cargo.toml`: no hace falta editar ningún archivo para
publicar una versión nueva.

```bash
git tag v0.1.10 && git push --tags   # la release compilada dirá 0.1.10
```

Al compilar, `crates/proxy-core/build.rs` elige la primera de estas fuentes:

1. La variable de entorno `APP_VERSION`, para forzar una (`APP_VERSION=1.2.3 cargo build`).
2. La etiqueta que se está compilando en GitHub Actions (`refs/tags/v0.1.10`).
3. `git describe`: en un commit con etiqueta, esa versión (`0.1.9`); tras varios commits más,
   `0.1.9-3-g565e087` (tres commits después de la `v0.1.9`), para no hacer pasar un
   desarrollo por la release.
4. Si no hay etiqueta ni git (por ejemplo, un zip del código), la de `Cargo.toml`.

La `v` inicial de la etiqueta se quita. Solo cuentan las etiquetas con forma `v<número>…`.

El proyecto es un workspace de tres crates:

- `crates/proxy-core`: toda la lógica; no depende de la GUI.
- `crates/proxy-cli`: ejecutable de línea de comandos.
- `crates/proxy-gui`: interfaz egui/eframe.

Este repositorio contiene solo el código. Las reglas del proyecto (`constitución`), las
especificaciones y el diseño viven en el repositorio de especificaciones (SDD), bajo
`.specify/memory/constitution.md`, `specs/001-local-caching-proxy/`,
`specs/002-upstream-targets/`, `specs/003-json-body-editor/`, `specs/004-auto-save-recording/` y
`specs/005-ca-trust-setup/`.
