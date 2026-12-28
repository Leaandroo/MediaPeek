# MediaPeek

Control multimedia nativo y liviano Windows
Detecta automáticamente la aplicación que está reproduciendo audio o video y ofrece un panel flotante Fluent para controlar la reproducción, la barra de progreso y el volumen individual de cada aplicación.

## Instalación

1. **Instalador Windows (`MediaPeek-<version>-x64.msi`)** *(Recomendado)*: instala MediaPeek en `Archivos de programa\MediaPeek`, crea accesos directos en el Menú Inicio (y opcionalmente en el Escritorio), integra Restart Manager y soporta actualizaciones automáticas conservando tu configuración.
2. **Versión Portable (`MediaPeek-<version>-x64.zip`)**: descomprimí y ejecutá `MediaPeek.exe` directamente sin instalar (también soporta auto-actualización integrada y *Iniciar con Windows* desde el menú de la bandeja).

> **Nota:** Los binarios no están firmados con certificado comercial, por lo que Windows SmartScreen puede mostrar una advertencia la primera vez (*Más información → Ejecutar de todas formas*).

## Características

- **Bandeja del sistema (System Tray):**
  - Clic izquierdo en el ícono: abre o cierra el panel flotante sobre la barra de tareas.
  - Clic derecho (en el ícono o sobre el panel): menú contextual nativo con controles multimedia, *Atajo global*, *Iniciar con Windows* y *Salir*.
  - El ícono cambia dinámicamente con indicador de reproducción activa y muestra la pista y el volumen en el tooltip.
- **Atajo global editable:**
  - Invocá u ocultá MediaPeek desde cualquier aplicación con `Ctrl + Alt + M` (por defecto).
  - Editable desde el menú contextual (*Atajo global...*) mediante el editor Fluent integrado, con captura en vivo, opción para desactivar o restaurar el valor por defecto.
- **Detección inteligente (GSMTC + WASAPI):**
  - Detecta automáticamente la app que está sonando (Spotify, Chrome, Helium, Edge, Firefox, VLC, Apple Music, Reproductor multimedia, juegos y apps de audio).
  - Muestra carátula del tema (o ícono de alta resolución de la app como fallback), título, artista, ecualizador en vivo y **barra de progreso interactiva** con tiempo transcurrido/total y búsqueda.
  - Selector `< 1/N >` cuando hay múltiples fuentes activas (haciendo clic en el contador en modo manual volvés al seguimiento automático).
- **Integración nativa con VLC y YouTube:**
  - Habilita automáticamente la interfaz HTTP local de VLC (`127.0.0.1:8080`) para barra de progreso y búsqueda sin bloqueos ni crashes.
  - Controles mejorados para YouTube en navegadores mediante UI Automation y filtro anti-hijack para ignorar vistas previas al pasar el cursor.
- **Auto-actualización desde GitHub Releases:**
  - Comprueba nuevas versiones automáticamente al iniciar y cada 12 horas en segundo plano (activable/desactivable desde el menú de la bandeja en *Actualizaciones automáticas*, o de forma manual con *Buscar actualizaciones...*).
  - Muestra un aviso integrado en el panel (`↑ vX.Y.Z`) y una notificación en la bandeja cuando está oculto.
  - Descarga la nueva versión con barra de progreso en vivo, verifica la integridad mediante `SHA256SUMS.txt` (Windows CNG SHA-256) y actualiza automáticamente tanto instalaciones **MSI** como copias **portables (.zip)**.
- **Adaptación visual automática Windows 11 / Windows 10:**
  - **Windows 11 22H2+:** esquinas redondeadas nativas y fondo Acrylic.
  - **Windows 10 y Windows 11 21H2:** tarjeta redondeada anti-aliased por GPU en Direct2D sobre superficie oscura mate.
- **Modo fijado (Pin) y arrastre libre:**
  - Fijá el panel en pantalla con el botón de pin —o arrastrándolo a cualquier posición— para mantenerlo siempre visible.
  - Doble clic en la cabecera para devolverlo a su posición original sobre la bandeja.
- **Atajos de teclado (con el panel enfocado):**
  - `Espacio`: Reproducir / Pausar
  - `←` / `→`: Anterior / Siguiente
  - `↑` / `↓`: Subir / Bajar volumen (+5% / -5%)
  - `M`: Silenciar / Activar sonido
  - `Esc`: Ocultar el panel (si no está fijado)

## Compilación y empaquetado local

### Requisitos

- Windows 10 / 11 (x64)
- Rust toolchain (`stable-x86_64-pc-windows-msvc`)
- Visual Studio Build Tools (MSVC + Windows 10/11 SDK)

### Compilar Release x64

```powershell
cargo build --release
```

El ejecutable único se genera en `target\release\MediaPeek.exe`.

Para ejecutar las pruebas unitarias:

```powershell
cargo test
```

Para previsualizar el modo visual de Windows 10 estando en Windows 11:

```powershell
cargo run -- --win10
```

### Generar el instalador MSI localmente

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File installer\Build-Msi.ps1
```

Genera `dist\MediaPeek-<version>-x64.msi` tomando automáticamente la versión de `Cargo.toml`, el ejecutable de `target\release\MediaPeek.exe` y el ícono generado por `build.rs`. También podés pasar parámetros explícitos (`-Version`, `-ExePath`, `-IconPath`, `-OutputPath`, `-RepoUrl`).


## Estructura del proyecto

```text
MediaPeek/
├── .github/workflows/   # Workflow CI/CD de compilación y releases (.zip + .msi)
├── installer/           # Generador nativo de instalador MSI (Build-Msi.ps1 y _Validation.idt)
├── src/
│   ├── main.rs          # Punto de entrada
│   ├── ui.rs            # Ventana popup Fluent, renderer Direct2D/DirectWrite/WIC e interacción
│   ├── audio_media.rs   # Worker GSMTC + WASAPI, selector multi-fuente y caché de carátulas
│   ├── tray.rs          # Ícono de la bandeja del sistema y menú contextual nativo
│   ├── icon_art.rs      # Rasterizador procedural del ícono compartido entre build.rs y tray.rs
│   ├── hotkey.rs        # Atajo global Win32 y persistencia en el Registro
│   ├── startup.rs       # Inicio automático con Windows
│   ├── updater.rs       # Auto-actualizador (WinHTTP + SHA-256 CNG)
│   ├── vlc_http.rs      # Cliente HTTP local (127.0.0.1) y autoconfiguración de VLC
│   └── youtube_uia.rs   # Integración UI Automation para YouTube en navegadores
├── build.rs             # Genera MediaPeek.ico y recursos Win32 (VS_VERSION_INFO)
├── Cargo.toml           # Manifiesto del proyecto Rust
└── Cargo.lock           # Lockfile de dependencias
```

## Configuración y datos

- **Atajo global y actualizaciones:** `HKCU\Software\MediaPeek` (`HotkeyModifiers`, `HotkeyVk`, `AutoUpdate` y opcionalmente `UpdateRepo`)
- **Inicio con Windows:** `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (valor `"MediaPeek"`)
