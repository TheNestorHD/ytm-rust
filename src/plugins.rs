//! Optional local Lua 5.4 plugins (API v1). No Lua state or plugin worker is created
//! until the listener explicitly enables a reviewed script. This is a restricted
//! in-process interpreter for trusted scripts, NOT a hostile-code security boundary.

mod host;
pub(crate) mod overlay;
mod web_remote;
pub mod streamerbot;
pub use web_remote::{Command as WebCommand, Handle as WebRemoteHandle, Pairing as WebPairing, PlayerState as WebPlayerState};
pub use host::{Setting, SettingKind};
pub use overlay::{LYRIC_ADVANCE_MIN_MS, LYRIC_ADVANCE_MAX_MS, LYRIC_ADVANCE_STEP_MS};

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU32, Ordering}};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use mlua::{ChunkMode, HookTriggers, Lua, LuaOptions, StdLib, Table, Value, VmState};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const API_VERSION: u32 = 1;
const API_REVISION: u32 = 5;
const MAX_PLUGINS: usize = 32;
const MAX_ACTIVE: usize = 8;
const MAX_SOURCE: usize = 128 * 1024;
const MAX_MANIFEST: usize = 16 * 1024;
const LUA_MEMORY: usize = 4 * 1024 * 1024;
const EVENT_CAPACITY: usize = 16;
const POLL_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    id: String,
    name: String,
    version: String,
    api_version: u32,
    #[serde(default)]
    description: String,
    #[serde(default)]
    permissions: Vec<String>,
    #[serde(default)]
    settings: Vec<Setting>,
}

impl Manifest {
    fn validate(&self, folder: &str) -> anyhow::Result<()> {
        anyhow::ensure!(self.id == folder && !self.id.is_empty() && self.id.len() <= 64
            && self.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')),
            "plugin id must match its folder and use lowercase ASCII letters, numbers, '.', '_' or '-'");
        anyhow::ensure!(!self.name.trim().is_empty() && self.name.len() <= 96, "invalid plugin name");
        anyhow::ensure!(!self.version.trim().is_empty() && self.version.len() <= 32, "invalid plugin version");
        anyhow::ensure!(self.description.len() <= 512, "plugin description too long");
        anyhow::ensure!(self.api_version == API_VERSION, "unsupported plugin API version");
        let allowed = ["playback_control", "storage", "obs_overlay", "web_remote", "streamerbot", "desktop_lyrics"];
        anyhow::ensure!(!self.has("desktop_lyrics") || self.id == "desktop-lyrics", "desktop_lyrics is reserved for the bundled desktop plugin");
        let mut seen = std::collections::HashSet::new();
        anyhow::ensure!(self.permissions.len() <= allowed.len() && self.permissions.iter().all(|p| allowed.contains(&p.as_str()) && seen.insert(p)),
            "unsupported or duplicate plugin permission");
        host::validate_settings(&self.settings)?;
        Ok(())
    }

    fn control(&self) -> bool {
        self.has("playback_control")
    }

    fn has(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }
}

fn read_limited(path: &Path, limit: usize) -> anyhow::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    anyhow::ensure!(meta.file_type().is_file() && meta.len() <= limit as u64,
        "expected a regular file no larger than {limit} bytes");
    let mut data = Vec::new();
    fs::File::open(path)?.take(limit as u64 + 1).read_to_end(&mut data)?;
    anyhow::ensure!(data.len() <= limit, "plugin file exceeds size limit");
    Ok(data)
}

struct Entry {
    manifest: Manifest,
    source: Arc<str>,
    fingerprint: String,
    worker: Option<Worker>,
}

impl Entry {
    fn load(path: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(fs::symlink_metadata(path)?.file_type().is_dir(), "expected a regular plugin directory");
        let folder = path.file_name().and_then(|s| s.to_str()).ok_or_else(|| anyhow::anyhow!("invalid folder name"))?;
        let manifest_bytes = read_limited(&path.join("manifest.json"), MAX_MANIFEST)?;
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)?;
        manifest.validate(folder)?;
        let source = String::from_utf8(read_limited(&path.join("main.lua"), MAX_SOURCE)?)?;
        anyhow::ensure!(!source.trim().is_empty(), "empty plugin source");
        let mut hash = Sha256::new();
        hash.update(&manifest_bytes);
        hash.update([0]);
        hash.update(source.as_bytes());
        let fingerprint = format!("{:x}", hash.finalize());
        Ok(Self { manifest, source: source.into(), fingerprint, worker: None })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrackInfo {
    id: String,
    title: String,
    artist: String,
    album: Option<String>,
    duration_ms: Option<u64>,
    cover_url: Option<String>,
}

impl TrackInfo {
    pub fn from_track(t: &crate::model::Track) -> Self {
        Self { id: t.id.clone(), title: t.title.clone(), artist: t.artist_line(), album: t.album.as_ref().map(|a| a.name.clone()), duration_ms: t.duration.map(|d| u64::from(d) * 1000), cover_url: crate::backend::art_url(t) }
    }

