# FFmpeg for MP3 downloads / FFmpeg para descargas MP3

[English](#english) · [Español](#español)

## English

Experimental branch: `experimental/ffmpeg-integration`, based on the 0.4.2 source commit. Do not merge, tag or publish while the 0.4.2 benchmark is running.

Settings > Downloads > File format:

| Preset | Encoder target |
| --- | --- |
| MP3 (Low quality) | 128 kbps |
| MP3 (Medium quality) | 192 kbps |
| MP3 (High quality) | 256 kbps |

The old `mp3_320` preference maps to High; existing downloads are neither deleted nor converted. All three presets use lossy MP3; the bitrate is not a guarantee of source quality.

On Windows x64, the first **new MP3 download** uses an explicit `YTM_FFMPEG` executable, then an existing FFmpeg found in an absolute PATH directory, or otherwise downloads the pinned Gyan Essentials ZIP directly from the provider's GitHub release. It checks the exact archive size and SHA-256 before unpacking only ffmpeg.exe and the license. The verified executable, local checksum and build information are cached under the existing ytm-rs data directory (`ffmpeg/9.1-gyan-essentials-win64/`). Portable builds use their own data folder. The archive is temporary, not included in the installer or committed to Git.

The current provider archive is 119,467,219 bytes (~114 MiB); this is a full Essentials archive, not our own audio-only build. The first download can take time. The converter runs only during MP3 conversion; no background service, administrator access, PATH change or new Rust dependency is required. Failed or interrupted preparation must not expose an unverified executable. Network/disk failures report a normal download error, and a subsequent request can retry. Multiple download workers share one preparation within the app process. Cached binary integrity is rechecked on first managed use each session; the local checksum is not a signature against a malicious local user.

Windows ARM64, macOS and Linux retain existing FFmpeg via PATH or YTM_FFMPEG; automatic downloads for them are not implemented yet. Explicit/PATH binaries are user-managed and must include libmp3lame.

Provider: [Gyan FFmpeg builds](https://www.gyan.dev/ffmpeg/builds/); [pinned release 9.1](https://github.com/GyanD/codexffmpeg/releases/tag/9.1). Static GPLv3 distribution as described by the provider. [FFmpeg source and licensing](https://ffmpeg.org/legal.html). The app does not redistribute this archive itself. If a later installer or release distributes binaries, review the exact corresponding-source and license obligations first. Keep the upstream app's GPL-3.0-only license and attribution. Use only audio you are authorized to download and convert.

### Validation before any release

- Run cargo test --locked, cargo clippy --locked --all-targets -- -D warnings, and cargo build --release --locked.
- In a clean Windows x64 profile without FFmpeg on PATH, test the first download, all three presets from AAC and Opus, and reuse without network access to the FFmpeg provider.
- Confirm the actual release ZIP entry layout, license, and libmp3lame support; test corrupt/truncated archives, failed network, concurrent downloads, cache tampering between sessions, explicit override and PATH fallback.
- Check ID3 metadata/cover/lyrics, playback, cancellation, and no FFmpeg process after conversion. M4A and Opus downloads must not prepare FFmpeg.
- Check that an existing mp3_320 setting becomes High and existing MP3 files remain intact.
- Compare resource use during normal playback and conversion. No runtime build/download validation has been performed yet.

## Español

Rama experimental `experimental/ffmpeg-integration`, basada en el código de 0.4.2. No fusionar, etiquetar ni publicar durante el benchmark de 0.4.2.

| Preset | Tasa objetivo |
| --- | --- |
| MP3 (Calidad baja) | 128 kbps |
| MP3 (Calidad media) | 192 kbps |
| MP3 (Calidad alta) | 256 kbps |

La preferencia anterior `mp3_320` pasa a Calidad alta; los archivos existentes no se eliminan ni se convierten. MP3 implica pérdida de calidad, y una tasa superior no recupera la calidad de origen.

En Windows x64, la primera **descarga MP3 nueva** usa primero el ejecutable indicado por `YTM_FFMPEG`, luego un FFmpeg existente en un directorio absoluto de PATH y, si no hay ninguno, descarga el ZIP Essentials fijado de Gyan directamente desde la release de su proveedor. Verifica longitud y SHA-256 antes de extraer únicamente ffmpeg.exe y la licencia. Guarda el ejecutable verificado, su suma local y datos de compilación en la carpeta de datos de ytm-rs (`ffmpeg/9.1-gyan-essentials-win64/`). En portable se usa la carpeta de datos propia. El ZIP es temporal: no va en el instalador ni en Git.

El ZIP actual pesa 119.467.219 bytes (~114 MiB); es Essentials, no una compilación reducida de audio propia. La primera descarga puede tardar. FFmpeg se ejecuta solo al convertir a MP3, sin servicios permanentes, permisos de administrador, cambios al PATH o dependencias nuevas en Rust. Una preparación fallida no debe dejar un ejecutable sin verificar. Los errores de red o disco se muestran como error de descarga y se puede reintentar. Los trabajos de una playlist comparten la preparación dentro del proceso. La suma local del ejecutable se comprueba en el primer uso administrado de cada sesión; no constituye una firma contra un atacante local.

En Windows ARM64, macOS y Linux sigue disponible FFmpeg externo mediante PATH o YTM_FFMPEG; la descarga automática para esas plataformas todavía no está implementada. Las instalaciones externas son responsabilidad del usuario y deben incluir libmp3lame.

Proveedor: [Gyan FFmpeg builds](https://www.gyan.dev/ffmpeg/builds/), [release fijada 9.1](https://github.com/GyanD/codexffmpeg/releases/tag/9.1). Distribución estática GPLv3 según el proveedor. [Código fuente y licencia de FFmpeg](https://ffmpeg.org/legal.html). El programa descarga desde el proveedor, no redistribuye el ZIP. Si en el futuro distribuimos binarios propios, verificar primero las obligaciones de licencia y código fuente correspondiente. Mantener GPL-3.0-only y atribución del proyecto original. Usar únicamente audio cuya descarga y conversión estén autorizadas.

### Validación pendiente

Ejecutar las pruebas de Cargo, Clippy y la compilación release. Probar un perfil limpio de Windows x64 sin FFmpeg, verificar el contenido real del ZIP y libmp3lame, los tres presets con AAC y Opus, reutilización del caché, fallos de red y archivos truncados, descargas simultáneas, integridad entre sesiones y la migración de 320 kbps. Comprobar metadatos, portada, letras, reproducción offline y que no quede FFmpeg abierto. M4A y Opus no deben prepararlo. Medir consumo normal y durante la conversión. Aún no se ha realizado una prueba de compilación ni de descarga real.
