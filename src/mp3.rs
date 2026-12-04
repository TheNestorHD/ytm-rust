//! Optional, on-demand MP3 conversion for the download path only.
//! No additional encoder process runs during normal playback.
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context;
use lofty::prelude::*;
use lofty::tag::{ItemKey, Tag, TagType};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn encode(audio: &[u8], output: &Path, kbps: u32) -> anyhow::Result<()> {
    anyhow::ensure!(matches!(kbps, 128 | 192 | 256 | 320), "unsupported MP3 bitrate");
    // Unique private work directory; never pass media URLs, cookies or credentials
    // to the converter. The caller owns the output's temporary file and final rename.
    let dir = std::env::temp_dir().join(format!("ytm-mp3-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir)?;
    let scratch = Scratch(dir);
    let input = scratch.0.join("input.audio");
    std::fs::write(&input, audio)?;
    let binary = std::env::var_os("YTM_FFMPEG").filter(|v| !v.is_empty()).unwrap_or_else(|| "ffmpeg".into());
    let mut command = Command::new(binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n", "-protocol_whitelist", "file,pipe", "-i"])
        .arg(&input)
        .args(["-map", "0:a:0", "-vn", "-map_metadata", "-1", "-c:a", "libmp3lame", "-b:a"])
        .arg(format!("{kbps}k"))
        .args(["-id3v2_version", "3", "-f", "mp3"])
        .arg(output);
    let result = command.output().context("MP3 conversion requires FFmpeg with libmp3lame (PATH or YTM_FFMPEG)")?;
    anyhow::ensure!(result.status.success(), "FFmpeg MP3 conversion failed: {}", String::from_utf8_lossy(&result.stderr).chars().take(500).collect::<String>());
    anyhow::ensure!(std::fs::metadata(output)?.len() > 0, "FFmpeg produced an empty MP3");
    Ok(())
}

pub fn read_tag(path: &Path) -> anyhow::Result<Tag> {
    let file = lofty::probe::Probe::open(path)?
        .guess_file_type()?
        .options(lofty::config::ParseOptions::new().read_properties(false))
        .read()?;
    Ok(file.tag(TagType::Id3v2).cloned().unwrap_or_else(|| Tag::new(TagType::Id3v2)))
}

pub fn tag(path: &Path, track: &crate::model::Track, cover: Option<Vec<u8>>) -> anyhow::Result<()> {
    let mut tag = read_tag(path)?;
    tag.insert_text(ItemKey::TrackTitle, track.title.clone());
    tag.insert_text(ItemKey::TrackArtist, track.artist_line());
    if let Some(artist) = track.artists.first() {
        tag.insert_text(ItemKey::AlbumArtist, artist.name.clone());
    }
    if let Some(album) = &track.album {
        tag.insert_text(ItemKey::AlbumTitle, album.name.clone());
    }
    if let Some(n) = track.track_nr {
        tag.insert_text(ItemKey::TrackNumber, n.to_string());
    }
    if track.explicit {
        tag.insert_text(ItemKey::ParentalAdvisory, "1".to_owned());
    }
    let mime = cover.as_ref().and_then(|c| match c.get(..4) {
        Some([0xff, 0xd8, ..]) => Some(lofty::picture::MimeType::Jpeg),
        Some([0x89, b'P', b'N', b'G']) => Some(lofty::picture::MimeType::Png),
        _ => None,
    });
    if let (Some(c), Some(mime)) = (cover, mime) {
        tag.push_picture(lofty::picture::Picture::unchecked(c).pic_type(lofty::picture::PictureType::CoverFront).mime_type(mime).build());
    }
    tag.save_to_path(path, lofty::config::WriteOptions::default())?;
    Ok(())
}