    fn table(&self, lua: &Lua) -> mlua::Result<Table> {
        let t = lua.create_table()?;
        t.raw_set("id", self.id.as_str())?;
        t.raw_set("title", self.title.as_str())?;
        t.raw_set("artist", self.artist.as_str())?;
        t.raw_set("album", self.album.as_deref())?;
        t.raw_set("duration_ms", self.duration_ms)?;
        t.raw_set("cover_url", self.cover_url.as_deref())?;
        Ok(t)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    pub track: Option<TrackInfo>,
    pub state: &'static str,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: f32,
}

impl Snapshot {
    fn table(&self, lua: &Lua) -> mlua::Result<Table> {
        let t = lua.create_table()?;
        t.raw_set("track", self.track.as_ref().map(|s| s.table(lua)).transpose()?)?;
        t.raw_set("state", self.state)?;
        t.raw_set("position_ms", self.position_ms)?;
        t.raw_set("duration_ms", self.duration_ms)?;
        t.raw_set("volume", self.volume)?;
        Ok(t)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Toggle,
    Next,
    Previous,
    Lyrics(crate::lyric_overlay::Command),
}

enum Event {
    Snapshot(Snapshot),
    Download(TrackInfo),
    Action,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Disabled,
    Starting,
    Running,
    Stopping,
    Failed,
}

#[derive(Clone, Default)]
struct Report {
    phase: Phase,
    last_log: String,
    error: String,
    history: VecDeque<String>,
    copies: BTreeMap<String, String>,
}

impl Report {
    fn note(&mut self, message: String) {
        if self.history.len() == 32 { self.history.pop_front(); }
        self.history.push_back(message.chars().take(512).collect());
    }
}

pub struct Row {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub control: bool,
    pub phase: Phase,
    pub can_start: bool,
    pub can_stop: bool,
    pub last_log: String,
    pub error: String,
    pub dropped: usize,
    pub permissions: Vec<String>,
    pub remembered: bool,
    pub settings: Vec<(Setting, String)>,
    pub lyric_advance_ms: Option<i32>,
    pub web_pairing: Option<WebPairing>,
    pub streamerbot_dir: Option<String>,
    pub streamerbot_requests: Option<streamerbot::RequestPrefs>,
    pub history: Vec<String>,
    pub copies: Vec<(String, String)>,
}

struct Worker {
    tx: Sender<Event>,
    stop: Arc<AtomicBool>,
    report: Arc<Mutex<Report>>,
    control: Arc<Mutex<Option<Control>>>,
    host: host::Shared,
    overlay: Option<overlay::Handle>,
    web_remote: Option<web_remote::Handle>,
    join: JoinHandle<()>,
    last: Option<Snapshot>,
    dropped: usize,
}

impl Worker {
    fn start(entry: &Entry, prefs: &host::PluginPrefs, plugins_dir: &Path) -> anyhow::Result<Self> {
        let (tx, rx) = bounded(EVENT_CAPACITY);
        let stop = Arc::new(AtomicBool::new(false));
        let report = Arc::new(Mutex::new(Report { phase: Phase::Starting, ..Default::default() }));
        let control = Arc::new(Mutex::new(None));
        let (st, rp, ctl) = (stop.clone(), report.clone(), control.clone());
        let source = entry.source.clone();
        let allowed = entry.manifest.control();
        let mut host = host::Shared::new(&entry.manifest, prefs);
        let (bridge, overlay) = if entry.manifest.has("obs_overlay") {
            let token = prefs.overlay_token.as_deref().ok_or_else(|| anyhow::anyhow!("missing overlay token"))?;
            let config = overlay::Config::from_prefs(&entry.manifest, prefs);
            let (bridge, handle) = overlay::Bridge::start(token, config, stop.clone())?;
            host.set_overlay(handle.base().to_owned());
            (Some(bridge), Some(handle))
        } else {
            (None, None)
        };
        let (web_bridge, web_remote) = if entry.manifest.has("web_remote") {
            let config = web_remote::Config::from_prefs(&entry.manifest, prefs)?;
            let devices = plugins_dir.parent().unwrap_or(plugins_dir).join("web-remote-devices").join(format!("{}.json", entry.manifest.id));
            let (bridge, handle) = web_remote::Bridge::start(config, stop.clone(), devices)?;
            (Some(bridge), Some(handle))
        } else { (None, None) };
        let services = host.clone();
        let join = thread::Builder::new().name(format!("lua-{}", entry.manifest.id)).spawn(move || {
            // Dropping the guard stops the listener even if Lua fails to load or panics.
            let _bridge = bridge;
            let _web_bridge = web_bridge;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&source, allowed, &rx, st.clone(), rp.clone(), ctl, services)
                    .map_err(|e| e.to_string().chars().take(1200).collect::<String>())
            }));
            let mut r = rp.lock().unwrap_or_else(|e| e.into_inner());
            match result {
                Ok(Ok(())) => r.phase = Phase::Disabled,
                Ok(Err(_)) if st.load(Ordering::Relaxed) => r.phase = Phase::Disabled,
                Ok(Err(e)) => { r.phase = Phase::Failed; r.error = e; }
                Err(_) => { r.phase = Phase::Failed; r.error = "Lua worker panicked".into(); }
            }
        })?;
        Ok(Self { tx, stop, report, control, host, overlay, web_remote, join, last: None, dropped: 0 })
    }

    fn alive(&self) -> bool {
        !self.join.is_finished()
    }

    fn accepting(&self) -> bool {
        self.alive() && !self.stop.load(Ordering::Relaxed)
    }

    fn send(&mut self, event: Event) -> bool {
        if !self.accepting() {
            return false;
        }
        match self.tx.try_send(event) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => { self.dropped = self.dropped.saturating_add(1); false }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    fn publish(&mut self, snap: &Snapshot) {
        if self.last.as_ref() != Some(snap) && self.send(Event::Snapshot(snap.clone())) {
            self.last = Some(snap.clone());
        }
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
        // Never wait for a Lua callback on the GUI thread.
    }
}

