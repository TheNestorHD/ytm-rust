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

## Lua plugins: experimental API v1

See [Lua plugin documentation](lua-plugins.md). The optional local interpreter, settings page, example plugin, restricted event API and manual playback control are implemented on the separate experimental/lua-plugins branch. Compilation, the generated lockfile and runtime measurements remain to be validated locally. No HTTP, arbitrary file access or automatic plugin startup in v1.

No changes to login, advertising, audio/video decoding or upstream playback network resolution are planned. Preserve GPL-3.0-only and all attribution. No automatic merge/release.
