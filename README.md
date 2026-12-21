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
| Grabar | `record` | Reenvía a la red y guarda la respuesta |
| Solo caché | `replay` | Responde solo desde lo guardado; sin respuesta guardada devuelve `504` con `X-Proxy-Cache: MISS` |
| Caché si falla la red | `fallback` | Prueba la red; si falla, sirve lo guardado (o `502` con `X-Proxy-Cache: ERROR`) |
| Pasar | `passthrough` | Reenvía sin leer ni escribir la caché |

El modo se puede cambiar en cualquier momento desde la interfaz y afecta a las peticiones nuevas.

## Uso rápido

```bash
cargo build --workspace

# Línea de comandos
cargo run -p proxy-cli -- run --port 8080 --mode record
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
```

Los datos viven en `~/.http-proxy/data` y la CA en `~/.http-proxy/config`
(se cambian con `--data-dir` y `--config-dir`).

## Conjuntos

Las respuestas se organizan en **conjuntos con nombre** (por ejemplo, uno por proyecto). Solo
hay uno activo y cada petición se guarda y se busca únicamente en él. Los **destinos** (ver
más abajo) también pertenecen al conjunto: al cambiar de conjunto cambian los destinos.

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

## Inspeccionar el tráfico

Haz clic en cualquier entrada de la columna **Tráfico** y el panel central muestra la
**petición y la respuesta** completas: método, dirección, estado, cabeceras y cuerpo de cada
una, con botón *Copiar* para el cuerpo. Sirve en **todos los modos**, también en *Pasar* y con
peticiones autenticadas, que no se guardan en la caché.

- El inspector **vive solo en memoria**: no escribe nada en disco y se vacía al cerrar la app.
  Recuerda las últimas 1000 peticiones (y como mucho 64 MB de cuerpos); de una más antigua
  dirá que ya no está disponible. Un cuerpo de más de 8 MB se corta y se avisa.
- Los valores de `Authorization`, `Cookie`, `Set-Cookie` y similares **nunca entran**: la
  cabecera aparece con «oculto» en lugar de su valor.
- La respuesta es la que dio el servidor (o la caché), **sin** las cabeceras CORS que el proxy
  añade para las apps locales.
- Si el cuerpo venía comprimido (`gzip`, `deflate` o `br`) se muestra descomprimido; el JSON se
  muestra con sangría, sin cambiar el orden de sus claves. Otras compresiones (`zstd`) y los
  cuerpos binarios se indican, pero no se pueden mostrar como texto.
- Si la petición también está en *Respuestas guardadas*, el botón *Abrir en respuestas
  guardadas* salta a ella para editarla.

## Editar una respuesta

Desde la interfaz: selecciona una respuesta, cambia estado, cabeceras o cuerpo y pulsa
*Guardar edición*. La edición **tiene prioridad** sobre la grabada y no se pierde si vuelves a
grabar; *Descartar edición* recupera la grabada.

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

## HTTPS

El proxy descifra el HTTPS con una **CA propia** generada en tu máquina la primera vez
(`~/.http-proxy/config/ca/`). La clave privada solo la puede leer tu usuario y nunca sale de la
máquina. Para que tu app acepte el HTTPS del proxy:

1. Exporta el certificado público: `proxy-cli ca export ca.pem` (o el botón en la interfaz).
2. Instálalo y confía en él en tu sistema o app (por ejemplo, en macOS, *Acceso a Llaveros* →
   importar → «Confiar siempre»).

Si la app fija un certificado concreto del servidor (*certificate pinning*), no se podrá grabar
ese tráfico; la interfaz avisa cuando un cliente rechaza el certificado.

## Qué se guarda y qué no

- **No se guarda**: cookies, `Set-Cookie`, `Authorization`, `Proxy-Authorization`, ni las
  cabeceras ni el cuerpo de las **peticiones** (solo método, dirección y un hash del cuerpo).
  (El [inspector](#inspeccionar-el-tráfico) sí muestra la petición completa, pero solo en memoria.)
  Las respuestas a peticiones que llevan cookies o autorización tampoco se guardan.
- **Sí se guarda tal cual**: la dirección completa, incluidos los parámetros
  (`?api_key=...`), porque forman parte de la identidad de la petición. La interfaz marca con ⚠
  las direcciones cuyos parámetros parecen secretos. **Cuidado al compartir una caché.**
- Dos peticiones son la misma si coinciden método, dirección completa y cuerpo; las cabeceras
  no cuentan.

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

## Desarrollo

```bash
scripts/check.sh   # fmt, clippy -D warnings, tests y comprobación de que proxy-core no depende de la GUI
```

El proyecto es un workspace de tres crates:

- `crates/proxy-core`: toda la lógica; no depende de la GUI.
- `crates/proxy-cli`: ejecutable de línea de comandos.
- `crates/proxy-gui`: interfaz egui/eframe.

Este repositorio contiene solo el código. Las reglas del proyecto (`constitución`), las
especificaciones y el diseño viven en el repositorio de especificaciones (SDD), bajo
`.specify/memory/constitution.md`, `specs/001-local-caching-proxy/` y
`specs/002-upstream-targets/`.
