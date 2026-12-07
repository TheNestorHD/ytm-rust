//! On-demand FFmpeg for new MP3 downloads only. No startup task, extra dependency,
//! or converter in the normal playback path. The managed Windows x64 distribution
//! is a pinned upstream-provider archive, not a floating "latest" executable.
use anyhow::Context;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

// Gyan's static GPLv3 Essentials release, which includes libmp3lame.
// Digest and byte count from the immutable release asset metadata. Review them
// together when updating the pinned build. Never execute an unverified archive.
const VERSION: &str = "9.1-gyan-essentials-win64";
const URL: &str = "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip";
const ARCHIVE_SHA256: &str = "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd";
const ARCHIVE_SIZE: u64 = 119_467_219;
const ARCHIVE_ROOT: &str = "ffmpeg-9.1-essentials_build";
const MAX_EXE: u64 = 256 * 1024 * 1024;
const MAX_LICENSE: u64 = 1024 * 1024;
const EXE: &str = "ffmpeg.exe";

// One preparation at a time, even for a playlist with several download workers.
// Cache verification is performed once per app session, not once per song.
static MANAGED: tokio::sync::Mutex<Option<(PathBuf, u64)>> = tokio::sync::Mutex::const_new(None);

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn external(explicit: Option<OsString>, path: Option<OsString>) -> Option<PathBuf> {
    if let Some(exe) = explicit.filter(|p| !p.is_empty()) {
        return Some(exe.into());
    }
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    // Don't implicitly search the working directory for an executable.
    std::env::split_paths(&path?).filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name)).find(|p| p.is_file())
}

