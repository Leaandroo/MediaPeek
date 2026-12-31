# AGENTS.md — MediaPeek

Guía de arquitectura, compilación y reglas críticas para agentes que trabajen en este repositorio.

## Descripción general

**MediaPeek** es una aplicación nativa y liviana de Windows 11 / Windows 10 escrita en Rust que corre en la bandeja del sistema (*System Tray*). Detecta automáticamente la aplicación que está reproduciendo audio/multimedia y ofrece un panel flotante Fluent con:
- Carátula del tema (o ícono de alta resolución de la app como fallback).
- Título, artista, nombre de la app, ecualizador en vivo y selector `< 1/N >` cuando hay múltiples fuentes.
- 3 botones multimedia (Anterior / Reproducir-Pausar / Siguiente).
- Barra de progreso interactiva con búsqueda (*seek*) y tiempo transcurrido/total.
- Control de volumen por aplicación (WASAPI) con botón de silenciar y rueda del mouse.
- Atajo global editable (`Ctrl + Alt + M` por defecto, persistido en `HKCU\Software\MediaPeek`) con editor Fluent integrado.
- Enlace nativo automático con la interfaz HTTP local de VLC (`127.0.0.1`).
- Modo fijado (*Pin*), arrastre libre y adaptación visual automática Windows 11 / Windows 10.

## Stack y dependencias

- **Lenguaje:** Rust (edition 2021).
- **Dependencia única:** `windows = "0.58"` (sin Electron, Tauri, WebView, ni frameworks de UI externos).
- **APIs utilizadas:**
  - **UI / Ventana:** Win32 (`WS_POPUP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`), Direct2D, DirectWrite, WIC, DWM, HiDPI (`Per-Monitor Aware v2`).
  - **Audio / Multimedia:** WinRT GSMTC (`GlobalSystemMediaTransportControlsSessionManager`) + Win32 Core Audio / WASAPI (`IAudioSessionManager2`, `ISimpleAudioVolume`, `IAudioMeterInformation`).
  - **Sistema:** Win32 Shell (`Shell_NotifyIconW`, `Shell_NotifyIconGetRect`), Registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
  - **Recursos embebidos:** `build.rs` genera el `.ico` (`32x32` y `64x64`) y compila `VS_VERSION_INFO` con `rc.exe` del Windows SDK.

## Estructura del proyecto

- [Cargo.toml](Cargo.toml): Configuración del paquete/binario `MediaPeek`, features del crate `windows` y perfil `release` (`opt-level = "s"`, `lto = true`, `codegen-units = 1`, `strip = true`).
- [build.rs](build.rs): Genera `MediaPeek.ico` y `MediaPeek.rc` (ícono + `ProductName`/`FileDescription = "MediaPeek"`) y lo enlaza al binario mediante `rc.exe` si está disponible.
- [src/main.rs](src/main.rs): Punto de entrada (`windows_subsystem = "windows"` en release), Per-Monitor DPI v2, guardia de instancia única (`Local\MediaPeek_SingleInstance_v1` / `Local\MediaPeek_SingleInstance_Dev_v1` en `--dev`), flags (`--win10` / `MEDIAPEEK_WIN10=1`, `--dev` / `MEDIAPEEK_DEV=1`, `--minimized`) e inicialización COM STA.
- [src/hotkey.rs](src/hotkey.rs): Registro global Win32 (`RegisterHotKey`/`UnregisterHotKey`), validación de combinaciones seguras, formato legible y persistencia en `HKCU\Software\MediaPeek`.
- [src/icon_art.rs](src/icon_art.rs): Rasterizador procedural ARGB compartido entre `build.rs` (`.ico` embebido) y `src/tray.rs` (ícono de la bandeja).
- `src/ui/`: Ventana popup Fluent, renderer Direct2D/DirectWrite/WIC y loop de eventos:
  - [src/ui/mod.rs](src/ui/mod.rs): Re-exports públicos (`WINDOW_CLASS_NAME`, `WINDOW_CLASS_NAME_DEV`, `WM_APP_SHOW_EXISTING`, `run_app`).
  - [src/ui/layout.rs](src/ui/layout.rs): Geometría en DIPs, colores, `HitZone`, `PaintParams` y formateadores.
  - [src/ui/window.rs](src/ui/window.rs): `run_app`, detección de capacidades DWM (Win11 22H2+ Acrylic, Win11 21H2 mate, Win10 Direct2D redondeado anti-aliased), HiDPI y posicionamiento multi-monitor.
  - [src/ui/state.rs](src/ui/state.rs): `AppState`, `thread_local! APP` con accesores seguros `with_app`/`with_app_mut` y `hit_test` por vista.
  - [src/ui/actions.rs](src/ui/actions.rs): Transiciones `do_*` seguras frente a re-entrancia de `RefCell`.
  - [src/ui/wndproc.rs](src/ui/wndproc.rs): Despachador `wnd_proc` y handlers de mouse, teclado, bandeja y `TaskbarCreated`.
  - `src/ui/render/`: Core `Renderer` + cachés WIC/íconos `64x64` ([mod.rs](src/ui/render/mod.rs)), vista principal ([media_view.rs](src/ui/render/media_view.rs)), editor de atajo ([hotkey_view.rs](src/ui/render/hotkey_view.rs)), panel de actualizaciones ([update_view.rs](src/ui/render/update_view.rs)), primitivas/íconos + badge `dev` ([widgets.rs](src/ui/render/widgets.rs)) y helpers DirectWrite ([text.rs](src/ui/render/text.rs)).
