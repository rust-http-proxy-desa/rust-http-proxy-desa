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
hay uno activo y cada petición se guarda y se busca únicamente en él.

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
  Las respuestas a peticiones que llevan cookies o autorización tampoco se guardan.
- **Sí se guarda tal cual**: la dirección completa, incluidos los parámetros
  (`?api_key=...`), porque forman parte de la identidad de la petición. La interfaz marca con ⚠
  las direcciones cuyos parámetros parecen secretos. **Cuidado al compartir una caché.**
- Dos peticiones son la misma si coinciden método, dirección completa y cuerpo; las cabeceras
  no cuentan.

## Si la interfaz no abre

Si `proxy-gui` se cierra sin mostrar nada, el motivo queda en
`~/.http-proxy/config/proxy-gui.log` (en Windows,
`C:\Users\<usuario>\.http-proxy\config\proxy-gui.log`). En Windows, además, aparece un
cuadro de diálogo con el error.

Lo más habitual es que no haya una tarjeta gráfica compatible, por ejemplo en una máquina
virtual sin aceleración 3D o por Escritorio remoto. Activa la aceleración 3D o prueba otro
backend gráfico con la variable `WGPU_BACKEND` (`dx12`, `vulkan` u `opengl`):

```powershell
$env:WGPU_BACKEND="opengl"; .\proxy-gui.exe
```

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
`.specify/memory/constitution.md` y `specs/001-local-caching-proxy/`.