fn sha256_file(path: &Path) -> anyhow::Result<String> {
    let mut file = BufReader::new(File::open(path)?);
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 { break; }
        hash.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn cached(dir: &Path) -> anyhow::Result<u64> {
    let path = dir.join(EXE);
    let size = fs::metadata(&path)?.len();
    anyhow::ensure!(size > 0 && size <= MAX_EXE, "invalid cached FFmpeg size");
    let expected = fs::read_to_string(dir.join("sha256.txt"))?;
    anyhow::ensure!(sha256_file(&path)? == expected.trim(), "cached FFmpeg checksum mismatch");
    Ok(size)
}

// Only open exact expected entries. Do not unpack arbitrary paths or symlinks,
// ffplay, ffprobe or any other executable from the archive.
fn copy_entry(
    archive: &mut zip::ZipArchive<BufReader<File>>,
    name: &str,
    output: &Path,
    max: u64,
) -> anyhow::Result<u64> {
    let entry = archive.by_name(name)?;
    anyhow::ensure!(!entry.is_dir() && entry.size() > 0 && entry.size() <= max,
        "invalid FFmpeg archive entry size: {name}");
    let expected = entry.size();
    let mut file = BufWriter::new(File::create(output)?);
    let count = std::io::copy(&mut entry.take(max + 1), &mut file)?;
    file.flush()?;
    anyhow::ensure!(count == expected && count <= max, "invalid extracted size: {name}");
    Ok(count)
}

fn unpack(zip_path: &Path, ready: &Path) -> anyhow::Result<u64> {
    fs::create_dir(ready)?;
    let mut archive = zip::ZipArchive::new(BufReader::new(File::open(zip_path)?))?;
    let size = copy_entry(&mut archive, &format!("{ARCHIVE_ROOT}/bin/{EXE}"), &ready.join(EXE), MAX_EXE)?;
    // Preserve the distribution's license, using only known names.
    // zip 9.x yields Result<Cow<str>, ZipError> for each filename.
    let candidates = [format!("{ARCHIVE_ROOT}/LICENSE"), format!("{ARCHIVE_ROOT}/LICENSE.txt")];
    let license = archive.file_names()
        .filter_map(Result::ok)
        .find(|name| candidates.iter().any(|expected| expected.as_str() == name.as_ref()))
        .map(|name| name.into_owned())
        .context("FFmpeg archive is missing its license")?;
    copy_entry(&mut archive, &license, &ready.join("LICENSE.txt"), MAX_LICENSE)?;
    let hash = sha256_file(&ready.join(EXE))?;
    fs::write(ready.join("sha256.txt"), format!("{hash}\n"))?;
    fs::write(ready.join("BUILD_INFO.txt"), format!(
        "FFmpeg {VERSION}\nDistribution: {URL}\nArchive SHA-256: {ARCHIVE_SHA256}\nProvider: https://www.gyan.dev/ffmpeg/builds/\nSource: https://ffmpeg.org/download.html\n"
    ))?;
    Ok(size)
}

fn verify_archive(size: u64, sha: &str) -> anyhow::Result<()> {
    anyhow::ensure!(size == ARCHIVE_SIZE, "FFmpeg archive has unexpected length");
    anyhow::ensure!(sha == ARCHIVE_SHA256, "FFmpeg archive SHA-256 mismatch");
    Ok(())
}

async fn fetch(http: &reqwest::Client, root: &Path, final_dir: &Path) -> anyhow::Result<u64> {
    fs::create_dir_all(root)?;
    let scratch = Scratch(root.join(format!("prepare-{}", uuid::Uuid::new_v4())));
    fs::create_dir(&scratch.0)?;
    let zip_path = scratch.0.join("ffmpeg.zip.part");
    let ready = scratch.0.join("ready");
    log::info!("ffmpeg: downloading pinned {VERSION} archive ({ARCHIVE_SIZE} bytes)");
    let mut response = http.get(URL).timeout(Duration::from_secs(900)).send().await?.error_for_status()?;
    let mut writer = BufWriter::new(File::create(&zip_path)?);
    let mut hash = Sha256::new();
    let mut size = 0u64;
    while let Some(chunk) = response.chunk().await? {
        size = size.checked_add(chunk.len() as u64).context("FFmpeg archive size overflow")?;
        anyhow::ensure!(size <= ARCHIVE_SIZE, "FFmpeg archive exceeds the pinned size");
        hash.update(&chunk);
        writer.write_all(&chunk)?;
    }
    writer.flush()?;
    drop(writer);
    verify_archive(size, &format!("{:x}", hash.finalize()))?;
    // Decompression and hashing the extracted executable are blocking disk work.
    let final_dir = final_dir.to_owned();
    tokio::task::spawn_blocking(move || -> anyhow::Result<u64> {
        let _scratch = scratch; // keep the archive until unpacking finishes
        let size = unpack(&zip_path, &ready)?;
        // A second player process may have already installed the same verified build.
        if let Ok(size) = cached(&final_dir) {
            return Ok(size);
        }
        if final_dir.exists() {
            fs::remove_dir_all(&final_dir).context("could not remove invalid managed FFmpeg")?;
        }
        fs::rename(&ready, &final_dir).context("could not install verified FFmpeg")?;
        log::info!("ffmpeg: installed verified {VERSION}");
        Ok(size)
    }).await?
}

/// Explicit executable and an existing PATH installation take precedence.
/// On Windows x64 otherwise download once into the existing data directory
/// (portable profiles use their own data directory, just as Node does).
pub async fn ensure(http: &reqwest::Client, data_dir: &Path) -> anyhow::Result<PathBuf> {
    if let Some(exe) = external(std::env::var_os("YTM_FFMPEG"), std::env::var_os("PATH")) {
        return Ok(exe);
    }
    anyhow::ensure!(cfg!(all(target_os = "windows", target_arch = "x86_64")),
        "MP3 requires FFmpeg with libmp3lame on PATH or YTM_FFMPEG on this platform");
    let root = data_dir.join("ffmpeg");
    let final_dir = root.join(VERSION);
    let bin = final_dir.join(EXE);
    let mut state = MANAGED.lock().await;
    if state.as_ref().is_some_and(|(p, size)| p == &bin && fs::metadata(&bin).is_ok_and(|m| m.len() == *size)) {
        return Ok(bin);
    }
    let dir = final_dir.clone();
    let size = match tokio::task::spawn_blocking(move || cached(&dir)).await? {
        Ok(size) => size,
        Err(_) => fetch(http, &root, &final_dir).await.context("could not prepare FFmpeg for the first MP3 download")?,
    };
    *state = Some((bin.clone(), size));
    Ok(bin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_archive_must_match_both_size_and_digest() {
        assert!(verify_archive(ARCHIVE_SIZE, ARCHIVE_SHA256).is_ok());
        assert!(verify_archive(ARCHIVE_SIZE - 1, ARCHIVE_SHA256).is_err());
        assert!(verify_archive(ARCHIVE_SIZE, &"0".repeat(64)).is_err());
    }

    #[test]
    fn explicit_converter_takes_precedence_and_empty_override_is_ignored() {
        let explicit = PathBuf::from("my-ffmpeg");
        assert_eq!(external(Some(explicit.clone().into_os_string()), None), Some(explicit));
        assert_eq!(external(Some(OsString::new()), None), None);
        assert_eq!(external(None, Some(OsString::from("."))), None);
    }

    #[test]
    fn cached_converter_must_match_its_extracted_digest() {
        let scratch = Scratch(std::env::temp_dir().join(format!("ytm-ffmpeg-test-{}", uuid::Uuid::new_v4())));
        fs::create_dir(&scratch.0).unwrap();
        let bin = scratch.0.join(EXE);
        fs::write(&bin, b"abc").unwrap();
        assert!(cached(&scratch.0).is_err());
        fs::write(scratch.0.join("sha256.txt"), sha256_file(&bin).unwrap()).unwrap();
        assert_eq!(cached(&scratch.0).unwrap(), 3);
        fs::write(&bin, b"xyz").unwrap();
        assert!(cached(&scratch.0).is_err());
    }

    #[test]
    fn extracts_only_the_expected_executable_and_license() {
        for name in ["LICENSE", "LICENSE.txt"] {
            check_extraction(name);
        }
    }

    fn check_extraction(license_name: &str) {
        let scratch = Scratch(std::env::temp_dir().join(format!("ytm-ffmpeg-test-{}", uuid::Uuid::new_v4())));
        fs::create_dir(&scratch.0).unwrap();
        let zip_path = scratch.0.join("test.zip");
        let mut zip = zip::ZipWriter::new(File::create(&zip_path).unwrap());
        for (name, bytes) in [
            (format!("{ARCHIVE_ROOT}/bin/{EXE}"), b"abc".as_slice()),
            (format!("{ARCHIVE_ROOT}/{license_name}"), b"test license".as_slice()),
            (format!("{ARCHIVE_ROOT}/bin/ffprobe.exe"), b"not extracted".as_slice()),
            ("../unexpected.exe".to_owned(), b"not extracted".as_slice()),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        let ready = scratch.0.join("ready");
        assert_eq!(unpack(&zip_path, &ready).unwrap(), 3);
        assert_eq!(cached(&ready).unwrap(), 3);
        assert!(!ready.join("ffprobe.exe").exists());
        assert!(!scratch.0.join("unexpected.exe").exists());
        assert_eq!(fs::read(ready.join("LICENSE.txt")).unwrap(), b"test license");
    }
}
