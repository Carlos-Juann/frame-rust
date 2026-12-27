# Cambios del fork, versión 3.4.0.2

Sobre 3.4.0.1.

## Alineación, justificar y espejo

La tarjeta de pantalla del inspector aparece ahora en todos los tipos de fondo, con las listas
Alineación, Justificar (izquierda, centro, derecha) y Espejo (desactivado, horizontal, vertical,
ambos). La casilla **TODOS** aplica esas tres elecciones a todos los fondos y reemplaza lo que
cada uno tenía guardado. Al destildarla, conservan lo aplicado y vuelven a editarse por separado.

| Tipo | Alineación y justificar | Espejo |
|---|---|---|
| Video, Imagen, GIF | Sí | Sí |
| Escena, Live2D | Sí | Sí |
| Web, Shader | No (ocupan la pantalla por sí mismos) | Sí |
| Aplicación, Música | No | No |

## Selección múltiple en Instalados y Favoritos

Clic, Ctrl+clic, Mayús+clic, Ctrl+A y Esc. Con clic derecho sobre la selección se agregan todos a
una lista de reproducción existente o a una nueva.

## Sin probar en Windows real

- Espejo y justificar en Live2D y en escenas.
- Que el cambio con TODOS recargue los fondos de todos los monitores.
