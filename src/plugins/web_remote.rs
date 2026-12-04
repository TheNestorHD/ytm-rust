//! Opt-in browser remote. The token is carried in a URL fragment for pairing
//! and an Authorization header for API calls. No CORS, arbitrary paths, account
//! credentials, queue browsing, or automatic firewall changes.
mod library;
mod auth;
use auth::{Auth, DeviceInfo, PairError};
use super::{Manifest, Snapshot, TrackInfo, host::PluginPrefs};
use crate::model::Track;
use crossbeam_channel::{Receiver, Sender, bounded};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("../../assets/remote/control.html");
const MAX_HEADER: usize = 8192;
const MAX_BODY: usize = 4096;
const MAX_RESPONSE: usize = 256 * 1024;
const MAX_LIBRARY_RESPONSE: usize = 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_millis(400);
const COMMAND_TTL: Duration = Duration::from_secs(3);
const MAX_COMMANDS: usize = 32;

pub(super) struct Config {
    ip: Ipv4Addr,
    port: u16,
    lan: bool,
}

impl Config {
    pub(super) fn from_prefs(manifest: &Manifest, prefs: &PluginPrefs) -> anyhow::Result<Self> {
        let get = |key: &str| manifest.settings.iter().find(|s| s.key == key).map(|s| prefs.value(s)).unwrap_or_default();
        let lan = get("access") == "lan";
        let port = get("port").parse::<u16>().ok().filter(|p| (26550..=26554).contains(p)).unwrap_or(26550);
        let ip = if lan {
            let typed = get("ipv4");
            if typed.trim().is_empty() {
                // UDP connect chooses a local interface; no datagram is sent.
                let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
                socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
                match socket.local_addr()?.ip() {
                    std::net::IpAddr::V4(ip) => ip,
                    _ => anyhow::bail!("No IPv4 route; enter your private LAN IPv4 address"),
                }
            } else { typed.trim().parse::<Ipv4Addr>()? }
        } else { Ipv4Addr::LOCALHOST };
        anyhow::ensure!(!lan || ip.is_private(), "LAN mode requires a private IPv4 address (enter your Wi-Fi/Ethernet IPv4)");
        Ok(Self { ip, port, lan })
    }
}

#[derive(Clone)]
pub struct Pairing {
    pub url: String,
    pub address: String,
    pub lan: bool,
    pub size: i32,
    pub modules: Arc<Vec<bool>>,
    pub devices: Vec<DeviceInfo>,
}

#[derive(Clone, Serialize)]
pub struct PlayerState {
    pub snapshot: Snapshot,
    pub position_ms: u64,
    pub speed: f32,
    pub liked: bool,
    pub shuffle: bool,
    pub repeat: &'static str,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum Incoming {
    Toggle,
    Next,
    Previous,
    Volume { value: f32 },
    Seek { id: String, position_ms: u64 },
    Like { id: String },
    Shuffle,
    Repeat,
    Search { query: String },
    Select { ticket: u64, id: String, enqueue: bool },
    LibraryRefresh,
    LibraryCatalogPage { page: usize },
    LibraryOpen { id: String },
    LibraryBack,
    LibraryPage { ticket: u64, forward: bool },
    LibrarySelect { ticket: u64, index: usize, id: String, enqueue: bool },
    LibraryAll { ticket: u64, enqueue: bool, shuffle: bool },
}

