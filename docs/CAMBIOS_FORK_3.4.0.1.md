# Fork 3.4.0.1 (sobre frame-rust 3.4.0)

## Cambios
- Los wallpapers de aplicación (`.exe`) piden confirmación antes de cada ejecución (por defecto: No).
- Las versiones release solo cargan `libmpv-2.dll` y `frame-tools.exe` desde la carpeta del programa (o una ruta indicada).
- Los wallpapers web no pueden redirigir la página ni abrir ventanas.
- El aviso de versión nueva se abre solo una vez al día ("Buscar ahora" siempre lo muestra).
- Botón para invertir el orden de la biblioteca.
- GitHub Actions solo manual y solo ZIP portable de Windows.

El aviso de actualizaciones sigue consultando el repositorio del autor.
- Política de seguridad de contenido (CSP) en la interfaz.
- Pausa durante sesiones de Escritorio Remoto (activada por defecto).
- Modo eco en batería: tope de FPS en escenas, Live2D y colores.
- Wallpapers de shader estilo Shadertoy (`.glsl` / `.frag`), con ejemplos en `docs/examples/shader-wallpapers` y guía en `docs/SHADER_WALLPAPERS.md`. Admiten velocidad y espejo; no usan texturas (`iChannel`) ni varias pasadas.

## Probar a mano
- Aplicar un wallpaper `.exe`: aparece la confirmación.
- El portable encuentra `libmpv-2.dll` y `frame-tools.exe` en `bin`.
- Wallpapers web y video funcionan igual que antes.