pub struct Manager {
    folder: PathBuf,
    scanned: bool,
    entries: Vec<Entry>,
    errors: Vec<String>,
    next_poll: Option<Instant>,
    downloads_seen: usize,
    prefs: BTreeMap<String, host::PluginPrefs>,
}

impl Manager {
    pub fn new(data: &Path, saved: &str) -> Self {
        let prefs: BTreeMap<String, host::PluginPrefs> = serde_json::from_str(saved).unwrap_or_default();
        let mut manager = Self { folder: data.join("plugins"), scanned: false, entries: Vec::new(), errors: Vec::new(), next_poll: None, downloads_seen: 0, prefs };
        if std::env::var_os("YTM_SMOKE").is_none() && manager.prefs.values().any(|p| p.approval.is_some()) {
            manager.refresh();
            let ids: Vec<_> = manager.entries.iter().filter(|e| manager.prefs.get(&e.manifest.id).and_then(|p| p.approval.as_deref()) == Some(e.fingerprint.as_str())).map(|e| e.manifest.id.clone()).collect();
            for id in ids {
                if let Err(e) = manager.enable(&id) { manager.errors.push(format!("{id}: {e}")); }
            }
        }
        manager
    }

    fn save_worker_state(&mut self) {
        for e in &self.entries {
            if let Some(w) = &e.worker {
                if let Some(values) = w.host.stored() {
                    self.prefs.entry(e.manifest.id.clone()).or_default().storage = values;
                }
                if w.report.try_lock().is_ok_and(|r| r.phase == Phase::Failed) {
                    self.prefs.entry(e.manifest.id.clone()).or_default().approval = None;
                }
            }
        }
    }

    pub fn prefs_json(&mut self) -> String {
        self.save_worker_state();
        serde_json::to_string(&self.prefs).unwrap_or_default()
    }

    pub fn remember(&mut self, id: &str, enabled: bool) {
        if let Some(entry) = self.entries.iter().find(|e| e.manifest.id == id) {
            let pref = self.prefs.entry(id.to_owned()).or_default();
            if enabled && entry.worker.as_ref().is_some_and(Worker::accepting) {
                pref.approval = Some(entry.fingerprint.clone());
            } else {
                pref.approval = None;
            }
        }
    }

    pub fn set_setting(&mut self, id: &str, key: &str, value: String) {
        if let Some(entry) = self.entries.iter().find(|e| e.manifest.id == id && !e.worker.as_ref().is_some_and(Worker::alive))
            && entry.manifest.settings.iter().any(|s| s.key == key && s.accepts(&value))
        {
            self.prefs.entry(id.to_owned()).or_default().settings.insert(key.to_owned(), value);
        }
    }

    /// Host-owned installation path, available for existing installed manifests.
    pub fn set_streamerbot_dir(&mut self, id: &str, directory: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(self.entries.iter().any(|e| e.manifest.id == id && e.manifest.has("streamerbot")), "Streamer.bot plugin not found");
        streamerbot::references(directory)?;
        self.prefs.entry(id.to_owned()).or_default().streamerbot_dir = Some(directory.to_string_lossy().into_owned());
        Ok(())
    }

    pub fn set_song_request_prefs(&mut self, id: &str, prefs: streamerbot::RequestPrefs) {
        if self.entries.iter().any(|e| e.manifest.id == id && e.manifest.has("streamerbot")) {
            self.prefs.entry(id.to_owned()).or_default().streamerbot_requests = Some(prefs.normalized());
        }
    }

    pub fn song_request_prefs(&self) -> Option<streamerbot::RequestPrefs> {
        let entry = self.entries.iter().find(|e| e.manifest.has("streamerbot")
            && e.worker.as_ref().is_some_and(Worker::accepting))?;
        Some(self.prefs.get(&entry.manifest.id).and_then(|p| p.streamerbot_requests).unwrap_or_default().normalized())
    }

    /// Host-managed live setting. Independent of Lua's startup-only settings and
    /// of the source fingerprint, so existing approved plugins keep their URLs.
    pub fn set_lyric_advance_ms(&mut self, id: &str, value: i32) {
        if !self.entries.iter().any(|e| e.manifest.id == id && e.manifest.has("obs_overlay")) {
            return;
        }
        self.prefs.entry(id.to_owned()).or_default().overlay_lyric_advance_ms =
            Some(overlay::normalize_lyric_advance(value));
        // Publish the newly selected timing on the next UI update.
        self.next_poll = None;
    }

    pub fn folder(&self) -> &Path { &self.folder }
    pub fn scanned(&self) -> bool { self.scanned }

    pub fn catalog(&self) -> Vec<(String, String)> {
        self.entries.iter().map(|e| (e.manifest.id.clone(), e.manifest.name.clone())).collect()
    }