#[derive(Debug)]
pub enum Command {
    Toggle,
    Next,
    Previous,
    Volume(f32),
    Seek { id: String, position_ms: u64 },
    Like { id: String },
    Shuffle,
    Repeat,
    Search { query: String },
    Select { ticket: u64, id: String, enqueue: bool },
    LibraryRefresh,
    LibraryCatalogPage { page: usize },
    LibraryOpen { id: String },
    LibraryBack,
    LibraryPage { ticket: u64, forward: bool },
    LibrarySelect { ticket: u64, index: usize, id: String, enqueue: bool },
    LibraryAll { ticket: u64, enqueue: bool, shuffle: bool },
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn command(body: &[u8]) -> Option<Command> {
    // Unit variants of internally tagged enums may ignore unknown fields.
    // Require the exact command shape before deserializing it.
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let object = value.as_object()?;
    let keys: &[&str] = match object.get("cmd")?.as_str()? {
        "toggle" | "next" | "previous" | "shuffle" | "repeat" => &["cmd"],
        "volume" => &["cmd", "value"],
        "seek" => &["cmd", "id", "position_ms"],
        "like" => &["cmd", "id"],
        "search" => &["cmd", "query"],
        "select" => &["cmd", "ticket", "id", "enqueue"],
        "library_refresh" | "library_back" => &["cmd"],
        "library_catalog_page" => &["cmd", "page"],
        "library_open" => &["cmd", "id"],
        "library_page" => &["cmd", "ticket", "forward"],
        "library_select" => &["cmd", "ticket", "index", "id", "enqueue"],
        "library_all" => &["cmd", "ticket", "enqueue", "shuffle"],
        _ => return None,
    };
    if object.len() != keys.len() || !keys.iter().all(|key| object.contains_key(*key)) { return None; }
    let incoming: Incoming = serde_json::from_value(value).ok()?;
    Some(match incoming {
        Incoming::Toggle => Command::Toggle,
        Incoming::Next => Command::Next,
        Incoming::Previous => Command::Previous,
        Incoming::Volume { value } if value.is_finite() && (0.0..=1.0).contains(&value) => Command::Volume(value),
        Incoming::Seek { id, position_ms } if valid_id(&id) => Command::Seek { id, position_ms },
        Incoming::Like { id } if valid_id(&id) => Command::Like { id },
        Incoming::Shuffle => Command::Shuffle,
        Incoming::Repeat => Command::Repeat,
        Incoming::Search { query } if !query.trim().is_empty() && query.len() <= 512 && !query.chars().any(char::is_control) => Command::Search { query: query.trim().to_owned() },
        Incoming::Select { ticket, id, enqueue } if ticket > 0 && valid_id(&id) => Command::Select { ticket, id, enqueue },
        Incoming::LibraryRefresh => Command::LibraryRefresh,
        Incoming::LibraryCatalogPage { page } if page < 10000 => Command::LibraryCatalogPage { page },
        Incoming::LibraryOpen { id } if valid_id(&id) => Command::LibraryOpen { id },
        Incoming::LibraryBack => Command::LibraryBack,
        Incoming::LibraryPage { ticket, forward } if ticket > 0 => Command::LibraryPage { ticket, forward },
        Incoming::LibrarySelect { ticket, index, id, enqueue } if ticket > 0 && index < 1000 && valid_id(&id) => Command::LibrarySelect { ticket, index, id, enqueue },
        Incoming::LibraryAll { ticket, enqueue, shuffle } if ticket > 0 => Command::LibraryAll { ticket, enqueue, shuffle },
        _ => return None,
    })
}

#[derive(Default)]
struct SearchState {
    ticket: u64,
    query: String,
    busy: bool,
    error: Option<String>,
    tracks: Vec<Track>,
    last: Option<Instant>,
}

#[derive(Serialize)]
struct SearchView<'a> {
    ticket: u64,
    query: &'a str,
    busy: bool,
    error: Option<&'a str>,
    tracks: Vec<TrackInfo>,
}

struct State {
    player: Option<PlayerState>,
    search: SearchState,
    library: library::Library,
    epoch: Option<u64>,
}

struct Shared {
    state: Mutex<State>,
    tx: Sender<(Instant, String, Command, Sender<&'static str>)>,
    auth: Mutex<Auth>,
    stop: Arc<AtomicBool>,
    owner_stop: Arc<AtomicBool>,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.owner_stop.load(Ordering::Relaxed)
    }

    fn json(&self) -> Option<String> {
        let state = self.state.lock().ok()?;
        let search = &state.search;
        let view = SearchView {
            ticket: search.ticket, query: &search.query, busy: search.busy, error: search.error.as_deref(),
            tracks: search.tracks.iter().map(TrackInfo::from_track).collect(),
        };
        let json = serde_json::to_string(&serde_json::json!({"player": &state.player, "search": view})).ok()?;
        (json.len() <= MAX_RESPONSE).then_some(json)
    }

