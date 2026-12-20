# Orden de Installed y "Remove from Installed"

Rama: `feature/installed-sort-remove` (apilada sobre `feature/mirror-effect`).

## 1. Orden en la pestaña Installed

El selector de orden tiene ahora cuatro criterios: **Name**, **Type**, **Source** y **Date**.
Junto al selector hay un botón que invierte el sentido del criterio elegido:

| Criterio | Ascendente (botón) | Descendente (botón) |
|---|---|---|
| Name / Type / Source | `A → Z` | `Z → A` |
| Date | `Old → New` (más viejo primero) | `New → Old` (más nuevo primero) |

- El descendente es el **espejo exacto** del ascendente (también los desempates por nombre).
- **Date** es la fecha de modificación del archivo o carpeta del wallpaper (para carpetas
  cuenta también `project.json`, así un wallpaper recién descargado o extraído queda como
  "nuevo"). No es "fecha en que lo agregaste a la app": esa fecha no se guardaba y no se
  inventó una. Si el sistema no puede leer la fecha, el valor es `0` (queda al principio en
  ascendente).
- La elección no se guarda entre sesiones (igual que el criterio de orden que ya existía).

## 2. Clic derecho → Remove from Installed

Reemplaza al viejo "Remove from Library" (que solo aparecía en importados) y funciona para
**cualquier** wallpaper de Installed. Pide confirmación, detiene el wallpaper si estaba activo
y limpia todo lo que frame-rust guarda sobre él:

| Qué | Acción |
|---|---|
| Registro de importado (`imported_wallpapers`) | se quita |
| Favorito | se quita |
| Playlists (todas las que lo contengan) | se quita de cada una |
| Asignaciones por monitor | se quitan |
| Propiedades, audio y display (alineación, velocidad, espejo) guardados | se borran |
| Miniaturas en caché (`%LOCALAPPDATA%\frame-rust\thumbs\<clave>_*.jpg`) | se borran |
| **Copia propia de la app** (carpeta/archivo dentro de `%LOCALAPPDATA%\frame-rust\downloads\` o `\catalog\`: descargas, catálogo gratuito, archivos `.zip/.7z` extraídos) | **se borra** |
| **Cualquier otro archivo** (Steam Workshop, WE Presets, carpetas de biblioteca propias, archivos/carpetas importados, el `.zip/.7z` original) | **nunca se toca** |

Para los que no son copia propia, como el archivo sigue en su lugar (y la biblioteca lo
volvería a encontrar al reescanear), se agrega a una lista de **ocultos**
(`hidden_wallpapers`, claves normalizadas). Instalados no los muestra.

- **Restaurar**: *Settings → Library & System → Hidden wallpapers → Restore all*.
- Volver a **importar** el mismo archivo/carpeta también lo des-oculta.
- Si la copia propia no se puede borrar (archivo en uso, permisos), el wallpaper se oculta
  igual y el aviso lo dice; no queda a medias.
- Solo se pueden quitar elementos que estén listados en Installed; el borrado usa la misma
  comprobación estricta que **Delete from Disk** (`is_managed_deletable_path`: dentro de
  `downloads`/`catalog`, nunca la raíz).

Los ajustes viejos siguen cargando (`hidden_wallpapers` ausente = lista vacía).

## Verificación hecha

- Linux: `cargo test -p frame-scene` (purga completa sin tocar otros wallpapers, ocultar/
  restaurar/re-importar, ida y vuelta de ajustes y carga de ajustes viejos), clippy `-D warnings`
  y rustfmt limpios; `node --check` del JS; simulación del comparador (para los 4 criterios el
  descendente es el espejo exacto del ascendente).
- CI de Windows (run 50677266882, verde): fmt, clippy `-D warnings` y tests de todo el workspace,
  incluido `frame-ui` (parseo de los nuevos comandos IPC, emparejado de miniaturas en caché);
  `frame-ui` no compila en Linux.
- **No probado a mano en Windows.**

## Checklist manual

- [ ] Orden: probar Name/Type/Source/Date con el botón en ambos sentidos; el segundo clic invierte exactamente la lista.
- [ ] Clic derecho en un importado (`.mp4`) → Remove from Installed → desaparece, el `.mp4` sigue en su carpeta; favorito/playlist asociados desaparecen.
- [ ] Mismo en un wallpaper de Steam Workshop → desaparece de Installed, la carpeta de Steam intacta; *Hidden wallpapers* muestra `1`; **Restore all** lo devuelve.
- [ ] En un wallpaper descargado (Wallhaven/NASA/Catálogo) → se borra su copia en `%LOCALAPPDATA%\frame-rust\downloads` o `catalog`.
- [ ] Importar un `.zip` y quitarlo → se borra la carpeta `import-...` extraída, el `.zip` original queda.
- [ ] Quitar el wallpaper que está activo → se detiene sin errores y el escritorio no queda con un cuadro colgado.