- [src/tray.rs](src/tray.rs): Generación del `HICON` ARGB `32x32` (reposo vs reproduciendo), gestión de `Shell_NotifyIconW` y menú contextual nativo.
- `src/audio_media/`: Hilo worker COM MTA que combina sesiones GSMTC y grupos WASAPI:
  - [src/audio_media/mod.rs](src/audio_media/mod.rs): Re-exports públicos (`MediaAppItem`, `AppSnapshot`, `MediaCommand`, `MediaControllerHandle`, `WM_APP_STATE_UPDATED`, `spawn_media_worker`).
  - [src/audio_media/model.rs](src/audio_media/model.rs): DTOs públicos y comparación visual de snapshots.
  - [src/audio_media/worker.rs](src/audio_media/worker.rs): `WorkerState`, `OptimisticWrites`, `spawn_media_worker` y loop de polling adaptativo con coalescing.
  - [src/audio_media/commands.rs](src/audio_media/commands.rs): Despacho de comandos de transporte/seek/volumen y cadena de fallback (GSMTC → YouTube UIA → VLC HTTP → `WM_KEYDOWN`/`WM_KEYUP` → teclas multimedia).
  - [src/audio_media/snapshot.rs](src/audio_media/snapshot.rs): Orquestación de `refresh_snapshot` en fases y scoring de auto-selección.
  - [src/audio_media/gsmtc.rs](src/audio_media/gsmtc.rs): Sesiones WinRT GSMTC, timeline, caché de carátulas FNV-1a y escudo anti-hijack de previews de YouTube.
  - [src/audio_media/wasapi.rs](src/audio_media/wasapi.rs): Enumeración y control de volumen Core Audio / WASAPI agrupado por `exe_path`.
  - [src/audio_media/pairing.rs](src/audio_media/pairing.rs): Emparejamiento puro GSMTC↔WASAPI y soporte de forks Chromium.
  - [src/audio_media/app_name.rs](src/audio_media/app_name.rs): Resolución dinámica de nombres (AppsFolder, PE `VS_VERSION_INFO`, MuiCache, carpeta padre).
  - [src/audio_media/win32_inspect.rs](src/audio_media/win32_inspect.rs): Resolución de PID→exe, rutas NT, enumeración de ventanas principales y detección de ventanas YouTube.