    fn library_json(&self) -> Option<String> {
        let state = self.state.lock().ok()?;
        let json = serde_json::to_string(&state.library.view()).ok()?;
        (json.len() <= MAX_LIBRARY_RESPONSE).then_some(json)
    }
}

#[derive(Clone)]
pub struct Handle {
    shared: Arc<Shared>,
    rx: Receiver<(Instant, String, Command, Sender<&'static str>)>,
}

impl Handle {
    pub fn pairing(&self) -> Option<Pairing> {
        if self.shared.stopped() { return None; }
        self.shared.auth.try_lock().ok()?.view().ok()
    }

    pub fn renew_pairing(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.shared.stopped(), "remote is stopped");
        self.shared.auth.lock().map_err(|_| anyhow::anyhow!("pairing unavailable"))?.rotate()
    }

    pub fn revoke(&self, device: Option<&str>) -> anyhow::Result<()> {
        anyhow::ensure!(!self.shared.stopped(), "remote is stopped");
        self.shared.auth.lock().map_err(|_| anyhow::anyhow!("pairing unavailable"))?.revoke(device)
    }

    pub fn drain(&self) -> Vec<(Command, Sender<&'static str>)> {
        if self.shared.stopped() { return vec![]; }
        self.rx.try_iter().take(8).filter_map(|(at, device, command, receipt)| {
            if at.elapsed() > COMMAND_TTL {
                let _ = receipt.try_send("expired"); return None;
            }
            // Pairing writes the authorization store to disk. Do not wait for
            // that I/O from the player/UI thread.
            match self.shared.auth.try_lock() {
                Ok(auth) if auth.has_device(&device) => {}
                Ok(_) => { let _ = receipt.try_send("revoked"); return None; }
                Err(_) => { let _ = receipt.try_send("busy"); return None; }
            }
            Some((command, receipt))
        }).collect()
    }

    pub fn publish(&self, player: PlayerState) {
        if self.shared.stopped() { return; }
        if let Ok(mut state) = self.shared.state.try_lock() { state.player = Some(player); }
    }

    /// Invalidate account-scoped selections, pages and outstanding tickets on account change.
    pub fn sync_account(&self, epoch: u64, logged_in: bool) {
        if let Ok(mut state) = self.shared.state.lock() {
            if state.epoch != Some(epoch) || state.library.available != logged_in {
                let ticket = state.search.ticket.wrapping_add(1).max(1);
                state.search = SearchState { ticket, ..Default::default() };
                state.library.reset(logged_in);
                state.epoch = Some(epoch);
            }
        }
    }

    pub fn begin_library(&self) -> Option<u64> {
        if self.shared.stopped() { return None; }
        self.shared.state.lock().ok()?.library.begin_catalog()
    }

    pub fn finish_library(&self, ticket: u64, result: Result<Vec<crate::model::Card>, String>) {
        if self.shared.stopped() { return; }
        if let Ok(mut state) = self.shared.state.lock() { state.library.finish_catalog(ticket, result); }
    }

    pub fn catalog_page(&self, page: usize) -> bool {
        if self.shared.stopped() { return false; }
        self.shared.state.lock().is_ok_and(|mut state| state.library.catalog_page(page))
    }

    pub fn library_back(&self) {
        if let Ok(mut state) = self.shared.state.lock() { state.library.back(); }
    }

    pub fn begin_playlist(&self, id: &str) -> Option<(u64, String, Option<String>)> {
        if self.shared.stopped() { return None; }
        self.shared.state.lock().ok()?.library.open(id)
    }

    pub fn begin_playlist_page(&self, ticket: u64, forward: bool) -> Option<(u64, String, Option<String>)> {
        if self.shared.stopped() { return None; }
        self.shared.state.lock().ok()?.library.page(ticket, forward)
    }

    pub fn finish_playlist(&self, ticket: u64, result: Result<(Option<String>, Vec<Track>, Option<String>), String>) {
        if self.shared.stopped() { return; }
        if let Ok(mut state) = self.shared.state.lock() { state.library.finish_page(ticket, result); }
    }

