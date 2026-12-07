# Local Lua plugins — experimental API v1

Lua 5.4 is statically built with mlua's vendored feature. No external Lua installation,
browser, or additional process is required. Plugins are experimental and disabled by default; optional autostart requires explicit approval of the exact source (revision 2). There is no automatic installation from the internet.

## Install and test

Open Settings > Plugins. Use Install example, then Enable. The last message changes
when a track or playback state changes, or a song is saved. Run action calls the example's
manual callback. Disable stops the worker. To modify a plugin, disable all workers, edit
its files, then Refresh. Enabling executes the exact source read during the last scan.
The example installer refuses to overwrite an existing folder.

## Plugin format

Each plugin has its own folder in the app data directory's plugins folder. The folder
name must equal the manifest ID. Only manifest.json and main.lua are read.

Example manifest:

~~~json
{
  "id": "my-plugin",
  "name": "My plugin",
  "version": "1.0.0",
  "api_version": 1,
  "description": "My playback extension",
  "permissions": []
}
~~~

IDs use lowercase ASCII letters, digits, dots, underscores and hyphens. The maximum
source size is 128 KiB and the manifest is limited to 16 KiB. The only optional
permission is "playback_control"; enabling a plugin with that permission grants
manual playback commands, clearly shown in its row.

## Callbacks

All are optional. Globals that share a callback name must be functions or nil.

| Callback | Argument(s) |
| --- | --- |
| on_load | none, after the script is loaded |
| on_track_changed | track table or nil; first snapshot and subsequent metadata changes |
| on_playback_state_changed | state string, snapshot table |
| on_tick | changed snapshot, usually about once a second during playback |
| on_download_finished | track table, for new files saved by the downloader |
| on_action | most recent snapshot or nil; explicit Run action button |
| on_unload | none; best effort on normal disable, not after an error |

A track contains id, title, artist and album (nil if unavailable). A snapshot has
track (or nil), state (idle/buffering/playing/paused), position_ms (rounded to a
second), duration_ms, and volume (0..1). Events describe player state, not evidence
of a completed listening session. Downloads are best-effort and coalesced by song
as in the existing index. The queues are bounded; busy plugins can drop events.
Plugins receive independent Lua tables, not references to the application.

Host API:
- ytm.api_version: 1
- ytm.log(message): update the last message in the plugin row (512 characters).
- ytm.command("toggle" / "next" / "previous"): requires the playback_control
  permission AND a direct user click on Run action. One command per successful
  callback. No automatic commands from playback events.

Example manual controller:

~~~lua
function on_action(snapshot)
    ytm.command("toggle")
end
~~~

## Boundaries and limits

Each enabled plugin gets its own Lua VM and worker thread, with a 4 MiB Lua
allocator limit. VM callbacks have an approximately 100,000-instruction budget
and a 25 ms elapsed-time check at instruction hooks. A callback error stops that
plugin and shows its error. No Lua VM runs on the audio, UI or network threads.
With all plugins disabled there are no plugin worker threads or periodic polling.

No access to host files, network, native modules, processes, credentials, cookies
or account tokens. OS, I/O, package, debug, coroutine, dynamic loading, protected
calls, metatable mutation and string pattern operations are excluded. Source
chunks are text-only. Limits are not hard real-time limits: native C library
operations and the Lua parser may not be interruptible by instruction hooks.
The in-process interpreter is not an OS security boundary. Only run scripts you
trust; sandboxing hostile third-party scripts would require separate isolation.
Up to eight workers and 32 plugin directory entries are supported.

The current API deliberately does not allow HTTP requests, direct OBS/Streamer.bot
connections, arbitrary filesystem access, rendering UI or custom audio effects.
These are future scoped capabilities, not implemented features.

## Development and validation

The Lua dependency has now been resolved and Cargo.lock is checked in. Build with cargo build --release --locked. Revision 2 has not yet been compiled or runtime-tested on Windows.

Run cargo test plugins::tests and verify both disabled and enabled RAM/CPU. Test
plugin enable/disable, errors, infinite loops, the example, playlist downloads,
the manual command permission, and ordinary playback/video/MP3 regression cases.

## API v1, revision 2

