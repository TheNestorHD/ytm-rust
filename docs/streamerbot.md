# Streamer.bot Integration — experimental

The plugin shares the original Stream Deck server at `ws://127.0.0.1:26540`. No additional listener, new dependencies, browser access, LAN exposure or breaking changes to the original remote protocol. Interactive requests opt into additional request/reply frames. The plugin's permission keeps that listener enabled independently of Settings > Connections > Stream Deck; either may keep the listener alive. Disable both to stop it. The upstream listener is unauthenticated, loopback-only and rejects browser Origin headers. Other local programs can control the player.

## One-time setup (Streamer.bot 1.0+)

1. In ytm-rs, stop any active Lua plugins, install Streamer.bot Integration from Manage plugins, then enable it. Re-enable the other desired plugins.
2. Open the plugin page, select the folder containing Streamer.bot's Newtonsoft.Json.dll, click **Copy Import String**, then paste into Streamer.bot's Import dialog. Review and import the 18 actions and five commands grouped under ytm-rs. The export is based on schema 23 from the official Streamer.bot 1.0.1 documentation example. The original package imported in Streamer.bot 1.0.7 and worked after Find Refs + Save and Compile. The reference-complete and smooth-volume builds were tested by the user; this song-request revision still needs an import and runtime test.
3. In Streamer.bot, create one WebSocket client under Servers/Clients > WebSocket Clients, named ytm-rs, URL `ws://127.0.0.1:26540`, auto-connect and reconnect enabled. Do not use a browser or a separate server.
4. On **[ytm-rs] Receive snapshot**, add the **WebSocket Client Message** trigger, selecting the ytm-rs client (not Any). The action also checks wsUrl, wsId and wsIdx. All imported Execute C# Code sub-actions request precompilation. The receiver registers custom triggers. If the editor still needs to resolve a reference, use Find Refs and Save and Compile.
5. On **[ytm-rs] Disconnected**, add **WebSocket Client Connection Closed**, selecting the same client. Connect/reconnect the client. Its first snapshot establishes the baseline.
6. Verify the five imported commands, permissions and source checkboxes, then test Now playing, Play / pause, Set volume and Song Request. Do not expose playback controls to untrusted chat users. If the native client list is reordered, reconnect the ytm-rs client to refresh the documented wsIdx.

The import includes actions and five moderator commands with their command triggers, but not the WebSocket client or its Message/Connection Closed trigger bindings: those serialized configurations have not been verified. Configure the client and its two triggers once. Paid redemptions are configured by the streamer.

## Events

Custom triggers under Custom > ytm-rs:
- Connected / initial state: first valid frame after connecting.
- Track changed: title/artist/album identity changes and the new track exists.
- Playback changed: the native playing flag changes.
- Disconnected: the selected client closes.