    pub fn playlist_track(&self, ticket: u64, index: usize, id: &str) -> Option<(Track, String)> {
        if self.shared.stopped() { return None; }
        self.shared.state.lock().ok()?.library.track(ticket, index, id)
    }

    pub fn playlist_id(&self, ticket: u64) -> Option<String> {
        if self.shared.stopped() { return None; }
        self.shared.state.lock().ok()?.library.playlist_id(ticket)
    }

    pub fn begin_search(&self, query: &str) -> Option<u64> {
        if self.shared.stopped() { return None; }
        let mut state = self.shared.state.try_lock().ok()?;
        let search = &mut state.search;
        if search.busy || search.last.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) { return None; }
        search.ticket = search.ticket.wrapping_add(1).max(1);
        search.query = query.to_owned();
        search.busy = true;
        search.error = None;
        search.tracks.clear();
        search.last = Some(Instant::now());
        Some(search.ticket)
    }

    pub fn finish_search(&self, ticket: u64, result: Result<Vec<Track>, String>) {
        if self.shared.stopped() { return; }
        if let Ok(mut state) = self.shared.state.lock() {
            let search = &mut state.search;
            if search.ticket != ticket { return; }
            search.busy = false;
            match result {
                Ok(tracks) => search.tracks = tracks.into_iter().filter(|t| valid_id(&t.id)).take(20).collect(),
                Err(error) => search.error = Some(error),
            }
        }
    }

    pub fn result_track(&self, ticket: u64, id: &str) -> Option<Track> {
        if self.shared.stopped() { return None; }
        let state = self.shared.state.try_lock().ok()?;
        let search = &state.search;
        if search.busy || search.ticket != ticket { return None; }
        search.tracks.iter().find(|t| t.id == id).cloned()
    }
}

pub(super) struct Bridge {
    stop: Arc<AtomicBool>,
    _thread: JoinHandle<()>,
}

