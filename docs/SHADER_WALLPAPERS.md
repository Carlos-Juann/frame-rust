# Wallpapers de shader (estilo Shadertoy) — branch `feature/shader-wallpaper`

**Fecha:** 2026-12-20 · **Base:** rama `feature/rdp-pause-eco-battery` (reutiliza la pausa por RDP y el modo eco en batería).
**Origen de la idea:** brecha 3 del análisis de Lively/DiyarDesk (GPL-3.0). **No se copió código**: solo se usaron los nombres públicos de las entradas de Shadertoy (`iTime`, `iResolution`, …) y se escribió todo desde cero. Los shaders de `docs/examples/` son originales.

## Qué es

Un wallpaper de tipo **Shader** es un único archivo `.glsl` o `.frag` que define

```glsl
void mainImage(out vec4 fragColor, in vec2 fragCoord)
```

igual que la pestaña *Image* de Shadertoy. Se agrega **junto** a los tipos existentes (Scene, Video, Web, Application, Live2D); no reemplaza nada.

## Entradas disponibles

| Nombre | Tipo | Contenido |
|---|---|---|
| `iResolution` | `vec3` | ancho y alto del monitor en píxeles (z = 1) |
| `iTime` | `float` | segundos animados; **no avanza mientras está en pausa** |
| `iTimeDelta` | `float` | segundos desde el cuadro anterior |
| `iFrame` | `int` | contador de cuadros dibujados |
| `iFrameRate` | `float` | FPS medidos (promedio suavizado) |
| `iMouse` | `vec4` | `xy` = cursor en píxeles (origen abajo-izquierda); `z`/`w` = posición del clic, positivos mientras el botón izquierdo está apretado **sobre el escritorio** (convención de Shadertoy) |
| `iDate` | `vec4` | año, mes (0–11), día, segundos desde la medianoche local |

`fragCoord` tiene origen abajo-izquierda, como en Shadertoy. Si el archivo trae `#version` o redeclara `uniform ... iTime;`, esas líneas se descartan solas.

## Cómo se usa

- **Desde la UI:** importar un `.glsl`/`.frag` (botón Import o arrastrar y soltar), un `.zip`/`.7z` que lo contenga, o una carpeta con `project.json` (`"type": "shader"`, `"file": "shader.glsl"`). Ejemplos listos en `docs/examples/shader-wallpapers/` (`plasma`, `aurora`, `mouse-ripples`).
- **Desde la línea de comandos:** `frame-tools run-shader <archivo|carpeta> [--fps 30] [--speed 1.0] [--seconds N] [--high-perf]`, o `frame-tools run-wallpaper <ruta>`.
- **Velocidad:** el control *Playback Speed* del Inspector multiplica `iTime` (0.25×–2×). *Alignment* no aparece porque el shader siempre llena la pantalla.
- **Recargar sin reiniciar:** editar el `.glsl` y elegir **Reload** en el menú de la bandeja. Si la edición tiene un error, sigue corriendo la versión anterior y el error sale por consola.
- **Errores:** si el shader no compila, el worker termina **antes** de tocar el escritorio y muestra el error con el número de línea de *tu* archivo (no del código envuelto).

## Alcance de la versión 1 (límites explícitos)

- **Sin `iChannel0..3`** (texturas, buffers, video, audio, teclado), `iChannelTime`, `iChannelResolution`, `iSampleRate` ni multipasada (`Buffer A–D`). Un shader que los use se rechaza con un mensaje claro; nunca se ignoran en silencio. Muchos shaders de Shadertoy con ruido por textura no funcionarán todavía.
- **Una sola pasada de imagen**, a la resolución nativa del monitor. En pantallas 4K un shader pesado consume mucha GPU; no hay aún un factor de escala de render.
- **Parser:** lo que acepte el front-end GLSL de `naga`. Algunas construcciones raras de GLSL pueden fallar (se informa el error).
- **Pausa y ahorro:** respeta todo lo existente (pantalla completa, maximizada, batería, bloqueo, RDP) y el **modo eco en batería** (el bucle del shader fija su propio ritmo, igual que Scene/Color/Live2D).

## Nota de seguridad

- Un shader **no ejecuta código del sistema**: corre solo en la GPU, sin acceso a archivos, red ni procesos. Por eso importar un `.glsl` **no** pide la confirmación que sí pide un `.exe`.
- Riesgo residual: un shader malicioso o mal escrito puede tener bucles muy costosos y **colgar la GPU unos segundos** (Windows la reinicia por TDR). No es una fuga ni una ejecución de código, pero conviene probar shaders de terceros antes de dejarlos como fondo. Entrada acotada: máximo 256 KiB por archivo.

