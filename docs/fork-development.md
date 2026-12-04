# Fork development: MP3 and Lua

Experimental branch only; keep upstream main intact. Base: ytm-rs 0.4.1, commit 50ca830ecd8ee061f6e1198989ba3ab0fcad6495.

## MP3 (first experimental implementation)

Settings > Downloads > File format now includes MP3 at 128, 192, 256 and 320 kbps. The existing M4A/Opus paths are unchanged. FFmpeg with libmp3lame must be installed and discoverable via PATH or the explicit YTM_FFMPEG executable path. It is launched only for conversion. Use only media you are authorized to download and convert. Source audio is converted with additional loss, not upgraded to a higher fidelity.

The download index continues to reference one file per song; existing downloads are reused rather than automatically converted. The new selection applies to new downloads. Local MP3 files use the existing native Rodio MP3 decoder; ID3 cover art and lyrics use Lofty. Timestamped lyrics are stored as LRC text in USLT; this is not a binary SYLT implementation.

The updater's default GitHub endpoints target this fork rather than upstream. There are no fork releases yet. Use a separate portable test copy (portable.txt next to the executable) and disable automatic updates during experiments. OS credential storage may still be shared by the existing application; do not assume the portable copy isolates accounts.

### Validation still required

- cargo test --locked
- cargo clippy --locked --all-targets -- -D warnings
- cargo build --release --locked on Windows
- Test MP3 from AAC and Opus source at all four rates, title/artists/album/cover and lyric updates, offline play, seek, gapless, unavailable FFmpeg and corrupt input, duplicate names, cancellation, disk full and playlist downloads.
- Compare long-running memory/CPU/GPU to the original; verify no converter process remains after a download.
- Test M4A and Opus unchanged. Do not merge to main until verified.

## Lua plugins: proposed next milestone (not implemented)

Use embedded Lua 5.4 through mlua, with vendored Lua, after checking versions and updating Cargo.lock locally. No external interpreter resident in idle. Plugins disabled by default, individual enablement, restart/reload support, manifest with ID/name/version/API version, explicit permissions, per-plugin Lua state, no native extensions. Keep the UI/audio loop isolated from callbacks using bounded queues; never block the renderer, audio, or network worker. Run on a separate worker; enforce script size, memory and instruction/time budgets; disable a plugin on repeated failures. Remove io, os, debug, package, load, loadfile, dofile, require, untrusted bytecode, coroutine and unbounded facilities. A Lua sandbox is not an OS security boundary; use process isolation if hostile third-party scripts must be supported.

Proposed API v1: on_track_changed, on_playback_state_changed, on_download_finished; read-only snapshots with public title, artist, album, position, duration and play state; controlled playback commands only with explicit permission. Add UI controls and authenticated network permissions only after reviewing security. Never expose credentials, cookies, account tokens, arbitrary files, process execution, or direct database access.

Potential plugins: OBS now-playing, Streamer.bot notifications, local automation, custom scrobbling (actual plays only), user-approved network integrations. Add a small example and unit tests for malformed manifests, infinite loops, memory exhaustion, blocked globals and cross-plugin isolation before enabling script loading.

No changes to login, account behavior, advertising, playback network resolution or upstream interface are planned. Preserve GPL-3.0-only and all attribution. No automatic merge/release.
