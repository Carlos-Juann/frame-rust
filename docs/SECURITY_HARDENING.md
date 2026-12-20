# Endurecimiento de seguridad — branch `security-hardening`

**Fecha:** 2026-12-20 · **Base:** commit `bca81ee` (v2.3.1), idéntico al `main` de `aliumutidiz/frame-rust`.
**Método:** revisión estática del código. No se ejecutó código del repositorio.

## Veredicto de la auditoría

No se encontró código malicioso ni acciones ilegales. Es un motor de wallpapers animados para Windows (Rust). Sí había cinco debilidades de seguridad reales; este branch las corrige.

### Qué se verificó y está limpio

- El fork no diverge del upstream: sin commits propios ni código inyectado.
- 397 crates, todas de crates.io; sin dependencias git ni rutas externas; el release usa `--locked`.
- Red: solo WinHTTP/HTTPS hacia `api.github.com`, `steamcommunity.com` y wallhaven / NASA / Wikimedia (lista blanca). Sin telemetría ni claves hardcodeadas.
- Sin keylogger: el input crudo es solo de mouse; hotkeys Ctrl+Alt+P / M / N.
- Sin inyección ni escalada de privilegios (`WriteProcessMemory`, `CreateRemoteThread`, bypass de UAC: ausentes).
- Audio: loopback WASAPI de la salida del sistema (no el micrófono), solo en memoria.
- Autostart por Tarea Programada con privilegios mínimos, solo si el usuario lo activa.
- Extracción de archivos con protección zip-slip y límites de 1 GiB / 5000 archivos.
- Scripts QuickJS con límites de memoria, pila y tiempo; sin acceso a archivos ni red.
- `libmpv-2.dll` fijado por SHA-256 en el release.

## Hallazgos y correcciones

| # | Severidad | Hallazgo | Corrección |
|---|---|---|---|
| 1 | Media | XSS: `wp.title` (del `project.json` del wallpaper) entraba a `innerHTML` sin CSP | `escapeHtml()` en los dos sinks + CSP en `index.html` |
| 2 | Media-baja | Un `.exe` dentro de un zip/7z importado se ejecutaba como wallpaper sin preguntar | Diálogo nativo de confirmación (botón por defecto **No**) en el worker |
| 3 | Media-baja | Updater sin verificación de hash, redirecciones HTTPS→HTTP, PowerShell oculto con `-ExecutionPolicy Bypass` | Updater solo-aviso: no descarga ni instala |
| 4 | Baja | DLL planting: `libmpv` y `frame-tools.exe` con rutas de respaldo relativas al directorio actual / PATH | Esas rutas existen solo en builds debug |
| 5 | Baja | Wallpapers web con SmartScreen y detección de phishing desactivados y sin control de navegación | Protecciones reactivadas + navegación y popups restringidos |

### 1. XSS (`crates/ui/assets/app.js`, `index.html`)
- `escapeHtml()` escapa `& < > " '` y `` ` ``; se aplica a todo lo interpolado en los dos `innerHTML` dinámicos. Los números pasan por `Number()`.
- CSP por `<meta>`: `default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; media-src 'self' blob: https:; font-src 'self' data:; connect-src 'self'; object-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'`.

### 2. Confirmación para `.exe` (`desktop-host/app_embed.rs`, `tools/phase5.rs`)
- `AppWallpaperConfig::confirm_launch()` muestra un `MessageBoxW` con la ruta y los argumentos. `launch_into` rechaza lanzar mientras `user_confirmed` sea `false`.
- `cmd_run_app` lo pide antes de crear ventanas. No hay flag para saltearlo. Está en el worker, así que cubre UI, auto-resume, playlists, tray, hotkeys, presets que redirigen a una app y CLI.
- Con esto, cada vez que se lanza un wallpaper de aplicación aparece el diálogo, también al iniciar sesión si estaba asignado. Si se responde tarde, el wallpaper anterior puede retirarse tras ~12 s (`RETIRING_WORKER_MAX_WAIT`).

### 3. Updater solo-aviso (`ui/updater.rs`, `app.rs`, `ipc.rs`, UI)
- Solo consulta `api.github.com/.../releases/latest` (HTTPS, tope de 1 MiB) y muestra versión y notas. Eliminados: descarga del MSI, script PowerShell, `msiexec`, relanzado, barra de progreso.
- El comando `OpenUpdatePage` (`openUpdatePage`) abre una **URL fija** armada en el backend: `https://github.com/<owner>/<repo>/releases/latest`. Nunca una URL tomada de la respuesta de red.
- El updater sigue consultando el upstream (`GITHUB_REPO_OWNER` / `GITHUB_REPO_NAME` en `updater.rs`). Para que avise de releases de este fork, hay que cambiar esas constantes.

