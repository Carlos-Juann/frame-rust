# Efecto espejo (Mirror)

Rama: `feature/mirror-effect` (apilada sobre `feature/update-notice-batch-import`).

Nuevo selector **Mirror** en el Inspector, justo debajo de **Alignment**:
`Off` (por defecto) · `Horizontal` (izquierda↔derecha) · `Vertical` (arriba↔abajo) · `Both`.
Es por wallpaper (igual que Alignment y Playback Speed): se guarda en
`wallpaper_display[<ruta>].mirror` (`none|horizontal|vertical|both`). Los archivos de ajustes
viejos siguen cargando (campo ausente = `none`). Al cambiarlo se recarga el wallpaper activo.

## Qué tipos lo soportan y cómo

| Tipo | Cómo se espeja | Costo con el espejo activo |
|---|---|---|
| Scene (Wallpaper Engine) | Se dibuja a una textura intermedia y un pase de pantalla completa la copia invertida al swapchain (`crates/render/src/mirror.rs`) | 1 textura del tamaño del monitor + 1 pase extra por frame |
| Live2D | Igual que Scene | Ídem |
| Shader (Shadertoy) | Igual que Scene | Ídem |
| Video | `libmpv` con `vf=lavfi=[hflip]` / `[vflip]` / `[hflip,vflip]` | **Pasa de zero-copy a `d3d11va-copy`** (la decodificación sigue en GPU pero con copia a memoria del sistema): algo más de CPU/GPU por frame |
| Imagen / GIF (y video si no hay `libmpv`) | CSS `transform: scale(-1, 1)` en el visor WebView | Despreciable |
| Web, Application | **No soportado** (tampoco tienen Alignment) | — |

Con el espejo en `Off` no cambia nada: las escenas siguen dibujando directo al swapchain y el
video sigue en zero-copy.

## Interacción con el cursor

En Scene y Shader el cursor también se espeja (la imagen en pantalla es la espejada, así que los
efectos que siguen al mouse siguen apareciendo bajo el puntero). Límite conocido: los clics que
reenvía SceneScript (`cursorClick`/`cursorDown`) no se espejan; solo la posición del puntero.

El texto dentro del wallpaper (relojes, etc.) también sale espejado, como es esperable en un espejo.

## Verificación

- Local (Linux, GPU de software llvmpipe): el pase de copia real (`mirror.rs`) se probó contra un
  patrón asimétrico para los 4 modos: resultado idéntico píxel a píxel (diferencia máxima 0) y una
  sola llamada de dibujo por frame.
- Tests unitarios (`cargo test -p frame-scene`, `-p frame-video`): parseo de modos, persistencia
  por wallpaper sin pisar Alignment/Speed, compatibilidad con archivos viejos, filtro `vf` de mpv.
- IPC: el comando `saveWallpaperDisplay` acepta `mirror` opcional (payloads viejos siguen válidos).
- CI de Windows (run 50666963694): fmt + clippy `-D warnings` + `cargo test --workspace` OK, así que
  `render`/`tools`/`ui`/`web` compilan y el test del CSS pasa. El comportamiento real en pantalla,
  `libmpv` y WebView2 **no están probados a mano**.

## Prueba manual

- [ ] Scene: poner Mirror = Horizontal → la escena se ve espejada; Off → vuelve igual que antes.
- [ ] Live2D y Shader: lo mismo; en `mouse-ripples` las ondas deben seguir saliendo bajo el cursor.
- [ ] Video `.mp4` con `libmpv`: Horizontal / Vertical / Both; comprobar que no queda negro y
      medir el consumo vs Off (se espera algo más alto).
- [ ] Imagen y GIF: se espejan.
- [ ] Reiniciar la app: la opción se conserva por wallpaper.
- [ ] Multi-monitor (Per Display / Clone / Span): todos los monitores se espejan.