    pub fn name(&self, id: &str) -> Option<&str> {
        self.entries.iter().find(|e| e.manifest.id == id).map(|e| e.manifest.name.as_str())
    }
    pub fn scan_errors(&self) -> &[String] { &self.errors }

    pub fn has_workers(&self) -> bool {
        self.entries.iter().any(|e| e.worker.as_ref().is_some_and(Worker::alive))
    }

    pub fn web_remote_handles(&self) -> Vec<WebRemoteHandle> {
        self.entries.iter().filter_map(|e| e.worker.as_ref())
            .filter(|w| w.accepting()).filter_map(|w| w.web_remote.clone()).collect()
    }

    fn active_web_remote(&self, id: &str) -> anyhow::Result<&WebRemoteHandle> {
        self.entries.iter().find(|e| e.manifest.id == id)
            .and_then(|e| e.worker.as_ref()).filter(|w| w.accepting())
            .and_then(|w| w.web_remote.as_ref()).ok_or_else(|| anyhow::anyhow!("remote is not active"))
    }

    pub fn renew_web_pairing(&self, id: &str) -> anyhow::Result<()> {
        self.active_web_remote(id)?.renew_pairing()
    }

    pub fn revoke_web_device(&self, id: &str, device: Option<&str>) -> anyhow::Result<()> {
        self.active_web_remote(id)?.revoke(device)
    }

    /// A Streamer.bot plugin holds the very same native Stream Deck listener
    /// active. The Connections toggle and this capability are independent users.
    pub fn needs_streamerbot(&self) -> bool {
        self.entries.iter().any(|e| e.manifest.has("streamerbot")
            && e.worker.as_ref().is_some_and(Worker::accepting))
    }

    /// The native surface is host-owned; the reviewed plugin's worker gates its lifetime.
    pub fn needs_desktop_lyrics(&self) -> bool {
        self.entries.iter().any(|e| e.manifest.id == "desktop-lyrics"
            && e.manifest.has("desktop_lyrics") && e.worker.as_ref().is_some_and(Worker::accepting))
    }

    pub fn needs_overlay(&self) -> bool {
        self.entries.iter().any(|e| e.worker.as_ref().is_some_and(|w| w.accepting() && w.overlay.is_some()))
    }

    pub fn publish_overlay(&self, snap: &Snapshot, position_ms: u64, speed: f32, lyrics: Option<(&str, &crate::lyrics::Lyrics, i32, Option<&[Option<String>]>)>, styles: &[Option<crate::lyric_overlay::Style>; crate::lyric_overlay::PROFILES]) {
        for entry in &self.entries {
            let Some(w) = entry.worker.as_ref().filter(|w| w.accepting()) else { continue; };
            let Some(bridge) = &w.overlay else { continue; };
            let advance = overlay::lyric_advance_ms(self.prefs.get(&entry.manifest.id));
            // Pick the timed lines using the compensated clock, not the native clock.
            // Each plugin keeps its own preference; no window is shared across offsets.
            let lyric = lyrics.map(|(id, lyrics, clock_ms, roman)| overlay::LyricLine::from_lyrics(id, lyrics, clock_ms, advance, roman));
            let profiles = std::array::from_fn(|n| styles[n].as_ref().map(|style| overlay::StyledFrame {
                style,
                lyric: lyrics.map(|(id, lyrics, clock_ms, roman)| overlay::LyricLine::from_profile(id, lyrics, clock_ms, style.offset_ms, roman)),
            }));
            bridge.publish(snap, position_ms, speed, lyric.as_ref(), &profiles);
        }
    }

    /// Fragments select a local browser profile without adding HTTP endpoints.
    pub fn lyrics_url(&self, plugin_id: &str, profile: usize) -> Option<String> {
        if profile >= crate::lyric_overlay::PROFILES { return None; }
        self.entries.iter().filter(|e| e.manifest.id == plugin_id).filter_map(|e| e.worker.as_ref()).filter(|w| w.accepting()).find_map(|w| w.overlay.as_ref()).map(|h| {
            if profile == 0 { format!("{}/lyrics", h.base()) } else { format!("{}/lyrics#profile={profile}", h.base()) }
        })
    }

    pub fn open_folder(&self) -> anyhow::Result<()> {
        fs::create_dir_all(&self.folder)?;
        crate::downloads::open_dir(&self.folder);
        Ok(())
    }

    pub fn refresh(&mut self) {
        if self.has_workers() {
            return;
        }
        self.save_worker_state();
        self.scanned = true;
        self.entries.clear();
        self.errors.clear();
        if let Err(e) = self.scan() {
            self.errors.push(format!("Plugins: {e}"));
        }
    }