impl Bridge {
    pub(super) fn start(config: Config, owner_stop: Arc<AtomicBool>, devices_path: PathBuf) -> anyhow::Result<(Self, Handle)> {
        let listener = TcpListener::bind((config.ip, config.port))
            .map_err(|e| anyhow::anyhow!("Remote Control: cannot bind {}:{}: {e}", config.ip, config.port))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?.to_string();
        let auth = Auth::new(devices_path, address.clone(), config.lan)?;
        let (tx, rx) = bounded(MAX_COMMANDS);
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared { state: Mutex::new(State { player: None, search: SearchState::default(), library: library::Library::default(), epoch: None }), tx, auth: Mutex::new(auth), stop: stop.clone(), owner_stop });
        let server = shared.clone();
        let thread = thread::Builder::new().name("web-remote-http".into()).spawn(move || {
            thread::scope(|scope| {
                let (work_tx, work_rx) = bounded::<TcpStream>(12);
                for _ in 0..3 {
                    let work_rx = work_rx.clone();
                    let (host, server) = (&address, &server);
                    scope.spawn(move || {
                        while !server.stopped() {
                            match work_rx.recv_timeout(Duration::from_millis(100)) {
                                Ok(mut stream) => { let _ = serve(&mut stream, host, server); }
                                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                            }
                        }
                    });
                }
                drop(work_rx);
                while !server.stopped() {
                    match listener.accept() {
                        Ok((stream, peer)) => {
                            if matches!(peer.ip(), std::net::IpAddr::V4(ip) if ip.is_private() || ip.is_loopback()) {
                                let _ = work_tx.try_send(stream);
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(15)),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                server.stop.store(true, Ordering::Relaxed);
                drop(work_tx);
            });
        })?;
        Ok((Self { stop, _thread: thread }, Handle { shared, rx }))
    }
}

impl Drop for Bridge {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route { Page, State, Library, Pair, Command }

#[derive(Debug, PartialEq, Eq)]
struct Request {
    route: Route,
    length: usize,
    bearer: Option<String>,
}

fn secret_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() { return false; }
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

fn parse_header(header: &str, host: &str) -> Option<Request> {
    let mut lines = header.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path, version) = (first.next()?, first.next()?, first.next()?);
    if first.next().is_some() || !matches!(version, "HTTP/1.1" | "HTTP/1.0") { return None; }
    let route = match (method, path) {
        ("GET", "/") => Route::Page,
        ("GET", "/api/state") => Route::State,
        ("GET", "/api/library") => Route::Library,
        ("POST", "/api/command") => Route::Command,
        ("POST", "/api/pair") => Route::Pair,
        _ => return None,
    };
    let (mut seen_host, mut origin, mut bearer, mut length, mut content_type) = (false, false, None, None, false);
    let expected_origin = format!("http://{host}");
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.is_empty() || name.bytes().any(|c| !c.is_ascii_alphanumeric() && c != b'-') { return None; }
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") {
            if seen_host || value != host { return None; }
            seen_host = true;
        } else if name.eq_ignore_ascii_case("origin") {
            if origin || value != expected_origin { return None; }
            origin = true;
        } else if name.eq_ignore_ascii_case("authorization") {
            if bearer.is_some() { return None; }
            let token = value.strip_prefix("Bearer ").filter(|v| auth::valid_token(v))?;
            bearer = Some(token.to_owned());
        } else if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() || !value.bytes().all(|c| c.is_ascii_digit()) { return None; }
            length = Some(value.parse::<usize>().ok()?);
        } else if name.eq_ignore_ascii_case("content-type") {
            if content_type || value != "application/json" { return None; }
            content_type = true;
        } else if name.eq_ignore_ascii_case("transfer-encoding") || name.eq_ignore_ascii_case("expect") {
            return None;
        } else if name.eq_ignore_ascii_case("sec-fetch-site") && value == "cross-site" {
            return None;
        }
    }
    if !seen_host { return None; }
    let length = length.unwrap_or(0);
    if matches!(route, Route::Command | Route::Pair) {
        if bearer.is_none() || !origin || !content_type || length == 0 || length > MAX_BODY { return None; }
    } else if length != 0 || (matches!(route, Route::State | Route::Library) && bearer.is_none()) { return None; }
    Some(Request { route, length, bearer })
}

