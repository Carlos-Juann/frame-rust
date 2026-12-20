# Pausa por Escritorio Remoto y modo eco en batería — branch `feature/rdp-pause-eco-battery`

**Fecha:** 2026-12-20 · **Base:** rama `security-hardening` (commit `074bdab`).
**Origen de las ideas:** comportamientos públicos de Lively (GPL-3.0). **No se copió código**: solo se reimplementó el comportamiento en Rust propio (frame-rust es MIT/Apache-2.0).

## Qué agrega

### 1. Pausa durante sesiones de Escritorio Remoto (RDP)
- Ajuste `pause_on_remote_session` (por defecto **activado**).
- Detección: `GetSystemMetrics(SM_REMOTESESSION)`, consultado en cada ciclo de evaluación de pausa (~500 ms). No requiere permisos especiales.
- Razón de pausa nueva: `PauseReason::RemoteSession`. Pausa todos los monitores.
- Prioridad: el bloqueo de sesión (`SessionLocked`) tiene precedencia sobre RDP.
- Interruptor en **Settings → Playback & Rules**: *Pause during Remote Desktop*.

### 2. Modo eco en batería (baja los FPS en vez de pausar)
- Ajuste `battery_eco_fps` (`0` = desactivado, por defecto). Valores válidos al guardar: `0` o `5–60` (se ajusta con `clamp`).
- Se activa solo cuando el equipo está con batería **y** `pause_on_battery` está desactivado (si la pausa en batería está activa, esa tiene prioridad y el eco no hace nada).
- Solo **baja** el límite de FPS, nunca lo sube: `min(fps_configurado, tope_eco)`.
- Selector en **Settings → Playback & Rules**: *Battery eco mode* (Off / 24 / 15 / 10 FPS).

## Alcance real del modo eco (importante)

| Tipo de wallpaper | ¿Aplica el tope? | Motivo |
|---|---|---|
| Scene | Sí | Su bucle controla su propio ritmo |
| Color (`run-color`) | Sí | Ídem |
| Live2D | Sí | Ídem |
| Video (mpv) | No | mpv maneja su propio ritmo de reproducción |
| Web (WebView2) | No | El ritmo lo fija el `requestAnimationFrame` de JS |
| Application | No | Es una ventana de otro proceso |

Extender el eco a video/web queda como trabajo futuro (requeriría tocar mpv y el límite de rAF en JS).

## Cambios por archivo

- `crates/desktop-host/src/pause.rs`: `PausePolicy.{pause_on_remote_session, battery_eco_fps}`, `PauseSignals.remote_session`, `PauseReason::RemoteSession`, `evaluate_fps_cap()`, `query_remote_session()` + 6 tests nuevos.
- `crates/desktop-host/src/host.rs`: `HostFrameEvents.fps_cap` y `DesktopHost.last_fps_cap` (se recalcula en cada refresco de pausa).
- `crates/scene/src/config.rs`: campos nuevos en `AppSettings` (`#[serde(default)]`: los `settings` viejos siguen cargando) + `sanitize()` + 2 tests.
- `crates/tools/src/{main,phase4b,live2d}.rs`: `effective_frame_interval()` reemplaza el intervalo de frame constante en los tres bucles + 1 test.
- `crates/ui/src/{ipc,app}.rs`, `crates/ui/assets/{app.js,index.html}`: nuevos campos en `SaveSettings`, snapshot y controles de UI.

## Verificación

**Hecha en el sandbox (Linux):**
- `rustfmt --edition 2024 --check` sobre todos los archivos tocados: OK.
- `cargo test -p frame-scene --lib config::`: 5/5 OK (incluye los 2 nuevos).
- Arnés Linux con el `pause.rs` real (partes Win32 recortadas) + `effective_frame_interval`: 11/11 tests OK, incluidos los 7 nuevos de lógica.
- `node --check` sobre `app.js`: OK.
- La firma `unsafe fn GetSystemMetrics` y la constante `SM_REMOTESESSION` se leyeron en el código fuente de `windows 0.101.0` (la versión del `Cargo.lock`), módulo `Win32::UI::WindowsAndMessaging`, que ya estaba habilitado en el `Cargo.toml`.

**Verificada en Windows CI (workflow manual CI, run 50657533291, 2026-12-20, sobre la rama `feature/shader-wallpaper` que incluye estos cambios):**
- Compilación del workspace, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace`: OK.

**Todavía NO probada a mano:**
- Comportamiento real en una sesión RDP y con la notebook desenchufada (ver pruebas manuales).

## Pruebas manuales sugeridas
- [ ] **RDP**: conectarse por Escritorio Remoto a la PC con *Pause during Remote Desktop* activado → el wallpaper se pausa; desactivar el ajuste → sigue animando; al cerrar la sesión remota → reanuda.
- [ ] **Eco en batería**: desactivar *Pause on laptop battery power*, elegir *Battery eco mode = 10 FPS*, desenchufar con un wallpaper Scene → baja el uso de GPU/CPU y la animación se ve a ~10 FPS; al enchufar vuelve al ritmo normal.
- [ ] **Prioridad**: con *Pause on laptop battery power* activado, el eco no actúa (el wallpaper se pausa).
- [ ] **Límite de alcance**: con un wallpaper de video o web en batería, el eco no cambia su ritmo (comportamiento esperado).