    fn scan(&mut self) -> anyhow::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let mut dirs: Vec<_> = fs::read_dir(&self.folder)?.take(MAX_PLUGINS + 1).collect::<Result<Vec<_>, _>>()?;
        if dirs.len() > MAX_PLUGINS {
            self.errors.push(format!("Only the first {MAX_PLUGINS} entries are scanned."));
            dirs.truncate(MAX_PLUGINS);
        }
        dirs.sort_by_key(|d| d.file_name());
        for dir in dirs {
            if !dir.file_type()?.is_dir() {
                continue;
            }
            match Entry::load(&dir.path()) {
                Ok(entry) => self.entries.push(entry),
                Err(e) => self.errors.push(format!("{}: {e}", dir.file_name().to_string_lossy())),
            }
        }
        Ok(())
    }

    pub fn install_streamerbot(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.has_workers(), "stop all plugins first");
        fs::create_dir_all(&self.folder)?;
        let dir = self.folder.join("streamerbot");
        fs::create_dir(&dir).map_err(|e| anyhow::anyhow!("Streamer.bot folder: {e} (existing files were not overwritten)"))?;
        let saved = (|| -> std::io::Result<()> {
            fs::write(dir.join("manifest.json"), include_str!("../examples/plugins/streamerbot/manifest.json"))?;
            fs::write(dir.join("main.lua"), include_str!("../examples/plugins/streamerbot/main.lua"))?;
            Ok(())
        })();
        if let Err(e) = saved {
            let _ = fs::remove_dir_all(&dir);
            return Err(e.into());
        }
        self.refresh();
        Ok(())
    }

    pub fn install_web_remote(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.has_workers(), "stop all plugins first");
        fs::create_dir_all(&self.folder)?;
        let dir = self.folder.join("remote-control");
        fs::create_dir(&dir).map_err(|e| anyhow::anyhow!("Remote Control folder: {e} (existing files were not overwritten)"))?;
        let saved = (|| -> std::io::Result<()> {
            fs::write(dir.join("manifest.json"), include_str!("../examples/plugins/remote-control/manifest.json"))?;
            fs::write(dir.join("main.lua"), include_str!("../examples/plugins/remote-control/main.lua"))?;
            Ok(())
        })();
        if let Err(e) = saved {
            let _ = fs::remove_dir_all(&dir);
            return Err(e.into());
        }
        self.refresh();
        Ok(())
    }

    pub fn install_desktop_lyrics(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(cfg!(windows), "Desktop Lyrics is supported on Windows");
        anyhow::ensure!(self.entries.len() < MAX_PLUGINS, "too many plugins");
        fs::create_dir_all(&self.folder)?;
        let dir = self.folder.join("desktop-lyrics");
        fs::create_dir(&dir).map_err(|e| anyhow::anyhow!("Desktop Lyrics folder: {e} (existing files were not overwritten)"))?;
        let saved = (|| -> anyhow::Result<Entry> {
            fs::write(dir.join("manifest.json"), include_str!("../examples/plugins/desktop-lyrics/manifest.json"))?;
            fs::write(dir.join("main.lua"), include_str!("../examples/plugins/desktop-lyrics/main.lua"))?;
            Entry::load(&dir)
        })();
        match saved {
            Ok(entry) => {
                // Install just this reviewed entry; don't stop existing workers or rescan their files.
                self.entries.push(entry);
                self.entries.sort_by(|a,b| a.manifest.id.cmp(&b.manifest.id));
                Ok(())
            }
            Err(e) => { let _ = fs::remove_dir_all(&dir); Err(e) }
        }
    }

    pub fn install_obs_overlays(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.has_workers(), "stop all plugins first");
        fs::create_dir_all(&self.folder)?;
        let dir = self.folder.join("obs-overlays");
        fs::create_dir(&dir).map_err(|e| anyhow::anyhow!("OBS Overlays folder: {e} (existing files were not overwritten)"))?;
        let saved = (|| -> std::io::Result<()> {
            fs::write(dir.join("manifest.json"), include_str!("../examples/plugins/obs-overlays/manifest.json"))?;
            fs::write(dir.join("main.lua"), include_str!("../examples/plugins/obs-overlays/main.lua"))?;
            Ok(())
        })();
        if let Err(e) = saved {
            let _ = fs::remove_dir_all(&dir);
            return Err(e.into());
        }
        self.refresh();
        Ok(())
    }

    pub fn install_example(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.has_workers(), "stop all plugins first");
        fs::create_dir_all(&self.folder)?;
        let dir = self.folder.join("now-playing-example");
        fs::create_dir(&dir).map_err(|e| anyhow::anyhow!("example folder: {e} (existing files were not overwritten)"))?;
        let saved = (|| -> std::io::Result<()> {
            fs::write(dir.join("manifest.json"), include_str!("../examples/plugins/now-playing-example/manifest.json"))?;
            fs::write(dir.join("main.lua"), include_str!("../examples/plugins/now-playing-example/main.lua"))?;
            Ok(())
        })();
        if let Err(e) = saved {
            let _ = fs::remove_dir_all(&dir);
            return Err(e.into());
        }
        self.refresh();
        Ok(())
    }

    pub fn rows(&self) -> Vec<Row> {
        self.entries.iter().map(|e| {
            let w = e.worker.as_ref();
            let alive = w.is_some_and(Worker::alive);
            let accepting = w.is_some_and(Worker::accepting);
            let report = w.and_then(|w| w.report.try_lock().ok().map(|r| r.clone())).unwrap_or_default();
            let phase = if alive && !accepting { Phase::Stopping } else if alive && report.phase == Phase::Disabled { Phase::Starting } else { report.phase };
            Row {
                id: e.manifest.id.clone(),
                name: e.manifest.name.clone(),
                version: e.manifest.version.clone(),
                description: e.manifest.description.clone(),
                control: e.manifest.control(),
                phase,
                can_start: !alive,
                can_stop: accepting,
                last_log: report.last_log,
                error: report.error,
                dropped: w.map_or(0, |w| w.dropped),
                permissions: e.manifest.permissions.clone(),
                remembered: self.prefs.get(&e.manifest.id).and_then(|p| p.approval.as_deref()) == Some(e.fingerprint.as_str()),
                settings: e.manifest.settings.iter().map(|s| (s.clone(), self.prefs.get(&e.manifest.id).map_or_else(|| s.default.clone(), |p| p.value(s)))).collect(),
                lyric_advance_ms: e.manifest.has("obs_overlay").then(|| overlay::lyric_advance_ms(self.prefs.get(&e.manifest.id))),
                web_pairing: w.filter(|w| w.accepting()).and_then(|w| w.web_remote.as_ref()).and_then(|r| r.pairing()),
                streamerbot_dir: self.prefs.get(&e.manifest.id).and_then(|p| p.streamerbot_dir.clone()),
                streamerbot_requests: e.manifest.has("streamerbot").then(|| self.prefs.get(&e.manifest.id).and_then(|p| p.streamerbot_requests).unwrap_or_default().normalized()),
                history: report.history.into_iter().collect(),
                copies: report.copies.into_iter().collect(),
            }
        }).collect()
    }

    pub fn enable(&mut self, id: &str) -> anyhow::Result<()> {
        self.save_worker_state();
        let active = self.entries.iter().filter(|e| e.worker.as_ref().is_some_and(Worker::alive)).count();
        anyhow::ensure!(active < MAX_ACTIVE, "at most {MAX_ACTIVE} plugins can be enabled at once");
        let entry = self.entries.iter_mut().find(|e| e.manifest.id == id).ok_or_else(|| anyhow::anyhow!("plugin not found"))?;
        anyhow::ensure!(!entry.worker.as_ref().is_some_and(Worker::alive), "plugin is already running or stopping");
        let prefs = self.prefs.entry(id.to_owned()).or_default();
        if prefs.approval.as_deref().is_some_and(|a| a != entry.fingerprint.as_str()) { prefs.approval = None; }
        if entry.manifest.has("obs_overlay") && !prefs.overlay_token.as_deref().is_some_and(overlay::valid_token) {
            prefs.overlay_token = Some(uuid::Uuid::new_v4().simple().to_string());
        }
        entry.worker = Some(Worker::start(entry, prefs, &self.folder)?);
        if active == 0 {
            self.downloads_seen = crate::downloads::saves();
            self.next_poll = None;
        }
        Ok(())
    }

    pub fn disable(&mut self, id: &str) {
        self.remember(id, false);
        if let Some(w) = self.entries.iter().find(|e| e.manifest.id == id).and_then(|e| e.worker.as_ref()) {
            w.stop();
        }
    }

    pub fn action(&mut self, id: &str) -> anyhow::Result<()> {
        let w = self.entries.iter_mut().find(|e| e.manifest.id == id).and_then(|e| e.worker.as_mut()).ok_or_else(|| anyhow::anyhow!("plugin not running"))?;
        anyhow::ensure!(w.send(Event::Action), "plugin is busy or stopped");
        Ok(())
    }

    pub fn poll_due(&mut self) -> bool {
        let now = Instant::now();
        if self.next_poll.is_some_and(|t| now < t) {
            return false;
        }
        self.next_poll = Some(now + POLL_INTERVAL);
        true
    }

    pub fn take_controls(&self) -> Vec<Control> {
        self.entries.iter().filter_map(|e| {
            let w = e.worker.as_ref().filter(|w| w.accepting())?;
            w.control.try_lock().ok()?.take()
        }).collect()
    }

    pub fn publish(&mut self, snap: Snapshot) {
        let (seen, mut tracks) = crate::downloads::saved_since(self.downloads_seen);
        self.downloads_seen = seen;
        // The download index returns the most recent saves first. Keep a bounded,
        // best-effort event stream; plugins may never block the downloader.
        tracks.truncate(64);
        tracks.reverse();
        for w in self.entries.iter_mut().filter_map(|e| e.worker.as_mut()).filter(|w| w.accepting()) {
            w.publish(&snap);
            for track in &tracks {
                let _ = w.send(Event::Download(TrackInfo::from_track(track)));
            }
        }
    }
}

