# Cambios del fork, versión 3.4.0.3

Sobre 3.4.0.2.

- **Panel derecho:** en imágenes y GIF muestra la resolución y el nombre con extensión.
- **Alineación BEST FIT:** la imagen más chica que la pantalla se ve píxel por píxel; la más grande
  se reduce (filtro Lanczos) para entrar completa. En escenas compara el tamaño de la escena; en
  Live2D equivale a Ajustar; en web y shaders no tiene efecto.
- **Índice de imágenes:** `index.bin` guarda tamaño, fecha, ancho y alto. Solo se analizan las
  imágenes nuevas o modificadas, en segundo plano, y ahí se generan también las miniaturas.
  La carpeta se elige en Configuración → Biblioteca y sistema.
- **Orden** por resolución y por tamaño de archivo.
- **Pausa en negro al desplazar la lista:** las miniaturas se generaban en el hilo de la ventana.
  Ahora se generan aparte. Además respetan la orientación de la cámara.

La resolución de los videos no se indexa.

## Sin probar en Windows real
BEST FIT, la fluidez con una carpeta grande y el cambio de carpeta del índice.