Settings now lists a separate page per installed plugin under Plugins; Manage plugins scans and installs the example. Existing v1 callbacks are unchanged. Optional on_event(kind, json) receives a structured JSON envelope with event and data fields for track.changed, playback.state_changed, player.snapshot and download.finished. Track tables also expose duration_ms and cover_url when known. Each plugin page shows a bounded history of 32 event/log messages. These are best-effort state observations, not a lossless event bus.

Manifest settings: optional array of up to 12 objects with key, label, kind (text, boolean or choice), default (string), and choices (array of strings for choice). Settings are edited while stopped. ytm.get_setting(key) reads the selected value when enabled. ytm.storage_get(key) and ytm.storage_set(key, value_or_nil) require storage permission. They use bounded per-plugin key/value data (32 KiB, 32 keys, 2048 bytes per value) saved with the app settings on normal saves, not a secret store or arbitrary filesystem. ytm.copy_button(label, value) registers a button that copies only on a user click, up to eight buttons, 64 KiB each. It can be used for a Streamer.bot import string. Never store or expose credentials.

Start automatically is explicit opt-in after enabling. Approval is tied to SHA-256 of the manifest and exact main.lua source. Changing either requires approval again; disabling revokes autostart. A plugin error disables that worker; its approval is cleared when preferences are saved. No new dependencies.

The native Stream Deck WebSocket remains unchanged: ws://127.0.0.1:26540. Upstream issue #606 proposes queue window and play-by-index/id. Do not duplicate that work in this branch. The socket refuses browser Origin headers; browser overlays will require a separate opt-in, restricted read-only bridge in a future step. No HTTP server, outbound HTTP, LAN control, search, lyrics or Streamer.bot import package is implemented by this revision.

### Revision 2 example

Copy the directory examples/plugins/stream-api-example to the app's plugins folder, stop active plugins, then refresh Manage plugins. Open its individual settings page. Configure the prefix, event mode and logging option before enabling it. Verify the Copy WebSocket URL button and restart with explicit autostart enabled. Its counter tests private storage; it does not connect to any socket or send data to Streamer.bot. It is a test plugin only.

## API v1, revision 3 (OBS branch)

The opt-in `obs_overlay` permission adds `ytm.overlay_url(kind)` for four host-owned local browser sources: now-playing, cover, progress and lyrics. It does not provide arbitrary network or file access. See [OBS Overlays](obs-overlays.md) for setup, security boundaries and tests. The existing WebSocket and queue remain unchanged.

## API v1 revision 4 (Remote Control branch)

The opt-in `web_remote` permission enables a native, bounded, token-authenticated HTTP listener and built-in browser remote. It is local-only by default; LAN requires explicit plugin configuration. Native QR pairing is drawn inside the settings page. No arbitrary Lua sockets are added. See [Remote Control](web-remote.md). The existing Stream Deck WebSocket and OBS transport remain separate and unchanged. Queue browsing is deferred.

Remote Control completion: account-scoped playlist/favorite browsing and persistent browser authorizations (one-time QR and per-device revocation) are implemented; queue browsing and administration remain deferred until upstream #606. The first QR pairing after upgrading must be performed again. See [Remote Control](web-remote.md).

## API v1 revision 5 (Streamer.bot branch)

The `streamerbot` permission holds the existing loopback Stream Deck WebSocket active without a new transport. Plugin settings provide the URL and an experimental Streamer.bot 1.0+ action import package. Configure the native client and two triggers once; see [Streamer.bot](streamerbot.md). The original wire format, OBS, web remote and upstream queue are unchanged. No arbitrary Lua networking is added.


### Desktop lyrics (0.4.3 experimental)

The existing playback_control permission and user-triggered on_action restriction also apply to ytm.command("lyrics_show"), ytm.command("lyrics_hide"), ytm.command("lyrics_toggle"), ytm.command("lyrics_theme:2") (0–7), and ytm.command("lyrics_profile:1") (0–3, copy custom OBS slot to desktop). No automatic controls from snapshot events.

The bundled Desktop Lyrics plugin must be installed and enabled before desktop show/toggle commands can make a native window appear. Its reserved desktop_lyrics capability does not expose arbitrary native window APIs to Lua. Its host-owned layered surface uses no web server. See [desktop lyrics](lyrics-overlays-0.4.3.md).