struct Vm {
    lua: Lua,
    stop: Arc<AtomicBool>,
    manual: Arc<AtomicBool>,
    requested: Arc<Mutex<Option<Control>>>,
}

impl Vm {
    #[cfg(test)]
    fn new(allowed: bool, stop: Arc<AtomicBool>, report: Arc<Mutex<Report>>) -> mlua::Result<Self> {
        Self::with_host(allowed, stop, report, host::Shared::test())
    }

    fn with_host(allowed: bool, stop: Arc<AtomicBool>, report: Arc<Mutex<Report>>, services: host::Shared) -> mlua::Result<Self> {
        let lua = Lua::new_with(StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8, LuaOptions::default())?;
        lua.set_memory_limit(LUA_MEMORY)?;
        let globals = lua.globals();
        // No escape to the host, bytecode loaders, new Lua threads, error-catching
        // loops, custom finalizers or unmanaged I/O. This is defense in depth, not
        // a security sandbox for untrusted third-party code.
        for name in ["io", "os", "debug", "package", "require", "load", "loadfile", "dofile",
            "coroutine", "collectgarbage", "pcall", "xpcall", "setmetatable", "getmetatable", "print", "warn"] {
            globals.raw_set(name, Value::Nil)?;
        }
        let strings: Table = globals.raw_get("string")?;
        // Pattern matching runs in C and cannot be reliably interrupted by VM hooks.
        for name in ["dump", "find", "match", "gmatch", "gsub"] {
            strings.raw_set(name, Value::Nil)?;
        }
        let host = lua.create_table()?;
        host.raw_set("api_version", API_VERSION)?;
        host.raw_set("api_revision", API_REVISION)?;
        services.register(&lua, &host, report.clone())?;
        host.raw_set("log", lua.create_function(move |_, message: String| {
            let mut r = report.lock().unwrap_or_else(|e| e.into_inner());
            r.last_log = message.chars().take(512).collect();
            r.note(format!("log: {message}"));
            Ok(())
        })?)?;
        let manual = Arc::new(AtomicBool::new(false));
        let requested = Arc::new(Mutex::new(None));
        let (m, rq) = (manual.clone(), requested.clone());
        host.raw_set("command", lua.create_function(move |_, command: String| {
            if !allowed || !m.load(Ordering::Relaxed) {
                return Err(mlua::Error::RuntimeError("playback_control is allowed only in a user-triggered on_action".into()));
            }
            let cmd = match command.as_str() {
                "toggle" => Control::Toggle,
                "next" => Control::Next,
                "previous" => Control::Previous,
                other => {
                    let (name, value) = if let Some((name, value)) = other.split_once(':') {
                        let n = value.parse::<u64>().map_err(|_| mlua::Error::RuntimeError("invalid lyric command argument".into()))?;
                        (name, Some(n))
                    } else { (other, None) };
                    Control::Lyrics(crate::lyric_overlay::Command::parse(name, value)
                        .ok_or_else(|| mlua::Error::RuntimeError("unsupported playback command".into()))?)
                }

            };
            let mut slot = rq.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_some() {
                return Err(mlua::Error::RuntimeError("only one playback command is allowed per action".into()));
            }
            *slot = Some(cmd);
            Ok(true)
        })?)?;
        globals.raw_set("ytm", host)?;
        Ok(Self { lua, stop, manual, requested })
    }