## Cambios por archivo

- `crates/render/src/shadertoy_glsl.rs` (**nuevo**, sin dependencias de GPU): envoltorio GLSL 450, detección de entradas no soportadas, traducción con `naga` (GLSL → WGSL), empaquetado del bloque de uniforms (`4 × vec4`), `MouseTracker` y 13 tests.
- `crates/render/src/shadertoy.rs` (**nuevo**): `ShadertoyRenderer` (pipeline `wgpu` de un triángulo a pantalla completa, un solo buffer de uniforms compartido por todos los monitores).
- `crates/render/src/scene_renderer.rs`: `SceneMonitorSurface::render_with()` (adquiere el cuadro, llama a un closure y presenta) y `size()`. No se tocó el código existente.
- `crates/desktop-host/src/clock.rs` (**nuevo**): `local_date_parts()` (`GetLocalTime`) para `iDate`; se habilita la feature `Win32_System_SystemInformation`.
- `crates/tools/src/shader.rs` (**nuevo**): subcomando `run-shader` (modelado sobre el runner de Live2D: pausa, eco, bandeja, varios monitores, recuperación de superficie perdida).
- `crates/scene/src/{project,library}.rs`: `WallpaperType::Shader` (`"type": "shader"`, o extensión `.glsl`/`.frag`), detección en carpetas sin `project.json` antes de las imágenes de vista previa, etiqueta `Shader`.
- `crates/tools/src/{main,phase5}.rs`: registro del subcomando y despacho en `run-wallpaper`.
- `crates/ui/src/{ipc,app,window,archive}.rs`, `crates/ui/assets/{app.js,index.html}`: etiqueta, filtro de biblioteca, importación (diálogo, arrastrar y soltar, archivos comprimidos), control de velocidad.
- `docs/examples/shader-wallpapers/`: tres ejemplos originales con `project.json` y vista previa.

## Verificación

**Hecha en el sandbox (Linux):**
- `cargo test -p frame-scene --lib`: 25/25 OK (incluye los tests nuevos de tipo/detección y la validación de los ejemplos).
- Arnés Linux con el `shadertoy_glsl.rs` real y `naga` 31.0.1: **13/13 tests OK** (shader clásico de Shadertoy, raymarcher con `inout`/`const`/arrays, `#define`, bucles, entradas redeclaradas, tildes y CRLF, rechazo de `iChannel`, línea de error correcta, módulo WGSL completo que valida y tiene ambos *entry points*, empaquetado de uniforms, convención de `iMouse`).
- Arnés GPU Linux con el `shadertoy.rs` **real** sobre `wgpu` 31.0.1 (backend GL, rasterizador por software llvmpipe): los tres ejemplos se renderizan a una textura y se leyeron los píxeles. Se comprobó visualmente que el origen de `fragCoord` y de `iMouse` está abajo-izquierda (los anillos de `mouse-ripples` quedan centrados en la posición pedida). Las vistas previas de los ejemplos salen de ese render.
- `rustfmt --edition 2024 --check` sobre todo lo tocado; `node --check` sobre `app.js`.

**Verificado en Windows CI (workflow manual CI, run 50657533291, 2026-12-20):**
- Compilación de todo el workspace (incluidos `shader.rs`, `clock.rs` y la UI), `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace`: OK.

**Todavía NO probado a mano:**
- El bucle `run-shader` con ventanas reales: DirectComposition/DX12, varios monitores, pausa, bandeja y Reload.
- Rendimiento real (GPU/CPU) de los ejemplos sobre DX12.

## Pruebas manuales sugeridas
- [ ] Importar `docs/examples/shader-wallpapers/aurora` → aparece en la biblioteca con etiqueta *Shader* y su vista previa; al aplicarlo anima a ~30 FPS.
- [ ] `mouse-ripples`: los anillos siguen el cursor y se intensifican con el botón izquierdo apretado sobre el escritorio; no reaccionan a clics dentro de otras aplicaciones.
- [ ] Pausa: abrir una app a pantalla completa → se pausa; al cerrarla, la animación continúa donde estaba (sin salto de `iTime`).
- [ ] Reload: editar `shader.glsl` (cambiar un color) → **Reload** en la bandeja lo aplica; introducir un error de sintaxis → sigue la versión anterior y la consola muestra la línea.
- [ ] Un shader con `iChannel0` → el worker termina con el mensaje de "unsupported Shadertoy feature" sin dejar el escritorio en blanco.
- [ ] Varios monitores: un único shader se dibuja en todos con su propia resolución.
- [ ] Modo eco en batería (10 FPS) con un shader → baja el consumo.
