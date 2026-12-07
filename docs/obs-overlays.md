# OBS Overlays — first experimental streaming plugin

No dependencies added; the existing Lua runtime and settings manager are used. The native host provides an opt-in, loopback-only HTTP bridge. Lua registers four copy buttons with `ytm.overlay_url(kind)` after granting the `obs_overlay` permission. The existing Stream Deck WebSocket, YouTube authentication, playback, audio/video decoding, downloaders and queue are untouched.

## Install and use

1. Settings > Plugins > Manage plugins. Stop active plugins first, then click Install at OBS Overlays.
2. Open OBS Overlays in the Plugins navigation. Choose the HTTP port, theme, accent, cover/progress visibility, paused behavior and lyrics font size while disabled.
3. Enable. Copy each URL via the buttons. In OBS, add a Browser source, paste a URL, and set the dimensions below. Do not use Local file mode.
4. Enable Start automatically if desired, after reviewing the exact approved plugin source. The token remains stable across normal restarts and disable/enable. If the port changes, copy new URLs. URLs contain a local private token; do not share them or include them in screenshots or scene exports without reviewing them. To rotate the token later, clear its local saved preference with the app closed (there is not yet a reset button).
5. If OBS started before the plugin, refresh the Browser source after the plugin is enabled. A source that already loaded recovers automatically from an interrupted listener.

| Source | Suggested dimensions |
| --- | --- |
| Now playing | 760 x 160 |
| Cover | 512 x 512 |
| Progress | 600 x 64 |
| Lyrics | 1200 x 180 |

Lyrics show the current line and a dimmed preview of the next line, using the player's existing timing adjustment and output latency. The current line highlights progressively with actual word timing when available, or an estimated line-duration sweep otherwise. At the next line, the old line shrinks/fades upward, the preview slides up and enlarges, and a new preview enters from below. Short gaps retain the completed line; long instrumental gaps fade the old line while retaining the upcoming preview. Untimed or missing lyrics make the lyrics source completely transparent, including attribution and previews. No artificial timestamps or estimated reading pace are generated. The other browser sources remain independent. Ordinary provider names are hidden; Unison's required source/contributor attribution is retained. Only show lyrics/cover art in broadcasts when you have the necessary permissions. No video, queue or whole lyrics file is served.

## Scope and security

HTTP uses 127.0.0.1 only (default port 26541, configurable among 26541–26549), per-plugin random token in the URL, exact Host checks, same-origin GET-only routes, no CORS, no filesystem, no remote controls, and bounded request size/time. The player publishes a bounded snapshot at the existing plugin poll cadence (250 ms). Browser sources interpolate progress locally. The fixed embedded HTML uses textContent for dynamic strings and only HTTPS cover URLs. No external scripts or libraries. No additional process. Disable/failure/exit stops the listener. The local URL is a capability, not a security boundary against other software on your computer. This does not permit LAN access; that will be addressed separately with explicit user opt-in and authentication for Remote Control.

The first version uses a host-owned page set rather than allowing arbitrary Lua HTTP routes or file serving. The `obs_overlay` permission is specific to this capability. The Lua event API remains backward-compatible (revision 3). There is no Streamer.bot import string, Song Requests or queue integration here; upstream issue #606 remains untouched.

## Verification

Build with `cargo build --release --locked`. Run `cargo test --locked plugins::overlay::tests`, then test all four Browser sources, pause/resume, seek, next, no timed lyrics, disabled plugin, port conflict, autostart, source refresh and unchanged MP3 downloads. Check private URLs persist after clean restart, and compare CPU/RAM with the plugin off/on. The current implementation is an experimental first build, not yet validated on the user's Windows machine or OBS.

## Smooth overlays update

A bounded three-worker HTTP pool keeps idle browser connections from serially delaying every source. The browser retains its last good state for four seconds during transient fetch failures, does not reload unchanged cover art, and preloads new covers before replacing the old image. Progress and lyrics use local interpolation between server updates, reset on seeks or song changes, and freeze on pause/buffering. The lyric timeline includes at most five nearby lines, not the full song. No plugin reinstall or Lua changes are required; rebuild the app and refresh each existing Browser source once. Validate all four sources concurrently, particularly transitions during seeking, long instrumental gaps, pause/resume, loss of the local listener, repeated tracks and minimized/tray operation. The animations approximate the native player, not its theme-specific per-word effects exactly.

## OBS lyric timing compensation

In Settings > Plugins > OBS Overlays, the OBS lyrics offset slider adjusts the lyric clock from -2000 to +2000 ms in 50 ms increments. Default +800 ms compensates for observed browser-source delay. Positive values advance lyrics; negative values delay them; double-click the slider to reset to 0. Updates take effect at the next plugin snapshot without a plugin restart and persist in the application's normal settings saves. Existing installed Lua files, approved autostart, and URLs are unchanged. The offset is per plugin and applied before choosing the lyric window, affecting only lyric timing/highlighting, not native lyrics, playback, or other overlays. Verify on both line- and word-synced lyrics while playing and paused, at the endpoints, and after a clean restart.

## Romanized lyrics

For synchronized lines written in non-Latin scripts, the overlay displays the original text and its romanized reading below it, both in the current and upcoming line. Provider-supplied readings take priority; otherwise it reuses the app's existing romanization/translation cache and request pipeline, including when native romanization is off. Timed romanizations retain their real timestamps; untimed readings follow the line visually without fabricated word timings. Missing or non-Latin readings are omitted. Romanization availability depends on the original providers and existing translation service, not all languages or songs are guaranteed. Ordinary Latin lyrics are unchanged. The extra line is smaller and fitted to the browser source height; use a taller source if the text is especially long. Untimed songs remain completely transparent. Existing Lua files, settings, URLs and offset are unchanged.


## Experimental 0.4.3 lyric profiles

See [the shared desktop/OBS lyric theme editor](lyrics-overlays-0.4.3.md). Existing browser source URLs remain compatible; the new style slots use browser fragments.

The redesigned editor is on Settings > Plugins > OBS Overlays. Desktop Lyrics is installed separately from Manage plugins. See [layered desktop overlay and fitting tests](lyrics-overlays-0.4.3.md).

## 0.4.3 animation regression fix

The existing lyrics URL uses the original 0.4.2 two-row layout and progressive sweep whenever the Default custom theme is disabled. To use that original look without deleting a saved custom theme, append `#legacy` to the existing lyrics URL. Custom profiles (`#profile=1` to `#profile=3`) keep their own settings and line counts. The Slide animation restores scrolling, scaling and fading together. It also keeps the original line-duration visual sweep when real-word highlighting is off; real-word karaoke uses provider timings, with a visual interpolation for line-synced sources. The display estimates are not provider word timestamps. No desktop renderer, plugin settings, ports or tokens changed.

Refresh the OBS browser source cache after rebuilding the app. Test the embedded page's state/role/timing logic without external dependencies using `node tests/obs-overlay-regression.mjs`. This uses a DOM double; visual CEF testing is still necessary.