- [src/vlc_http.rs](src/vlc_http.rs): Cliente HTTP local puro en `std::net::TcpStream` con backoff para `/requests/status.json` de VLC y lectura/escritura segura de `%APPDATA%\vlc\vlcrc` (`127.0.0.1`).
- [src/startup.rs](src/startup.rs): Lectura, migración y escritura de inicio automático en `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`"MediaPeek"`).

## Compilación y ejecución

### Compilación normal
```powershell
cargo build --release
```
Binario final: `target\release\MediaPeek.exe`.

### Vista previa visual de Windows 10 (en Windows 11)
```powershell
cargo run -- --win10
```
(o definir `MEDIAPEEK_WIN10=1`).

### Modo desarrollo / debug (badge visual `dev`)
```powershell
cargo run -- --dev
```
(o definir `MEDIAPEEK_DEV=1`). Muestra un badge `dev` en el encabezado y `[dev]` en el tooltip de la bandeja, usa una instancia independiente para coexistir con la versión instalada y no modifica el inicio automático de Windows.

### Notas de entorno (Windows MSVC / sandbox)
- Antes de recompilar `target\release\MediaPeek.exe`, cerrar cualquier instancia activa de `MediaPeek.exe` para evitar bloqueos del archivo durante el linkeo.
- Si `cargo` corre en un entorno sin autodescubrimiento de Visual Studio, configurar `PATH` (MSVC `bin\Hostx64\x64` y Windows Kits `bin\<ver>\x64` para `rc.exe`) y `LIB` (MSVC `lib\x64`, Windows Kits `um\x64` y `ucrt\x64`) antes de invocar `cargo build --release --offline`.

## Invariantes críticas (no romper)

1. **Re-entrancia en `wnd_proc` (`RefCell` safety):**
   - **NUNCA** mantener un `borrow` o `borrow_mut` sobre `APP` al llamar a APIs Win32 síncronas que pueden despachar mensajes (`ShowWindow`, `SetWindowPos`, `SetForegroundWindow`, `TrackPopupMenu`, `SetCapture`, `MessageBoxW`).
   - Usar siempre `try_borrow` / `try_borrow_mut` y extraer los datos necesarios antes de invocar Win32 (evita panics en `extern "system"` / `0xC0000409`).
2. **Agrupación WASAPI y forks de Chromium:**
   - Agrupar sesiones WASAPI por **ruta ejecutable completa normalizada en minúsculas** (`exe_path`), nunca solo por `file_stem`, para que forks como Helium (`...\Helium\Application\chrome.exe`) no colisionen con Google Chrome ni aparezcan duplicados.
3. **Estabilidad con VLC 3.x (Qt5):**
   - **NUNCA** enviar `WM_APPCOMMAND` a ventanas de VLC (provoca crash en VLC 3.0.24).
   - Usar `VlcHttpClient` con fallback a `WM_KEYDOWN` + `WM_KEYUP` (`VK_SPACE`, `VK_P`, `VK_N`) dirigidos al `HWND` de VLC.
   - Mantener siempre `http-host=127.0.0.1` al editar `vlcrc`.
4. **Carátulas GSMTC y vistas previas de YouTube:**
   - No cachear miniaturas de forma permanente solo por título/artista: Chromium actualiza título/artista antes de terminar de descargar la portada. Mantener la verificación por hash de contenido (FNV-1a) con re-chequeos frecuentes tras cada cambio de tema.
   - Mantener la guardia de continuidad de timeline en sesiones de navegadores para ignorar el bug de YouTube donde pasar el cursor por un video recomendado sobrescribe `navigator.mediaSession.metadata` sin restaurarlo.
5. **Adaptación visual Windows 11 / Windows 10:**
   - Detectar capacidades reales consultando el resultado de `DwmSetWindowAttribute` (`DWMWCP_ROUND`, `DWMWA_SYSTEMBACKDROP_TYPE`), con fallback del atributo de modo oscuro `20` → `19` para Win10 1809–1909.
   - Cuando no hay esquinas nativas (Win10), renderizar la tarjeta redondeada con anti-aliasing en Direct2D sobre `DwmExtendFrameIntoClientArea(-1)` (no usar `SetWindowRgn` ni APIs indocumentadas).

## Convenciones

- Mantener cero warnings de compilación (`cargo build --release`).
- Mantener los textos visibles de la UI en español consistente con el resto de la aplicación.
- Evitar sumar crates externos si la funcionalidad se resuelve de forma limpia con `std` o el crate `windows`.
- Al preparar o taguear una nueva versión (`vX.Y.Z`), actualizar `version = "X.Y.Z"` en [Cargo.toml](Cargo.toml) (y sincronizar `Cargo.lock` si aplica) dentro del commit antes de crear el tag, para que el worktree y las builds locales coincidan con la release.