### 4. DLL planting (`video/mpv_ffi.rs`, `video/error.rs`, `ui/supervisor.rs`)
- En release, `libmpv` se carga solo desde `--mpv-dll`, `FRAME_MPV_DLL` o rutas absolutas junto al ejecutable (y `bin\`). Los respaldos `third_party/mpv/...` y los nombres sueltos quedan bajo `#[cfg(debug_assertions)]`.
- En release, `resolve_worker_executable()` solo devuelve `bin\frame-tools.exe` o `frame-tools.exe` junto al ejecutable de la UI; si no existe, devuelve la ruta absoluta esperada. El padre y `target/release|debug` quedan solo en debug.
- El empaquetado ya instala `bin\frame-tools.exe` y `bin\libmpv-2.dll`, por lo que el release no cambia.

### 5. WebView2 (`web/host.rs`, `web/media_host.rs`, `web/protocol.rs`)
- Se quitaron `msSmartScreenProtection` de `--disable-features` y `--disable-client-side-phishing-detection`. Ambos hosts mantienen argumentos idénticos (requisito para evitar `0x8007139F`). La UI usa otra carpeta de datos (`webview-ui`) y solo carga contenido local; no se tocó.
- `is_local_origin_url()` + `with_navigation_handler`: la navegación de nivel superior solo puede ir a `https://frame.localhost/…` (o `https://framemedia.localhost/…`) y `about:blank`. Rechaza otros hosts, `http:`, `file:`, `javascript:`, `data:`, puertos y engaños tipo `frame.localhost.evil.com` o `frame.localhost@evil.com`.
- `with_new_window_req_handler` devuelve `Deny`; cada bloqueo se registra con `tracing::warn!`.
- **No se restringe** el tráfico de subrecursos (imágenes, scripts, `fetch`/XHR, iframes), porque muchos wallpapers lo necesitan. Un wallpaper web puede seguir haciendo pedidos de red; no puede redirigir la página ni abrir ventanas.
- Costo: SmartScreen envía a Microsoft las URL a las que navega el WebView2 y consume algo de memoria.

## Política de compilación: todos los ejecutables los genera GitHub

Los ejecutables (`frame-rust.exe`, `bin\frame-tools.exe`, el instalador MSI y el ZIP portable) se generan **solo en GitHub Actions**, en runners de GitHub, con `.github/workflows/release.yml`.

**Ningún push ni pull request dispara una compilación.** Los builds se hacen solo cuando el mantenedor lo decide:

| Disparador | Qué hace |
|---|---|
| Ejecución manual (pestaña *Actions* → *Release* → *Run workflow*, elegir branch) | Compila y sube los archivos como **artefactos del workflow** (30 días). No publica Release. Versión: `v<versión de Cargo.toml>-dev.<n.º de ejecución>` |
| Tag `v*` (p. ej. `v2.3.2`), creado a propósito | Compila, calcula SHA-256, atesta la procedencia y **publica una GitHub Release** |

Además:
- `ci.yml` (fmt + clippy `-D warnings` + tests en Windows) es **solo manual** (*Actions* → *CI* → *Run workflow*). Conviene correrlo antes de mergear o de crear un tag.
- `scripts/build-release.ps1` se niega a correr fuera de GitHub Actions salvo que se pase `-AllowLocal` (solo para depurar el empaquetado; no distribuir su resultado).
- `cargo build` local sigue siendo válido para desarrollar y probar; esos binarios no son una distribución oficial.
- Cada build de Actions atesta la procedencia (`actions/attest-build-provenance`). Se puede comprobar un archivo descargado con `gh attestation verify <archivo> --repo Carlos-Juann/frame-rust`.

## Qué no se pudo verificar

- La revisión se hizo sin compilar para Windows. Se comprobó formato con `rustfmt`, firmas de la API `windows 0.101` y `wry 0.58.2` contra su código fuente, y la lógica pura (updater, validación de URLs) con tests en un crate aparte. **El primer resultado real de `cargo clippy` y `cargo test --workspace` es el de `ci.yml` en este branch.**
- La CSP y el bloqueo de navegación no se probaron en ejecución. Abrir la UI con `frame-ui --devtools` (F12) y revisar la consola por violaciones de CSP; probar wallpapers web con iframes o enlaces externos y mirar el log por mensajes `blocked web wallpaper …` inesperados.
- Los cambios con `cfg(debug_assertions)` (hallazgo 4) solo se ejercitan en builds release: verificar que el MSI y el portable encuentran `libmpv-2.dll` y `frame-tools.exe`.
- No se leyó línea por línea `scene_renderer.rs` (~11 mil líneas de render GPU) ni el código de las dependencias.

## Licencias

Código MIT / Apache-2.0; conservar `LICENSE-*` y `THIRD_PARTY_NOTICES.txt` (libmpv LGPL, enlazado dinámicamente). Wallhaven figura como "Personal Use" en el código. El explorador de Workshop parsea HTML de steamcommunity.com: no es ilegal, pero conviene revisar los términos de Steam. Esto no es asesoramiento legal.
