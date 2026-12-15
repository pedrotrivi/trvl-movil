# TRVL móvil

Reproductor personal para Android. Sirve para ver en el teléfono las copias que ya tienes: archivos en local o enlaces de tu propia nube.

No incluye películas, series ni ningún otro contenido. No es un catálogo de descargas ni una herramienta para obtener obras sin licencia.

## Uso previsto

- Reproducir archivos que tú guardas en el dispositivo.
- Reproducir copias legales que tú tienes alojadas en servicios en la nube.
- Organizar tu biblioteca con metadatos públicos (fichas, carátulas) cuando tú indicas el título.

El programa no aloja, no distribuye y no facilita obras protegidas. Quien lo usa es el responsable de tener derecho a reproducir cada archivo o enlace que abra.

## Qué no es

- No es un servicio de piratería.
- No comparte una biblioteca de terceros.
- No sustituye la compra, el alquiler ni la suscripción de un título.

## Requisitos

- Android
- [Node.js](https://nodejs.org/)
- [Rust](https://rustup.rs/)
- Android SDK y NDK

## Desarrollo

```powershell
npm install
npm run tauri android dev
```

El APK de release:

```powershell
npm run tauri android build -- --apk
```

Las claves de servicios (nube, fichas, catálogo) se configuran en la app, en el dispositivo. No forman parte del repositorio. Si hace falta un `.env` solo en desarrollo, parte de `.env.example` y no lo subas.