The original socket sends snapshots, including position changes each second. Only transitions trigger events; ordinary progress updates refresh the non-persisted snapshot. The first snapshot does not pretend a track just changed. The native wire format has no track ID, explicit buffering/paused distinction or track-start event: identical metadata and repeat-one cannot reliably be detected as new tracks. A false playing flag means not playing (possibly buffering), not a confirmed pause. Legacy controls report a send, not confirmed execution. The interactive request operations add correlated results without changing the old snapshots or the queue UI (issue #606).

## Arguments

Both event actions and [ytm-rs] Now playing populate:
`ytmConnected`, `ytmHasTrack`, `ytmTitle`, `ytmArtist`, `ytmAlbum`, `ytmCoverUrl`, `ytmNowPlaying`, `ytmPlaying`, `ytmState` (playing/not_playing/idle/disconnected), `ytmPosition` and `ytmDuration` (seconds), `ytmVolume` (0-100), `ytmLiked`, `ytmShuffle`, `ytmRepeat`.

The default !np command responds to the originating chat automatically. Now playing also fills the arguments for subsequent sub-actions. Remove older duplicate Send Message sub-actions when upgrading.

The control actions are Play / pause, Next, Previous, Volume up/down, Set volume (accepts `ytmVolumePercent` as an integer or numeric string, or the chat command's `rawInput`/`input0`, from 0 to 100; e.g. `!vol 50` after creating that command trigger), Toggle like, Like, Unlike, Toggle shuffle and Repeat cycle/off/all/one. They use the Streamer.bot native WebsocketSend method and the last validated client's index. The argument ytmCommandSent means the send call was made without an exception, not that playback changed.

## Validation

The C# source is included in assets/streamerbot. The Rust test checks the export envelope, round-trip JSON and IDs; run cargo test --locked plugins::streamerbot. Build cargo build --release --locked. Verify the import preview, C# references, client connection/reconnection, change-track, play/not-playing deduplication, all controls, globals after disconnect, simultaneous Stream Deck/OBS/Remote Control, and resource usage. No Windows or Streamer.bot runtime test has been performed for this revision. The original visual queue work and upstream issue #606 remain separate. Song Requests use the existing Enqueue action.

References:
- https://docs.streamer.bot/guide/core/import-export
- https://docs.streamer.bot/api/triggers/core/websocket/client/websocket-client-message
- https://docs.streamer.bot/api/csharp/methods/core/triggers/register-custom-trigger
- https://docs.streamer.bot/api/csharp/methods/core/triggers/trigger-code-event
- https://github.com/Streamerbot/docs/blob/25fcaebc801d3ca2d3a1b9132abdd821feef713e/streamerbot/3.api/1.sub-actions/core/commands/get-commands.md (schema reference only; no example actions copied)

## Repair existing actions without rebuilding ytm-rs

On Windows, export only the ytm-rs action group in Streamer.bot, including its existing triggers and commands. Keep an original export file as a backup. Export to Clipboard, then from this repository run `powershell -NoProfile -File .\\tools\\Repair-StreamerBotExport.ps1 -StreamerBotDirectory 'D:\\Streamer.bot'` (substitute the actual folder). The script checks the three references, patches only the original ytm-rs C# sub-actions and writes the repaired import string to the clipboard. It never reads or edits Streamer.bot application data. Review the import preview, overwrite the matching ytm-rs actions only, and check that their trigger bindings remain correct. The import schema can differ across releases; if the repair refuses the input or the preview is unexpected, retain the original actions and use Find Refs + Save and Compile. This script has not been executed in the user's Windows environment.

### Volume command (1.0.2)

Bind [ytm-rs] Set volume to a command such as `!vol`. `!vol 50` sends 0.5, `!vol 0` mutes and `!vol 100` sets maximum volume. Empty, non-integer or out-of-range values are rejected. For action-to-action automation, explicitly set `ytmVolumePercent`; it takes precedence over chat input. No extra Set Argument step is required for chat commands. The legacy non-chat path reports `ytmCommandSent`; a chat command also receives confirmed result feedback.

### Smooth remote volume

Absolute `set_volume` commands on the shared native Stream Deck/Streamer.bot WebSocket glide to the requested slider level in approximately one second. The existing audio thread performs the change, waking briefly only during the glide (20 ms for local output; 100 ms for network speakers). No new threads or repeated WebSocket commands. The native slider, keyboard/wheel volume steps and browser remote volume remain immediate and cancel a glide. A new absolute command retargets from the current level; switching the active output volume domain cancels it. The player's existing volume curve, normalization, crossfade and sleep gain still apply. A stalled audio thread may extend the glide instead of making a large catch-up jump. Network speaker response times are receiver-dependent. This is not a hearing protection limiter. The existing import string/protocol remains compatible. Tests cover monotonic ramp, exact final volume, retargeting, manual cancellation and stalls; the user confirmed the smooth volume build on Windows.

## Song Requests and default chat commands (1.1.0)

The package adds !np, !pp, !skip, !vol and !sr, linked to their five actions. All use Streamer.bot's Allow / Moderators group and additionally check the native isModerator flag or broadcaster user ID at runtime for ordinary chat commands. No command is assigned to the other actions. Streamer.bot may disable imported commands for security; inspect and enable these four in Commands. The schema 23 sample establishes the command/trigger shape and moderator group, but does not document all source flag values. The export uses a compatibility source mask (255); verify Twitch Message, YouTube Message and Kick Message are checked and untick other sources. The C# command guard rejects non-message sources and other platforms even if selected.

For canjes/donations bind the event to Song Request; rawInput is preferred, ytmRequestQuery is a fallback. The event's userName/user and commandSource/userType determine the chat, with ytmRequestPlatform optionally provided for external events. Set broadcast.id or broadcastId for a specific YouTube broadcast; otherwise the latest monitored broadcast is used. Commands use the bot account with broadcaster fallback. A custom event with no platform logs the result rather than broadcasting to all chats.

The player resolves YouTube song links with the native API or searches songs/videos, then validates the exact ID against the current track, upcoming queue entries and recently played history. History is session-local (not saved across restarts), tracks actual playback including manual selections, and is retained for up to 60 minutes. Plugin settings enable/disable requests and the three duplicate checks; recent defaults to 15 minutes. Native explicit-song filtering still applies. Guest jams cannot enqueue or toggle playback. All search results are revalidated on the UI thread before using native Enqueue. Concurrent lookups are bounded to 8; queue additions are processed in request arrival order. No arbitrary URLs are fetched. Existing queue UI is unchanged.

New opt-in ytm_request frames carry a request ID and reply only to the originating socket. Existing Stream Deck snapshots/commands are unchanged. !pp reports the actual observed playback state, !vol reports the actual target slider level, and !sr reports queue insertion or the rejection reason. The receiver publishes the custom trigger ytm.request_result with ytmRequestId, ytmRequestStatus, ytmRequestTitle, ytmRequestArtist, ytmRequestVideoId, ytmRequestUrl, ytmRequestDuration, ytmRequestPlatform, ytmRequestUser and ytmReply. A socket that disconnects before a result may not receive a reply. Back up existing actions and commands before reimport: overwriting can replace manually configured WebSocket triggers and chat sub-actions. Bind Receive snapshot and Disconnected again if needed, and remove duplicates of older manually-created commands.

The package and Rust changes require compilation and integration testing in Streamer.bot 1.0.7; the exact three-platform import flag mapping needs confirmation in the UI.

Schema reference for command permissions and trigger bindings: https://github.com/Streamerbot/docs/blob/25fcaebc801d3ca2d3a1b9132abdd821feef713e/streamerbot/4.examples/quotes-commands.md (schema only). The chat guard deliberately only applies to the five actions with default chat commands; actions without a default command retain their prior behavior.

## Follow-up test build (1.2.0)

The five default commands include !skip. Chat !np sends a correlated now request to the player rather than using Streamer.bot's cached snapshot. A non-chat Now playing invocation still returns the most recent snapshot synchronously. !skip reports a change to the next queue entry, or reports that no next song exists. The receiver normalizes native argument types and accepts correlated results from the validated local endpoint even when a cached client ID is outdated. Debug logging includes request ID, operation, status and platform. Song requests use the next-song priority block in FIFO order; normal playlist entries remain behind that block. Native repeat/shuffle and manual queue editing still apply. The client/triggers and exact command source mask require a genuine Streamer.bot 1.0.7 export before they can be serialized reliably; do not assume 255 selects only the desired three sources. Reimport both sending and receiving actions together. Windows runtime verification remains required.