    fn budget(&self, stopping: bool) -> mlua::Result<()> {
        let start = Instant::now();
        let stop = self.stop.clone();
        let steps = AtomicU32::new(0);
        self.lua.set_hook(HookTriggers::new().every_nth_instruction(1000), move |_, _| {
            if (!stopping && stop.load(Ordering::Relaxed))
                || steps.fetch_add(1, Ordering::Relaxed) >= 100
                || start.elapsed() > Duration::from_millis(25)
            {
                return Err(mlua::Error::RuntimeError("Lua instruction/time budget exceeded or plugin stopped".into()));
            }
            Ok(VmState::Continue)
        })
    }

    fn load(&self, source: &str) -> mlua::Result<()> {
        self.budget(false)?;
        self.lua.load(source).set_name("plugin/main.lua").set_mode(ChunkMode::Text).exec()
    }

    fn call(&self, name: &str, args: impl mlua::IntoLuaMulti, stopping: bool) -> mlua::Result<()> {
        self.budget(stopping)?;
        match self.lua.globals().raw_get::<Value>(name)? {
            Value::Nil => Ok(()),
            Value::Function(f) => f.call::<()>(args),
            _ => Err(mlua::Error::RuntimeError(format!("{name} must be a function"))),
        }
    }

    fn emit(&self, name: &str, data: impl Serialize) -> mlua::Result<()> {
        if matches!(self.lua.globals().raw_get::<Value>("on_event")?, Value::Nil) { return Ok(()); }
        let json = serde_json::to_string(&serde_json::json!({"event": name, "data": data})).map_err(mlua::Error::external)?;
        if json.len() > 64 * 1024 { return Err(mlua::Error::RuntimeError("event payload too large".into())); }
        self.call("on_event", (name, json), false)
    }

    fn action(&self, snap: Option<&Snapshot>) -> mlua::Result<Option<Control>> {
        let data = snap.map(|s| s.table(&self.lua)).transpose()?;
        self.manual.store(true, Ordering::Relaxed);
        let result = self.call("on_action", data, false);
        self.manual.store(false, Ordering::Relaxed);
        let command = self.requested.lock().unwrap_or_else(|e| e.into_inner()).take();
        result?;
        Ok(command)
    }
}

