# Streamer.bot Integration — experimental

[English](#english) · [Español](#español)

## English

The Streamer.bot Integration plugin connects ytm-rs to Twitch, YouTube and Kick through Streamer.bot. The experimental action package (1.2.1) includes **18 actions, five moderator chat commands, one preconfigured WebSocket client and its two event bindings**. It uses the existing Stream Deck server at `ws://127.0.0.1:26540`, without another listener or a separate service.

### Requirements

- A ytm-rs build containing this plugin and the corrected Import String generator.
- Streamer.bot 1.0.7 is the target for testing; compatibility with other versions has not been verified.
- A Streamer.bot installation with `Newtonsoft.Json.dll` and the Windows .NET Framework 4.x references used by the C# actions.
- The relevant streaming accounts connected in Streamer.bot if you want chat replies.

### First-time setup

1. Open ytm-rs, go to Settings and Manage plugins, install **Streamer.bot Integration** if it is not already installed, and enable it. Grant its WebSocket permission.
2. Open the plugin's settings and select the Streamer.bot installation folder (the one containing `Newtonsoft.Json.dll`).
3. Click **Copy Import String** in ytm-rs.
4. Open **Import** in Streamer.bot, paste the string, and review the import preview. Import the ytm-rs actions, commands and WebSocket client together.
5. In Streamer.bot, go to **Servers/Clients > WebSocket Clients** and connect **ytm-rs**. The package already contains the address and both trigger bindings; you do not need to create them manually.
6. In **Commands**, check that the five ytm-rs commands are enabled. Streamer.bot may disable imported commands for safety. Verify **Allow / Moderators** and that Sources contains only **Twitch Message**, **YouTube Message** and **Kick Message**.
7. Start playing a song and test `!np`, `!pp`, `!skip`, `!vol 50` and `!sr <song>` from a moderator account in the connected chat.

The first valid player snapshot establishes the connection baseline. If a C# reference is unresolved, open the affected Execute C# Code sub-action and use **Find Refs**, then **Save and Compile**.

#### Included WebSocket configuration

| Setting | Value |
| --- | --- |
| Name | ytm-rs |
| Endpoint | `ws://127.0.0.1:26540` |
| Connect automatically at startup | Off by default; optional |
| Reconnect on disconnect | On |
| Retry interval | 30 seconds |
| WebSocket Client Message | `[ytm-rs] Receive snapshot` |
| WebSocket Client Connection Closed | `[ytm-rs] Disconnected` |

Both triggers must point to the included ytm-rs client, not **Any**. The plugin keeps the local Stream Deck listener enabled independently of Settings > Connections > Stream Deck; turn both off to stop it.

**Security:** the original WebSocket is unauthenticated, loopback-only, and rejects browser Origin headers. Other local applications can send commands. Do not expose the listener to the LAN or internet.

### Default chat commands

All five commands are intended for moderators (and the broadcaster) in Twitch, YouTube and Kick message chats. The import uses Streamer.bot's Allow / Moderators group and the C# actions additionally check the native platform role for ordinary chat commands. Other actions have no default chat command.

| Command | Action | Expected feedback |
| --- | --- | --- |
| `!np` | Now playing | Current track, artist and playback state, queried directly from ytm-rs |
| `!pp` | Play / pause | Paused or resumed, after observing the change |
| `!skip` | Next | Skipped to the next queue entry, or no next song |
| `!vol <0-100>` | Set volume | Confirmed volume percentage |
| `!sr <name or link>` | Song Request | Queued track or rejection reason |

Replies are sent to the originating platform using the bot account with broadcaster fallback. The current experimental C# package sends its built-in chat replies in **Spanish**, even when the ytm-rs interface is in English. For example, `!pp` replies “La música se pausó.” or “La música se reanudó.” The result event and its arguments can be used to build custom messages.

The chat version of `!np` uses a correlated request for a fresh state, rather than the cached Streamer.bot snapshot. For non-chat automation, **Now playing** still provides the latest cached snapshot synchronously to subsequent sub-actions. `!pp`, `!skip` and `!vol` report the result through the receiver; `ytmCommandSent` alone is not confirmation of a playback change.

Volume accepts an integer from 0 to 100. For example, `!vol 0` mutes and `!vol 100` sets maximum volume. Absolute Stream Deck/Streamer.bot volume changes glide to the target in approximately one second using the existing audio thread. Manual slider changes, keyboard/wheel steps and browser remote volume remain immediate and cancel the glide. This is not a hearing-protection limiter.

For action-to-action automation, set `ytmVolumePercent` explicitly; it takes precedence over `rawInput` and `input0`. No additional Set Argument step is required for the imported chat command.

### Song Requests and redemptions

Use `!sr` followed by a song name or a supported YouTube/YouTube Music song link. Requests use the player's native search and queue; arbitrary URLs are not fetched.

Accepted requests go in a priority block immediately after the current song and before the ordinary playlist. Multiple accepted requests are processed in arrival order (FIFO), not reversed or appended to the end. Shuffle on/off, Smart Shuffle recommendations and playlist pagination keep the contiguous pending block in its current order. Smart Shuffle mixes recommendations after that block and three ordinary songs. Manual queue edits are still allowed: moving a request away or splitting the block with another song means the displaced requests are no longer pinned when the queue is automatically reordered. Turning Shuffle off restores the native order of the remaining queue, as before; it does not promise to preserve all manual moves outside the protected block. Request priority is session-local.

Example: Current song → Request A → Request B → Original next song.

In the plugin settings, you can enable or disable song requests and independently block the current song, songs already waiting in the queue and recently played songs. The repeat-protection interval defaults to 15 minutes and can be set from 1 to 60 minutes. History is session-local, is retained for up to 60 minutes and includes manually played tracks. Native explicit-song filtering still applies. Guest jams cannot use the local enqueue, toggle or skip operations; native queue editing and repeat/shuffle behavior remain in effect.

For channel-point redemptions, donations or other authorized automation, bind the event to **[ytm-rs] Song Request**. Configure eligibility, costs and permissions in Streamer.bot; the import does not create paid redemptions. The action prefers `rawInput` and falls back to `ytmRequestQuery` (up to 300 characters). The originating user is taken from `userName` or `user`; the platform is resolved from `commandSource`, then `ytmRequestPlatform`, then `userType`. Set `ytmRequestPlatform` to `twitch`, `youtube` or `kick` for custom events where necessary. For YouTube, supply `broadcast.id` or `broadcastId` to select a specific broadcast; otherwise the latest monitored broadcast is used. An event without a recognized platform logs the reply rather than posting to all chats.

### Actions and events

The package contains the receiver, disconnect handler, Now playing and Song Request, plus Play / pause, Next, Previous, Volume up/down, Set volume, Toggle like, Like, Unlike, Toggle shuffle and Cycle repeat / Repeat off / Repeat all / Repeat one.

Custom triggers appear under **Custom > ytm-rs**:

| Trigger | Identifier | When it fires |
| --- | --- | --- |
| Connected / initial state | `ytm.connected` | First valid snapshot after connection |
| Track changed | `ytm.track_changed` | Track metadata changes and a track exists |
| Playback changed | `ytm.playback_changed` | Native playing flag changes |
| Disconnected | `ytm.disconnected` | Selected client closes |
| Request result | `ytm.request_result` | A correlated request result arrives |

The original Stream Deck snapshots are unchanged. Position-only updates do not trigger playback or track changes. The snapshot protocol does not distinguish buffering from pause, identify tracks by ID, or reliably detect repeat-one as a new track; a false playing flag means not playing, possibly buffering. A fresh chat Now playing result includes an explicit state.

#### Snapshot arguments

The connection, track and playback events, disconnect action and non-chat Now playing action provide:

| Arguments | Meaning |
| --- | --- |
| `ytmConnected`, `ytmHasTrack` | Connection and track availability |
| `ytmTitle`, `ytmArtist`, `ytmAlbum`, `ytmCoverUrl`, `ytmNowPlaying` | Track metadata |
| `ytmPlaying`, `ytmState` | Playback flag and state (playing/not_playing/idle/disconnected for snapshots) |
| `ytmPosition`, `ytmDuration` | Seconds |
| `ytmVolume` | Percentage (0–100) |
| `ytmLiked`, `ytmShuffle`, `ytmRepeat` | Like, shuffle and repeat state |

#### Request result arguments

Use **Request result** for asynchronous replies and custom follow-up actions:

- `ytmRequestId`, `ytmRequestOperation`, `ytmRequestStatus`
- `ytmRequestPlatform`, `ytmRequestUser`
- `ytmRequestTitle`, `ytmRequestArtist`, `ytmRequestVideoId`, `ytmRequestUrl`, `ytmRequestDuration` (seconds)
- `ytmReply`: the prepared response.

Results are sent only to the requesting WebSocket connection. A disconnected client may miss an outstanding result. Legacy controls use the last validated client index with Streamer.bot's `WebsocketSend`; if the client list is reordered, reconnect ytm-rs to refresh the index.

### Updating or troubleshooting

- Before upgrading, back up your existing ytm-rs actions, commands and WebSocket client. Reimport the sender and receiver actions together from the latest build. Review the preview, overwrite matching ytm-rs items and remove duplicate older commands or manual Send Message sub-actions. Do not overwrite unrelated actions.
- **Minimum Version Required on 1.0.7:** regenerate the Import String using a build with the corrected version metadata. The earlier generated package was rejected even on 1.0.7. The native schema 24 export uses `exportedFrom: "1.0.7"`, top-level `minimumVersion: "1.0.0-alpha.1"`, and `meta.minimumVersion: null`. This metadata is not a guarantee of support for older versions.
- **Duplicate chat replies or commands:** version 1.2.1 claims each chat message ID per platform and operation, and each correlated request ID once, using shared, non-persistent, bounded caches (10 minutes, up to 2048 entries each). Separate messages with identical text remain valid. If a trigger has no message ID, the command is not deduplicated by text. Reimport all ytm-rs actions and remove older duplicate receivers, triggers, commands or custom Send Message sub-actions; old copies without the guard can still reply. Look for `duplicate chat command ignored` and `duplicate result ignored` in the debug log. A custom Request result action should not also send the built-in response unless intentionally configured to do so.
- **No response or stale state:** make sure the plugin and client are connected, both receiver/disconnect triggers point to ytm-rs, the commands are enabled with the correct Sources and permissions, and the platform accounts are connected. Check Streamer.bot's logs for `ytm-rs: request` and `ytm-rs: result`, including operation, request ID, platform and status.
- **C# references:** select the correct installation folder, regenerate the import and use Find Refs / Save and Compile if needed. For older actions only, a reference-repair script is also available: export the ytm-rs group to the clipboard (keep a backup), then run the following command from the repository, replacing the example path:

```powershell
powershell -NoProfile -File .\tools\Repair-StreamerBotExport.ps1 -StreamerBotDirectory 'D:\Streamer.bot'
```

The script updates the three references and precompilation in the exported C# actions and places the repaired export on the clipboard. It does not edit Streamer.bot's application data or upgrade an older action package to the latest feature set. Review the import before replacing anything.

### Developer validation

The C# sources are in [assets/streamerbot](../assets/streamerbot), and the Rust package generator is in [src/plugins/streamerbot.rs](../src/plugins/streamerbot.rs). The exact command source mask (2098177 / 0x200401), client fields and trigger types come from a native Streamer.bot 1.0.7 export.

```powershell
cargo test --locked plugins::streamerbot
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
```

Check the import preview, references, all five commands on each platform, moderator access, priority/FIFO requests and duplicates, reconnects, event deduplication, simultaneous Stream Deck/OBS/Remote Control use, and long-running resource consumption. Smooth volume was previously tested on Windows; the corrected import and 1.2.1 duplicate guards and current runtime behavior still require confirmation. The upstream visual queue/protocol work ([issue #606](https://github.com/grapedjuice/ytm-rs/issues/606)) is separate.

[Back to language selection](#streamerbot-integration--experimental)

---

## Español

El plugin Streamer.bot Integration conecta ytm-rs con Twitch, YouTube y Kick a través de Streamer.bot. El paquete experimental de acciones (1.2.1) incluye **18 acciones, cinco comandos para moderadores, un cliente WebSocket preconfigurado y sus dos triggers vinculados**. Utiliza el servidor de Stream Deck existente en `ws://127.0.0.1:26540`, sin abrir otro servidor ni requerir un servicio adicional.

### Requisitos

- Una compilación de ytm-rs que incluya este plugin y el generador de Import String corregido.
- Streamer.bot 1.0.7 es la versión objetivo de las pruebas; no se ha verificado la compatibilidad con otras versiones.
- Una instalación de Streamer.bot con `Newtonsoft.Json.dll` y las referencias de .NET Framework 4.x de Windows que utilizan las acciones C#.
- Las cuentas de las plataformas correspondientes conectadas en Streamer.bot si se desea responder en sus chats.

### Configuración inicial

1. Abre ytm-rs, entra en Ajustes y en Administrar plugins, instala **Streamer.bot Integration** si aún no está instalado y actívalo. Concede el permiso de WebSocket.
2. Abre los ajustes del plugin y selecciona la carpeta de instalación de Streamer.bot (la que contiene `Newtonsoft.Json.dll`).
3. Pulsa **Copiar Import String** en ytm-rs.
4. Abre **Import** en Streamer.bot, pega la cadena y revisa la vista previa. Importa conjuntamente las acciones, los comandos y el cliente WebSocket de ytm-rs.
5. En Streamer.bot, entra en **Servers/Clients > WebSocket Clients** y conecta **ytm-rs**. El paquete ya incluye la dirección y ambos triggers vinculados; no es necesario crearlos manualmente.
6. En **Commands**, comprueba que los cinco comandos de ytm-rs estén habilitados. Streamer.bot puede deshabilitar los comandos importados por seguridad. Verifica **Allow / Moderators** y que en Sources estén seleccionados únicamente **Twitch Message**, **YouTube Message** y **Kick Message**.
7. Reproduce una canción y prueba `!np`, `!pp`, `!skip`, `!vol 50` y `!sr <canción>` desde una cuenta de moderador en el chat conectado.

El primer estado válido del reproductor establece la referencia de conexión. Si alguna referencia C# no se resuelve, abre la subacción Execute C# Code afectada y utiliza **Find Refs** y luego **Save and Compile**.

#### Configuración WebSocket incluida

| Ajuste | Valor |
| --- | --- |
| Nombre | ytm-rs |
| Dirección | `ws://127.0.0.1:26540` |
| Conectar automáticamente al iniciar | Desactivado por defecto; opcional |
| Reconexión al desconectarse | Activada |
| Intervalo de reconexión | 30 segundos |
| WebSocket Client Message | `[ytm-rs] Receive snapshot` |
| WebSocket Client Connection Closed | `[ytm-rs] Disconnected` |

Ambos triggers deben apuntar al cliente ytm-rs incluido, no a **Any**. El plugin mantiene activo el servidor local de Stream Deck independientemente del ajuste de Conexiones > Stream Deck; desactiva ambos para detenerlo.

**Seguridad:** el WebSocket original no tiene autenticación, solo escucha en la interfaz local y rechaza los encabezados Origin de navegadores. Otras aplicaciones locales pueden enviar comandos. No expongas el servidor a la LAN ni a internet.

### Comandos de chat predeterminados

Los cinco comandos están destinados a moderadores (y al propietario del canal) en los chats de Twitch, YouTube y Kick. La importación utiliza el grupo Allow / Moderators de Streamer.bot y las acciones C# comprueban adicionalmente el rol de la plataforma para comandos de chat normales. Las demás acciones no tienen comando predeterminado.

| Comando | Acción | Respuesta esperada |
| --- | --- | --- |
| `!np` | Now playing | Canción, artista y estado actual, consultados directamente a ytm-rs |
| `!pp` | Play / pause | La música se pausó o se reanudó, tras observar el cambio |
| `!skip` | Next | Se saltó a la siguiente canción, o no hay siguiente canción |
| `!vol <0-100>` | Set volume | Porcentaje de volumen confirmado |
| `!sr <nombre o enlace>` | Song Request | Canción agregada o motivo del rechazo |

Las respuestas se envían al chat de origen mediante la cuenta del bot, con la del propietario del canal como alternativa. El paquete C# experimental actual responde en **español**, incluso si la interfaz de ytm-rs está en inglés. Por ejemplo, `!pp` responde «La música se pausó.» o «La música se reanudó.». El evento de resultado y sus argumentos permiten crear mensajes personalizados.

La versión de chat de `!np` solicita el estado actual al reproductor mediante una petición correlacionada, en lugar de reutilizar el último estado almacenado en Streamer.bot. Para automatizaciones que no sean de chat, **Now playing** sigue proporcionando de forma síncrona el último estado almacenado a las subacciones siguientes. `!pp`, `!skip` y `!vol` informan del resultado a través del receptor; `ytmCommandSent` por sí solo no confirma un cambio en la reproducción.

El volumen acepta un número entero de 0 a 100. Por ejemplo, `!vol 0` silencia y `!vol 100` establece el máximo. Los cambios absolutos desde Stream Deck/Streamer.bot realizan una transición suave de aproximadamente un segundo en el hilo de audio existente. Los cambios manuales del deslizador, teclado/rueda y control remoto web son inmediatos y cancelan la transición. No es un limitador de protección auditiva.

Para automatizaciones entre acciones, establece `ytmVolumePercent` explícitamente; tiene prioridad sobre `rawInput` e `input0`. El comando de chat importado no requiere una subacción Set Argument adicional.

### Solicitudes de canciones y canjes

Usa `!sr` seguido del nombre de una canción o un enlace compatible de una canción de YouTube/YouTube Music. Las solicitudes utilizan la búsqueda y la cola nativas; no se accede a URLs arbitrarias.

Las solicitudes aceptadas van a un bloque prioritario inmediatamente después de la canción actual y antes de la lista de reproducción habitual. Si hay varias solicitudes aceptadas, se procesan en orden de llegada (FIFO), sin invertir el orden ni agregarlas al final. Al activar o desactivar Shuffle, con las recomendaciones de Smart Shuffle y al cargar nuevas páginas de una lista, se conserva el orden del bloque contiguo pendiente. Smart Shuffle intercala recomendaciones después de ese bloque y tres canciones normales. La edición manual sigue permitida: mover una solicitud fuera del bloque o dividirlo con otra canción hace que las solicitudes desplazadas dejen de estar fijadas cuando se reordena automáticamente la cola. Desactivar Shuffle restaura el orden nativo del resto de la cola, como antes; no garantiza conservar todos los movimientos manuales fuera del bloque protegido. La prioridad de las solicitudes pertenece a la sesión.

Ejemplo: Canción actual → Solicitud A → Solicitud B → Siguiente canción original.

En los ajustes del plugin puedes activar o desactivar las solicitudes y bloquear de forma independiente la canción actual, las que ya esperan en la cola y las reproducidas recientemente. La protección contra repetidos es de 15 minutos por defecto y se puede ajustar entre 1 y 60 minutos. El historial pertenece a la sesión, se conserva hasta 60 minutos e incluye las canciones reproducidas manualmente. El filtro nativo de contenido explícito sigue aplicándose. Como invitado de una jam no se pueden usar las operaciones locales de agregar canciones, pausar/reanudar o saltar; la edición nativa de cola y los modos de repetición/aleatorio siguen vigentes.

Para canjes de puntos del canal, donaciones u otras automatizaciones autorizadas, vincula el evento con **[ytm-rs] Song Request**. Configura los requisitos, costes y permisos en Streamer.bot; la importación no crea canjes de pago. La acción usa preferentemente `rawInput` y, si está vacío, `ytmRequestQuery` (hasta 300 caracteres). El usuario se obtiene de `userName` o `user`; la plataforma se resuelve a partir de `commandSource`, después `ytmRequestPlatform` y finalmente `userType`. Para eventos personalizados, establece `ytmRequestPlatform` en `twitch`, `youtube` o `kick` cuando sea necesario. En YouTube, indica `broadcast.id` o `broadcastId` para seleccionar un directo específico; de lo contrario se utiliza el último directo monitorizado. Un evento sin plataforma reconocida registra la respuesta en el log en lugar de enviarla a todos los chats.

### Acciones y eventos

El paquete contiene el receptor, el manejador de desconexión, Now playing y Song Request, además de Play / pause, Next, Previous, Volume up/down, Set volume, Toggle like, Like, Unlike, Toggle shuffle y Cycle repeat / Repeat off / Repeat all / Repeat one.

Los triggers personalizados aparecen en **Custom > ytm-rs**:

| Trigger | Identificador | Cuándo se ejecuta |
| --- | --- | --- |
| Connected / initial state | `ytm.connected` | Primer estado válido tras conectarse |
| Track changed | `ytm.track_changed` | Cambian los metadatos y existe una canción |
| Playback changed | `ytm.playback_changed` | Cambia el indicador nativo de reproducción |
| Disconnected | `ytm.disconnected` | Se cierra el cliente seleccionado |
| Request result | `ytm.request_result` | Llega el resultado de una petición correlacionada |

Los estados originales de Stream Deck no se modifican. Los cambios exclusivos de posición no generan eventos de canción o reproducción. El protocolo de estados no distingue la carga de una pausa, no identifica las canciones por ID ni detecta de forma fiable una repetición individual como canción nueva; un indicador falso significa que no está reproduciendo, posiblemente porque está cargando. La consulta actual de Now playing en el chat incluye un estado explícito.

#### Argumentos del estado

Los eventos de conexión, canción y reproducción, la acción de desconexión y Now playing fuera del chat proporcionan:

| Argumentos | Significado |
| --- | --- |
| `ytmConnected`, `ytmHasTrack` | Disponibilidad de conexión y canción |
| `ytmTitle`, `ytmArtist`, `ytmAlbum`, `ytmCoverUrl`, `ytmNowPlaying` | Metadatos de la canción |
| `ytmPlaying`, `ytmState` | Indicador y estado (playing/not_playing/idle/disconnected para estados almacenados) |
| `ytmPosition`, `ytmDuration` | Segundos |
| `ytmVolume` | Porcentaje (0–100) |
| `ytmLiked`, `ytmShuffle`, `ytmRepeat` | Estado de Me gusta, aleatorio y repetición |

#### Argumentos del resultado

Utiliza **Request result** para respuestas asíncronas y acciones personalizadas posteriores:

- `ytmRequestId`, `ytmRequestOperation`, `ytmRequestStatus`
- `ytmRequestPlatform`, `ytmRequestUser`
- `ytmRequestTitle`, `ytmRequestArtist`, `ytmRequestVideoId`, `ytmRequestUrl`, `ytmRequestDuration` (segundos)
- `ytmReply`: respuesta preparada.

Los resultados se envían únicamente a la conexión WebSocket que hizo la petición. Si el cliente se desconecta, puede perder un resultado pendiente. Los controles tradicionales usan el último índice de cliente validado con `WebsocketSend` de Streamer.bot; si se cambia el orden de los clientes, vuelve a conectar ytm-rs para actualizar el índice.

### Actualización y solución de problemas

- Antes de actualizar, haz una copia de seguridad de las acciones, comandos y cliente WebSocket de ytm-rs existentes. Reimporta conjuntamente las acciones de envío y recepción desde la última compilación. Revisa la vista previa, sobrescribe los elementos correspondientes a ytm-rs y elimina los comandos antiguos duplicados o las subacciones manuales Send Message duplicadas. No sobrescribas acciones ajenas a la integración.
- **Minimum Version Required en 1.0.7:** vuelve a generar el Import String con una compilación que incluya la corrección de metadatos. El paquete anterior era rechazado incluso en 1.0.7. La exportación nativa con esquema 24 usa `exportedFrom: "1.0.7"`, `minimumVersion: "1.0.0-alpha.1"` en la raíz y `meta.minimumVersion: null`. Estos metadatos no garantizan compatibilidad con versiones anteriores.
- **Respuestas o comandos duplicados:** la versión 1.2.1 registra cada ID de mensaje de chat por plataforma y operación, y cada ID de petición correlacionada una sola vez, mediante cachés compartidas, no persistentes y limitadas (10 minutos, hasta 2048 entradas cada una). Los mensajes distintos con texto idéntico siguen siendo válidos. Si un trigger no tiene ID de mensaje, no se deduplica por texto. Reimporta todas las acciones ytm-rs y elimina receptores, triggers, comandos o subacciones Send Message antiguos duplicados; las copias antiguas sin esta protección aún pueden responder. Busca `duplicate chat command ignored` y `duplicate result ignored` en el log de depuración. Una acción personalizada de Request result no debería enviar además la respuesta incorporada salvo que se configure así intencionalmente.
- **Sin respuesta o con estado desactualizado:** comprueba que el plugin y el cliente estén conectados, ambos triggers apunten a ytm-rs, los comandos estén habilitados con Sources y permisos correctos, y las cuentas de las plataformas estén conectadas. Consulta los logs de Streamer.bot buscando `ytm-rs: request` y `ytm-rs: result`, con operación, ID de solicitud, plataforma y estado.
- **Referencias C#:** selecciona la carpeta de instalación correcta, vuelve a generar el Import String y usa Find Refs / Save and Compile si es necesario. Solo para acciones antiguas, también hay un script para reparar referencias: exporta el grupo ytm-rs al portapapeles (conserva una copia de seguridad) y ejecuta el siguiente comando desde el repositorio, sustituyendo la ruta de ejemplo:

```powershell
powershell -NoProfile -File .\tools\Repair-StreamerBotExport.ps1 -StreamerBotDirectory 'D:\Streamer.bot'
```

El script actualiza las tres referencias y la precompilación de las acciones C# exportadas y deja la exportación reparada en el portapapeles. No modifica los datos de aplicación de Streamer.bot ni actualiza un paquete antiguo a las funcionalidades más recientes. Revisa la importación antes de reemplazar nada.

### Validación para desarrolladores

El código C# se encuentra en [assets/streamerbot](../assets/streamerbot) y el generador Rust del paquete en [src/plugins/streamerbot.rs](../src/plugins/streamerbot.rs). La máscara exacta de Sources (2098177 / 0x200401), los campos del cliente y los tipos de triggers proceden de una exportación nativa de Streamer.bot 1.0.7.

```powershell
cargo test --locked plugins::streamerbot
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
```

Comprueba la vista previa, las referencias, los cinco comandos en cada plataforma, el acceso de moderadores, la prioridad/FIFO y los duplicados de las solicitudes, las reconexiones, la ausencia de eventos duplicados, el funcionamiento simultáneo de Stream Deck/OBS/Control remoto y el consumo de recursos a largo plazo. El volumen suave ya se probó anteriormente en Windows; la importación corregida, la protección contra duplicados de 1.2.1 y el funcionamiento actual todavía requieren confirmación. El trabajo del proyecto original sobre la cola visual y su protocolo ([issue #606](https://github.com/grapedjuice/ytm-rs/issues/606)) es independiente.

[Volver a la selección de idioma](#streamerbot-integration--experimental)

---

## References / Referencias

- [Streamer.bot — Import / Export](https://docs.streamer.bot/guide/core/import-export)
- [WebSocket Client Message](https://docs.streamer.bot/api/triggers/core/websocket/client/websocket-client-message)
- [Register Custom Trigger](https://docs.streamer.bot/api/csharp/methods/core/triggers/register-custom-trigger)
- [Trigger Code Event](https://docs.streamer.bot/api/csharp/methods/core/triggers/trigger-code-event)
- [Get Commands schema](https://github.com/Streamerbot/docs/blob/25fcaebc801d3ca2d3a1b9132abdd821feef713e/streamerbot/3.api/1.sub-actions/core/commands/get-commands.md)
- [Quotes Commands schema reference](https://github.com/Streamerbot/docs/blob/25fcaebc801d3ca2d3a1b9132abdd821feef713e/streamerbot/4.examples/quotes-commands.md)


## 0.4.3 experimental / 1.3.0 package

Five extra lyric overlay actions are appended without altering existing IDs or default chat commands: Show/Hide/Toggle Desktop Lyrics, Set Lyrics Theme (ytmLyricsTheme: 0–7), Set Lyrics Profile (ytmLyricsProfile: 0–3, copies a customized OBS slot into desktop). New actions have no default command. See [lyrics overlays](lyrics-overlays-0.4.3.md). Import and execution still require validation on Streamer.bot.
