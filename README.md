# frame-rust lite 3.4.0.10

Imágenes y videos MP4 como fondo de escritorio de Windows, con el menor consumo de memoria posible.
Versión reducida de [frame-rust](https://github.com/aliumutidiz/frame-rust), escrita en Rust sobre
componentes propios de Windows (WIC, Media Foundation, Win32). Sin WebView2 ni libmpv.

## Uso

1. Descomprimir el ZIP en una carpeta y ejecutar `frame-rust-lite.exe`.
2. En el Explorador, seleccionar uno o varios archivos → clic derecho → **Agregar a frame-rust lite**
   → elegir la playlist o **Nueva lista…**. En Windows 11 está en **Mostrar más opciones**
   (o Mayús + clic derecho).
3. En la ventana: un clic en un archivo lo muestra; doble clic en una playlist la reproduce.

Cerrar la ventana la deja en la bandeja del sistema. Para salir: clic derecho en el ícono → **Salir**.

## Qué hace

- Imágenes (jpg, png, bmp, webp) y video mp4, el mismo en todos los monitores.
- Cambio automático cada 10 s a 1 día, o nunca. Un video se repite hasta que toca cambiar.
- Play, stop, anterior, siguiente y silenciar (arranca silenciado).
- Alineación (Cover, Contain, Stretch, Center, Best Fit), espejo y posición horizontal y vertical,
  por archivo. Con **TODOS** se aplican a todos y reemplazan lo guardado.
- Playlists: crear, renombrar y borrar; quitar varios archivos a la vez (Supr).
- Se pausa con ahorro de energía o batería, plan Economizador, modo de máxima eficiencia,
  pantalla apagada, suspensión o sesión bloqueada.
- Cada vez que arranca muestra el fondo siguiente al último.

## Intervalo e inicio con Windows

El cambio automático se indica en **Minutos** (0 = nunca). **Iniciar con Windows** abre la lite en la
bandeja al iniciar sesión.

## Alineación: solo se guardan las diferencias

**TODOS** define la configuración fija. Después, con la casilla sin marcar, se guarda una entrada solo
para los archivos que difieran de ella. Esto se escribe en el `settings.json` de frame-rust
(`framing_for_all` y `wallpaper_display`) y se quitan las entradas repetidas que haya dejado la versión
completa. Antes del primer cambio queda el original en `settings.json.before-lite`. La versión completa,
por ahora, muestra la configuración fija en todos los archivos.

## Playlists compartidas con frame-rust

Las playlists se guardan en `%APPDATA%\frame-rust\settings.json`, el archivo de la versión completa:
lo que se crea en una aparece en la otra. La lite solo cambia las playlists y, para que la versión
completa pueda mostrar los archivos, los registra en su biblioteca. Antes del primer cambio de cada
sesión deja una copia en `settings.json.lite-backup`.

Con la versión completa abierta (también en la bandeja), la lite no escribe: lo que se agregue con clic
derecho se ve y se reproduce en la lite, y se guarda cuando se cierre. Para renombrar, borrar o quitar
hay que cerrarla.

**Aleatorio** (casilla arriba de los controles) recorre la lista en orden al azar, sin repetir hasta
haber pasado por todos los archivos.
La lite muestra solo imágenes y mp4; el resto de cada lista se conserva.

## Portable

Los demás ajustes se guardan en `frame-rust-lite.json`, junto al ejecutable (si la carpeta es de solo lectura,
en `%LOCALAPPDATA%\frame-rust-lite`). El menú contextual se registra solo para el usuario actual, sin
permisos de administrador. Antes de borrar el programa, destildar **Agregar al menú contextual** para
quitarlo del registro.

Límite de Windows: el submenú muestra hasta 16 entradas (15 playlists más "Nueva lista…").

## Compilar

En GitHub Actions, a mano: **CI** (formato, clippy y tests) y **Release** (ZIP portable).

Licencia GPL-3.0-only.
