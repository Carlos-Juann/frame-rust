# Justify: pegar el wallpaper a la izquierda, derecha o centrado

Rama: `feature/wallpaper-justify` (apilada sobre `feature/installed-sort-remove`).

Nuevo selector **Justify** en el Inspector, justo arriba de **Mirror**: `Left` · `Center`
(por defecto) · `Right`. Es por wallpaper (igual que Alignment, Mirror y Playback Speed) y se guarda
en `wallpaper_display[<ruta>].justify` (`left|center|right`). Los ajustes viejos siguen cargando
(campo ausente = `center`, o sea el comportamiento de siempre). Al cambiarlo se recarga el
wallpaper activo.

## Cuándo se nota

Justify solo mueve la imagen **en horizontal** y solo si la imagen no coincide exactamente con la
pantalla:

| Alignment | Qué hace Justify |
|---|---|
| **Contain** (Fit) | La imagen queda pegada a la izquierda o derecha y las barras vacías pasan todas al otro lado |
| **Center (1:1)** | Igual: tamaño original pegado a un lado |
| **Cover** (Fill) | Elige qué parte sobrevive al recorte: con `Left` ves el borde izquierdo del wallpaper y se recorta lo de la derecha (y al revés). En un monitor apaisado con un wallpaper también apaisado no hay recorte horizontal y no se nota |
| **Stretch** | Nada que justificar (llena toda la pantalla) |

## Qué tipos lo soportan y cómo

| Tipo | Cómo |
|---|---|
| Scene (Wallpaper Engine) | La ventana de proyección se desliza sobre la escena (`JustifyMode::view_offset`). Solo cámara ortográfica; las escenas con cámara en perspectiva siguen centradas |
| Live2D | El modelo se dibuja con su borde contra el borde de la pantalla (`compute_model_mvp_justified`) |
| Video | `libmpv` `video-align-x` (-1 / 0 / 1); funciona también con Fill (panscan) |
| Imagen / GIF (y video si no hay `libmpv`) | CSS `object-position` en el visor WebView |
| Shader, Web, Application | **No** (no tienen Alignment; un shader siempre llena la pantalla) |

Sin costo extra de rendimiento: es solo una traslación, no agrega pases ni copias.

## Interacción con Mirror

Justify describe **dónde queda la imagen en pantalla**, ya espejada. Si activás Mirror horizontal
y pedís `Left`, el wallpaper queda a la izquierda de la pantalla (con la imagen invertida).
Internamente Scene, Live2D e imagen/GIF intercambian izquierda/derecha antes de espejar
(`JustifyMode::for_mirrored`); en Video `libmpv` espeja antes de ubicar, así que no hace falta.

## Verificación hecha

- Linux: `cargo test -p frame-scene` (45 tests; entre ellos el parseo/guardado/carga de ajustes
  viejos, el intercambio con Mirror y la matemática de ventana: recorte y barras, ambos lados,
  ajuste exacto = sin movimiento), `cargo test -p frame-video` (valor de `video-align-x`),
  clippy `-D warnings` sobre `frame-scene`, rustfmt de todo el workspace, `node --check`.
- CI de Windows (run 50681979416, verde; el primer intento falló por clippy `too_many_arguments` en `Live2DRenderBundle::build` y se corrigió): fmt, clippy `-D warnings` y tests de todo el workspace. Esos crates no compilan en Linux: `frame-render` (Scene/Live2D, incluido
  el test de la matriz de Live2D), `frame-web` (`object-position`), `frame-tools`, `frame-ui`.
- **No probado a mano en Windows.** Dos puntos a mirar en la prueba manual: que `libmpv`
  (embebido con `wid`) respete `video-align-x` con Fit/Fill/Center, y que las escenas
  se vean bien al pegarlas a un lado.

## Checklist manual

- [ ] Video 16:9 en monitor 16:9 con **Contain**: sin barras, Justify no cambia nada (esperado).
- [ ] Video vertical o cuadrado, **Contain**: `Left` → pegado a la izquierda y barra a la derecha; `Right` → al revés; `Center` → como siempre.
- [ ] Video 21:9 (o escena panorámica) con **Cover** en un monitor 16:9: `Left` / `Right` muestran el borde izquierdo / derecho.
- [ ] Imagen y GIF: los mismos casos que el video.
- [ ] Scene (cámara ortográfica) con **Contain** y con **Cover**; verificar que fondos, partículas y capas a pantalla completa acompañan.
- [ ] Live2D con **Contain**: el personaje pegado a la izquierda / derecha.
- [ ] Justify `Left` + Mirror `Horizontal`: el wallpaper sigue quedando a la izquierda de la pantalla.
- [ ] Shader: la fila Justify no aparece.
- [ ] Cambiar Justify con el wallpaper activo lo recarga; el valor persiste al reiniciar.