fn serve(stream: &mut TcpStream, host: &str, shared: &Shared) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let start = Instant::now();
    let mut data = Vec::with_capacity(1024);
    let mut buf = [0u8; 1024];
    let end = loop {
        if shared.stopped() || start.elapsed() > Duration::from_secs(2) || data.len() > MAX_HEADER { return Ok(()); }
        let n = stream.read(&mut buf)?;
        if n == 0 { return Ok(()); }
        data.extend_from_slice(&buf[..n]);
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") { break end; }
    };
    if end > MAX_HEADER { return Ok(()); }
    let request = std::str::from_utf8(&data[..end]).ok().and_then(|header| parse_header(header, host));
    let Some(request) = request else { return respond(stream, "403 Forbidden", "application/json", r#"{"error":"unauthorized or invalid request"}"#); };
    // The QR secret is single-use and authorizes only pairing, never the player API.
    let device = if matches!(request.route, Route::State | Route::Library | Route::Command) {
        let device = request.bearer.as_deref().and_then(|token| shared.auth.lock().ok()?.authorize(token));
        let Some(device) = device else { return respond(stream, "403 Forbidden", "application/json", r#"{"error":"unauthorized"}"#); };
        Some(device)
    } else { None };
    let body = end + 4;
    while data.len() < body + request.length {
        if shared.stopped() || start.elapsed() > Duration::from_secs(2) { return Ok(()); }
        let n = stream.read(&mut buf)?;
        if n == 0 { return Ok(()); }
        data.extend_from_slice(&buf[..n]);
    }
    if shared.stopped() { return Ok(()); }
    match request.route {
        Route::Page => respond(stream, "200 OK", "text/html; charset=utf-8", PAGE),
        Route::State => match shared.json() {
            Some(json) => respond(stream, "200 OK", "application/json", &json),
            None => respond(stream, "503 Service Unavailable", "application/json", "{}"),
        },
        Route::Library => match shared.library_json() {
            Some(json) => respond(stream, "200 OK", "application/json", &json),
            None => respond(stream, "503 Service Unavailable", "application/json", "{}"),
        },
        Route::Pair => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct PairRequest { name: String }
            let Ok(pair) = serde_json::from_slice::<PairRequest>(&data[body..body+request.length]) else {
                return respond(stream, "400 Bad Request", "application/json", r#"{"error":"invalid device name"}"#);
            };
            let Some(code) = request.bearer.as_deref() else { return Ok(()); };
            let result = shared.auth.lock().map_err(|_| PairError::Unavailable).and_then(|mut auth| auth.pair(code, &pair.name));
            match result {
                Ok(token) => respond(stream, "200 OK", "application/json", &serde_json::json!({"token":token}).to_string()),
                Err(PairError::Invalid) => respond(stream, "403 Forbidden", "application/json", r#"{"error":"invalid or expired pairing code"}"#),
                Err(PairError::Full) => respond(stream, "409 Conflict", "application/json", r#"{"error":"device limit"}"#),
                Err(PairError::Unavailable) => respond(stream, "503 Service Unavailable", "application/json", r#"{"error":"could not save pairing"}"#),
            }
        }
        Route::Command => {
            let Some(cmd) = command(&data[body..body + request.length]) else { return respond(stream, "400 Bad Request", "application/json", r#"{"error":"invalid command"}"#); };
            let (receipt, result) = bounded(1);
            let Some(device) = device else { return Ok(()); };
            if shared.tx.try_send((Instant::now(), device, cmd, receipt)).is_err() {
                return respond(stream, "429 Too Many Requests", "application/json", r#"{"error":"busy"}"#);
            }
            // Receipt means the app handled the action, not merely that HTTP queued it.
            // Playback/seek may still be asynchronous; report requested rather than played.
            let outcome = result.recv_timeout(Duration::from_millis(1400)).unwrap_or("unconfirmed");
            let body = serde_json::json!({"outcome": outcome}).to_string();
            respond(stream, "200 OK", "application/json", &body)
        }
    }
}

fn respond(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src https: data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\r\n", body.len())?;
    stream.write_all(body.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    const HOST: &str = "192.168.1.20:26550";
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn header(method: &str, path: &str, extra: &str) -> String {
        format!("{method} {path} HTTP/1.1\r\nHost: {HOST}{extra}")
    }

    #[test]
    fn only_same_origin_authenticated_commands_are_accepted() {
        assert_eq!(parse_header(&header("GET", "/", ""), HOST).unwrap().route, Route::Page);
        assert!(parse_header(&header("GET", "/api/state", ""), HOST).is_none());
        assert!(parse_header(&header("GET", "/api/library", ""), HOST).is_none());
        let auth = format!("\r\nAuthorization: Bearer {TOKEN}");
        assert_eq!(parse_header(&header("GET", "/api/state", &auth), HOST).unwrap().route, Route::State);
        let post = format!("{auth}\r\nOrigin: http://{HOST}\r\nContent-Type: application/json\r\nContent-Length: 16");
        assert_eq!(parse_header(&header("POST", "/api/command", &post), HOST).unwrap().route, Route::Command);
        assert!(parse_header(&header("POST", "/api/command", &post.replace(&format!("http://{HOST}"), "https://other.example")), HOST).is_none());
        assert!(parse_header(&header("GET", "/api/state", &auth.replace(TOKEN, "wrong")), HOST).is_none());
        assert!(parse_header(&header("POST", "/api/pair", &post), HOST).is_some());
        assert!(parse_header(&header("POST", "/api/command", &auth), HOST).is_none());
        assert!(parse_header(&header("GET", "/api/state", &format!("{auth}\r\nTransfer-Encoding: chunked")), HOST).is_none());
        assert!(parse_header(&header("GET", "/../secret", &auth), HOST).is_none());
    }

    #[test]
    fn loopback_listener_and_session_revocation() {
        let owner = Arc::new(AtomicBool::new(false));
        let dir = std::env::temp_dir().join(format!("ytm-remote-test-{}", uuid::Uuid::new_v4()));
        let devices = dir.join("devices.json");
        let (bridge, handle) = Bridge::start(Config { ip: Ipv4Addr::LOCALHOST, port: 0, lan: false }, owner.clone(), devices.clone()).unwrap();
        let pairing = handle.pairing().unwrap();
        let address = pairing.address.clone();
        let code = pairing.url.split_once('#').unwrap().1;
        let request = |method: &str, path: &str, token: &str, body: &str| {
            let mut stream = TcpStream::connect(&address).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let headers = if method == "POST" {
                format!("Origin: http://{address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", body.len())
            } else { String::new() };
            write!(stream, "{method} {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\n{headers}\r\n{body}").unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        };
        assert!(request("GET", "/api/state", "wrong", "").starts_with("HTTP/1.1 403"));
        assert!(request("GET", "/api/state", code, "").starts_with("HTTP/1.1 403"));
        let paired = request("POST", "/api/pair", code, r#"{"name":"Test phone"}"#);
        assert!(paired.starts_with("HTTP/1.1 200"));
        let body: serde_json::Value = serde_json::from_str(paired.split_once("\r\n\r\n").unwrap().1).unwrap();
        let token = body["token"].as_str().unwrap();
        assert!(request("POST", "/api/pair", code, r#"{"name":"Again"}"#).starts_with("HTTP/1.1 403"));
        assert!(request("GET", "/api/state", token, "").starts_with("HTTP/1.1 200"));
        thread::scope(|scope| {
            let request = &request;
            let pending = scope.spawn(move || request("POST", "/api/command", token, r#"{"cmd":"toggle"}"#));
            let start = Instant::now();
            loop {
                if let Some((command, receipt)) = handle.drain().into_iter().next() {
                    assert!(matches!(command, Command::Toggle));
                    receipt.send("requested").unwrap();
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(1));
                thread::sleep(Duration::from_millis(10));
            }
            let response = pending.join().unwrap();
            assert!(response.starts_with("HTTP/1.1 200"));
            assert!(response.contains("requested"));
        });
        let ticket = handle.begin_search("example").unwrap();
        assert!(handle.begin_search("second").is_none());
        handle.finish_search(ticket, Ok(vec![Track { id: "song123".into(), title: "Example".into(), ..Default::default() }]));
        assert!(handle.result_track(ticket + 1, "song123").is_none());
        assert!(handle.result_track(ticket, "song123").is_some());
        let restored = Auth::new(devices.clone(), address.clone(), false).unwrap();
        assert!(restored.authorize(token).is_some());
        let id = handle.pairing().unwrap().devices[0].id.clone();
        handle.revoke(Some(&id)).unwrap();
        assert!(request("GET", "/api/state", token, "").starts_with("HTTP/1.1 403"));
        let restored = Auth::new(devices, address.clone(), false).unwrap();
        assert!(restored.authorize(token).is_none());
        owner.store(true, Ordering::Relaxed);
        assert!(handle.drain().is_empty());
        assert!(handle.result_track(ticket, "song123").is_none());
        drop(bridge);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn command_input_is_bounded_and_allowlisted() {
        assert!(matches!(command(br#"{"cmd":"toggle"}"#), Some(Command::Toggle)));
        assert!(matches!(command(br#"{"cmd":"search","query":"song"}"#), Some(Command::Search { .. })));
        assert!(matches!(command(br#"{"cmd":"library_open","id":"LM"}"#), Some(Command::LibraryOpen { .. })));
        assert!(command(br#"{"cmd":"library_open","id":"../bad"}"#).is_none());
        assert!(command(br#"{"cmd":"library_select","ticket":0,"index":0,"id":"song","enqueue":true}"#).is_none());
        assert!(command(br#"{"cmd":"volume","value":2}"#).is_none());
        assert!(command(br#"{"cmd":"seek","id":"../bad","position_ms":100}"#).is_none());
        assert!(command(br#"{"cmd":"shell","value":"test"}"#).is_none());
        assert!(command(br#"{"cmd":"toggle","extra":true}"#).is_none());
    }
}
