# Aviso de versión una vez al día e importación por lote

Rama: `feature/update-notice-batch-import` (apilada sobre `feature/shader-wallpaper`).

## 1. Aviso de "nueva versión" una vez al día

**Problema:** al abrir la ventana desde la bandeja del sistema aparecía siempre el popup
"Update X available", porque la comprobación automática corre en cada arranque y la UI abría el
popup cada vez que la ventana se creaba de nuevo.

**Ahora:**
- Nuevo ajuste persistido `update_prompt_last_day` (`AppSettings`, texto `YYYY-MM-DD` del día local;
  vacío = nunca se mostró; archivos de ajustes viejos siguen cargando).
- El popup se abre solo **como máximo una vez por día local**. La UI avisa con el comando
  `updatePromptShown` y el backend guarda el día. El snapshot incluye `updatePromptDue`.
- **No cambia:** el botón "Update X" de la cabecera y el texto en Ajustes siguen visibles todo el
  día mientras haya versión nueva (solo se silencia la ventana emergente automática).
- **No cambia:** **Check Now** siempre muestra el popup si hay versión nueva.
- La app sigue siendo solo-aviso: nunca descarga ni instala nada.
- Limitación: el día se toma de la hora local de Windows (`GetLocalTime`); si se cambia la fecha del
  sistema el popup puede reaparecer.

## 2. Importación por lote (Import Files…)

El diálogo ahora permite seleccionar varios archivos (Ctrl/Shift). Lógica de clasificación en
`crates/scene/src/import_batch.rs` (pura, con tests).

- **1 archivo seleccionado:** comportamiento idéntico al anterior (incluye `.zip`/`.7z` y `.exe`).
- **2 o más archivos:** solo se importan los tipos seguros para agrupar; el resto se omite y el
  aviso lo nombra (máx. 3 nombres + "and N more").

| Tipo | En lote | Motivo |
|---|---|---|
| `.mp4 .mkv .webm .mov .avi .gif` | Sí | Se importan como archivo |
| `.png .jpg .jpeg .webp .bmp` | Sí | Ídem |
| `.html .htm`, `.glsl .frag`, `.model3.json` | Sí | Ídem |
| `project.json`, `scene.json`, `*.pkg` | Sí | Se reemplazan por su carpeta (como antes); si dos archivos son de la misma carpeta cuentan una sola vez |
| `.zip` `.7z` | **No** | Se extraen en el hilo de la ventana (la congelan, y con varios la suma); pueden lanzar un render de vista previa Live2D y pueden contener ejecutables |
| `.exe` | **No** | Código ejecutable; no se importa como efecto de una selección masiva (al aplicarlo sigue pidiendo confirmación nativa) |
| Otros (`.txt`, `.json` sueltos, sin extensión) | **No** | No son wallpapers reconocibles |

Además: se guarda y se re-escanea la biblioteca **una sola vez** por lote, y los wallpapers que ya
estaban en la biblioteca se cuentan aparte ("N already in library"). El aviso (toast) dura más
cuando el mensaje es largo.

## Verificación

- Local (Linux): `cargo test -p frame-scene --lib` (tests de `import_batch` y del día del aviso),
  `rustfmt --edition 2024 --check`, `node --check crates/ui/assets/app.js`.
- Solo CI de Windows puede compilar `frame-ui`/`window.rs` (COM `IFileOpenDialog` con
  `FOS_ALLOWMULTISELECT`), por lo que fmt + clippy + tests completos quedan pendientes de la
  ejecución manual del CI.
- No probado a mano en Windows.

## Prueba manual

- [ ] Abrir desde la bandeja varias veces el mismo día con una versión nueva disponible: el popup sale como mucho la primera vez; el botón "Update X" sigue en la cabecera.
- [ ] **Check Now** con versión nueva: siempre muestra el popup.
- [ ] Import → seleccionar 3 `.mp4`: los 3 aparecen en Installed, aviso "Imported 3 wallpapers".
- [ ] Seleccionar `.mp4` + `.zip` + `.exe`: se importa el mp4 y el aviso nombra el zip y el exe como omitidos.
- [ ] Seleccionar un solo `.zip`: se extrae como antes.