fn run(source: &str, allowed: bool, rx: &Receiver<Event>, stop: Arc<AtomicBool>, report: Arc<Mutex<Report>>, control: Arc<Mutex<Option<Control>>>, services: host::Shared) -> mlua::Result<()> {
    let vm = Vm::with_host(allowed, stop.clone(), report.clone(), services)?;
    let note = |event: &str| report.lock().unwrap_or_else(|e| e.into_inner()).note(event.to_owned());
    vm.load(source)?;
    vm.call("on_load", (), false)?;
    note("plugin.loaded");
    report.lock().unwrap_or_else(|e| e.into_inner()).phase = Phase::Running;
    let mut previous: Option<Snapshot> = None;
    while !stop.load(Ordering::Relaxed) {
        let event = match rx.recv_timeout(POLL_INTERVAL) {
            Ok(e) => e,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        };
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match event {
            Event::Snapshot(snap) => {
                if previous.as_ref().is_none_or(|p| p.track != snap.track) {
                    note("track.changed");
                    vm.call("on_track_changed", snap.track.as_ref().map(|t| t.table(&vm.lua)).transpose()?, false)?;
                    vm.emit("track.changed", &snap.track)?;
                }
                if previous.as_ref().is_none_or(|p| p.state != snap.state) {
                    note("playback.state_changed");
                    vm.call("on_playback_state_changed", (snap.state, snap.table(&vm.lua)?), false)?;
                    vm.emit("playback.state_changed", &snap)?;
                }
                vm.call("on_tick", snap.table(&vm.lua)?, false)?;
                vm.emit("player.snapshot", &snap)?;
                previous = Some(snap);
            }
            Event::Download(track) => {
                note("download.finished");
                vm.call("on_download_finished", track.table(&vm.lua)?, false)?;
                vm.emit("download.finished", &track)?;
            }
            Event::Action => {
                note("plugin.action");
                if let Some(cmd) = vm.action(previous.as_ref())? {
                    let mut slot = control.lock().unwrap_or_else(|e| e.into_inner());
                    if slot.is_none() {
                        *slot = Some(cmd);
                    }
                }
            }
        }
    }
    vm.call("on_unload", (), true)?;
    note("plugin.unloaded");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vm(allowed: bool) -> Vm {
        Vm::new(allowed, Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Report::default()))).unwrap()
    }

    #[test]
    fn desktop_lyrics_capability_is_reserved_for_bundled_id() {
        let mut m: Manifest = serde_json::from_str(include_str!("../examples/plugins/desktop-lyrics/manifest.json")).unwrap();
        assert!(m.validate("desktop-lyrics").is_ok());
        m.id = "other".into();
        assert!(m.validate("other").is_err());
    }

    #[test]
    fn manifest_rejects_unknown_permissions_and_versions() {
        let mut m: Manifest = serde_json::from_str(include_str!("../examples/plugins/now-playing-example/manifest.json")).unwrap();
        assert!(m.validate("now-playing-example").is_ok());
        assert!(m.validate("../bad").is_err());
        m.permissions.push("filesystem".into());
        assert!(m.validate("now-playing-example").is_err());
        m.permissions.clear();
        m.api_version = 2;
        assert!(m.validate("now-playing-example").is_err());
    }

    #[test]
    fn no_host_libraries_or_dynamic_loading() {
        let v = vm(false);
        v.load("assert(os == nil and io == nil and debug == nil and require == nil and package == nil and load == nil and coroutine == nil and pcall == nil and string.dump == nil); assert(ytm.api_version == 1)").unwrap();
        assert!(v.lua.load(b"\x1bLua".as_slice()).set_mode(ChunkMode::Text).exec().is_err());
    }

    #[test]
    fn budgets_and_isolation() {
        let a = vm(false);
        let b = vm(false);
        a.load("private_value = 17").unwrap();
        b.load("assert(private_value == nil)").unwrap();
        assert!(a.load("while true do end").is_err());
        assert!(b.load("local s = string.rep('x', 8 * 1024 * 1024)").is_err());
    }

    #[test]
    fn manual_action_requires_permission_and_cannot_send_twice() {
        let a = vm(false);
        a.load("function on_action() ytm.command('next') end").unwrap();
        assert!(a.action(None).is_err());
        let b = vm(true);
        assert!(b.load("ytm.command('next')").is_err());
        b.load("function on_action() ytm.command('next') end").unwrap();
        assert_eq!(b.action(None).unwrap(), Some(Control::Next));
        b.load("function on_action() ytm.command('next'); ytm.command('next') end").unwrap();
        assert!(b.action(None).is_err());
        assert!(b.requested.lock().unwrap().is_none());
    }

    #[test]
    fn structured_event_preserves_callback_compatibility() {
        let v = vm(false);
        v.load("function on_event(kind, json) assert(kind == 'track.changed'); received = json end").unwrap();
        v.emit("track.changed", serde_json::json!({"title": "Song"})).unwrap();
        let received: String = v.lua.globals().raw_get("received").unwrap();
        let event: serde_json::Value = serde_json::from_str(&received).unwrap();
        assert_eq!(event, serde_json::json!({"event": "track.changed", "data": {"title": "Song"}}));
    }

    #[test]
    fn example_loads_and_reports_track() {
        let v = vm(false);
        v.load(include_str!("../examples/plugins/now-playing-example/main.lua")).unwrap();
        v.call("on_load", (), false).unwrap();
        let t = TrackInfo { id: "test".into(), title: "Song".into(), artist: "Artist".into(), album: None, duration_ms: None, cover_url: None };
        v.call("on_track_changed", t.table(&v.lua).unwrap(), false).unwrap();
        v.call("on_playback_state_changed", ("playing", Value::Nil), false).unwrap();
        v.action(None).unwrap();
        v.call("on_unload", (), true).unwrap();
    }
}
