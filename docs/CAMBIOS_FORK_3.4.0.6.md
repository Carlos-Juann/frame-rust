# Cambios del fork, versión 3.4.0.6

Sobre 3.4.0.5.

- **Out of Memory:** el límite de memoria de la interfaz pasa de 128 a 512 MB y la biblioteca solo
  se vuelve a enviar cuando cambió. No se pudo reproducir el error: falta confirmar en uso.
- La ventana se abre donde se cerró (`%LOCALAPPDATA%\\frame-rust\\window.txt`).
- **Playlists** abre primero la lista de listas; el engranaje lleva a la pantalla de gestión. Al
  elegir una, la grilla muestra solo sus fondos, con papelera para quitarlos de la lista y botón
  **Ejecutar lista**.
