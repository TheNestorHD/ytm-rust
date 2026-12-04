//! Opt-in, read-only loopback HTTP bridge for bundled OBS browser sources.
//! No arbitrary file serving, Lua sockets, command endpoints, CORS, or LAN binding.
use super::{Manifest, Snapshot, host::PluginPrefs};
use serde::Serialize;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("../../assets/overlays/obs.html");
const MAX_HEADER: usize = 8192;
const REQUEST_LIMIT: Duration = Duration::from_millis(500);
const IO_TIMEOUT: Duration = Duration::from_millis(150);
const EMPTY: &str = r##"{"snapshot":{"track":null,"state":"idle","position_ms":0,"duration_ms":0,"volume":0},"position_ms":0,"speed":1,"lyric":null,"config":{"theme":"dark","accent":"#ff4e45","show_cover":true,"show_progress":true,"hide_paused":false,"lyrics_size":42}}"##;

pub(super) fn valid_token(token: &str) -> bool {
    token.len() == 32 && token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn is_page(name: &str) -> bool {
    matches!(name, "now-playing" | "cover" | "progress" | "lyrics")
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct Config {
    #[serde(skip)]
    port: u16,
    theme: &'static str,
    accent: &'static str,
    show_cover: bool,
    show_progress: bool,
    hide_paused: bool,
    lyrics_size: u16,
}

impl Config {
    pub(super) fn from_prefs(manifest: &Manifest, prefs: &PluginPrefs) -> Self {
        let get = |key: &str| manifest.settings.iter().find(|s| s.key == key).map(|s| prefs.value(s)).unwrap_or_default();
        let port = get("port").parse::<u16>().ok().filter(|p| (26541..=26549).contains(p)).unwrap_or(26541);
        let theme = match get("theme").as_str() {
            "light" => "light",
            "transparent" => "transparent",
            _ => "dark",
        };
        let accent = match get("accent").as_str() {
            "orange" => "#ff9d45",
            "purple" => "#b08bff",
            "blue" => "#64b5ff",
            "green" => "#64dca4",
            "white" => "#ffffff",
            _ => "#ff4e45",
        };
        Self {
            port, theme, accent,
            show_cover: get("show_cover") != "false",
            show_progress: get("show_progress") != "false",
            hide_paused: get("hide_paused") == "true",
            lyrics_size: get("lyrics_size").parse::<u16>().ok().filter(|n| (24..=72).contains(n)).unwrap_or(42),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct LyricLine {
    pub text: String,
    pub provider: String,
    pub source_url: Option<String>,
    pub submitter: Option<(String, String)>,
}

#[derive(Serialize)]
struct Frame<'a> {
    snapshot: &'a Snapshot,
    position_ms: u64,
    speed: f32,
    lyric: Option<&'a LyricLine>,
    config: &'a Config,
}

#[derive(Clone)]
pub(super) struct Handle {
    base: String,
    config: Config,
    state: Arc<Mutex<Arc<str>>>,
}

impl Handle {
    pub(super) fn base(&self) -> &str { &self.base }

    pub(super) fn publish(&self, snap: &Snapshot, position_ms: u64, speed: f32, lyric: Option<&LyricLine>) {
        let frame = Frame { snapshot: snap, position_ms, speed, lyric, config: &self.config };
        if let Ok(json) = serde_json::to_string(&frame)
            && json.len() <= 64 * 1024
            && let Ok(mut state) = self.state.try_lock()
        {
            *state = Arc::from(json);
        }
    }
}

pub(super) struct Bridge {
    stop: Arc<AtomicBool>,
    _thread: JoinHandle<()>,
}

impl Bridge {
    pub(super) fn start(token: &str, config: Config, owner_stop: Arc<AtomicBool>) -> anyhow::Result<(Self, Handle)> {
        anyhow::ensure!(valid_token(token), "invalid OBS overlay token");
        let port = config.port;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .map_err(|e| anyhow::anyhow!("OBS Overlays: cannot listen on 127.0.0.1:{port}: {e}"))?;
        listener.set_nonblocking(true)?;
        let state: Arc<Mutex<Arc<str>>> = Arc::new(Mutex::new(Arc::from(EMPTY)));
        let shared = state.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let token_owned = token.to_owned();
        let host = format!("127.0.0.1:{port}");
        let thread = thread::Builder::new().name("obs-overlays-http".into()).spawn(move || {
            while !stopped.load(Ordering::Relaxed) && !owner_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, peer)) if peer.ip().is_loopback() => {
                        let _ = serve(&mut stream, &host, &token_owned, &shared, &owner_stop);
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(20)),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => { log::warn!("OBS overlay listener stopped: {e}"); break; }
                }
            }
        })?;
        Ok((Self { stop, _thread: thread }, Handle { base: format!("http://127.0.0.1:{port}/{token}"), config, state }))
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // No join on the application/UI thread. Outstanding I/O is bounded.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Page,
    State,
}

fn route(request: &str, host: &str, token: &str) -> Option<Route> {
    let header = request.split_once("\r\n\r\n")?.0;
    let mut lines = header.split("\r\n");
    let mut first = lines.next()?.split(' ');
    if first.next()? != "GET" { return None; }
    let target = first.next()?;
    if !matches!(first.next()?, "HTTP/1.1" | "HTTP/1.0") || first.next().is_some() { return None; }
    let mut seen_host = false;
    let origin = format!("http://{host}");
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.is_empty() || name.bytes().any(|b| !b.is_ascii_alphanumeric() && b != b'-') { return None; }
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") {
            if seen_host || value != host { return None; }
            seen_host = true;
        }
        if name.eq_ignore_ascii_case("origin") && value != origin { return None; }
        if name.eq_ignore_ascii_case("sec-fetch-site") && value == "cross-site" { return None; }
        if name.eq_ignore_ascii_case("transfer-encoding") { return None; }
        if name.eq_ignore_ascii_case("content-length") && value != "0" { return None; }
    }
    if !seen_host { return None; }
    let (prefix, page) = target.strip_prefix('/')?.split_once('/')?;
    if prefix != token { return None; }
    if is_page(page) { Some(Route::Page) }
    else if page == "state.json" { Some(Route::State) }
    else { None }
}

fn serve(stream: &mut TcpStream, host: &str, token: &str, state: &Mutex<Arc<str>>, stop: &AtomicBool) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let start = Instant::now();
    let mut bytes = Vec::with_capacity(1024);
    let mut buf = [0_u8; 1024];
    while !stop.load(Ordering::Relaxed) && start.elapsed() < REQUEST_LIMIT && bytes.len() < MAX_HEADER {
        let n = stream.read(&mut buf)?;
        if n == 0 { return Ok(()); }
        bytes.extend_from_slice(&buf[..n]);
        if bytes.windows(4).any(|w| w == b"\r\n\r\n") { break; }
    }
    if stop.load(Ordering::Relaxed) { return Ok(()); }
    let found = if bytes.len() <= MAX_HEADER { std::str::from_utf8(&bytes).ok().and_then(|r| route(r, host, token)) } else { None };
    match found {
        Some(Route::Page) => respond(stream, "200 OK", "text/html; charset=utf-8", PAGE),
        Some(Route::State) => {
            let value = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
            respond(stream, "200 OK", "application/json; charset=utf-8", &value)
        }
        None => respond(stream, "404 Not Found", "text/plain; charset=utf-8", "Not found"),
    }
}

fn respond(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) -> std::io::Result<()> {
    write!(stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src https: data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\r\n", body.len())?;
    stream.write_all(body.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    const TOKEN: &str = "0123456789abcdef0123456789abcdef";
    const HOST: &str = "127.0.0.1:26541";

    fn request(path: &str, headers: &str) -> String {
        format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\n{headers}\r\n")
    }

    #[test]
    fn routes_are_read_only_and_token_scoped() {
        assert!(valid_token(TOKEN));
        assert!(!valid_token("../file"));
        for page in ["now-playing", "cover", "progress", "lyrics"] {
            assert_eq!(route(&request(&format!("/{TOKEN}/{page}"), ""), HOST, TOKEN), Some(Route::Page));
        }
        let path = format!("/{TOKEN}/state.json");
        let good = request(&path, "");
        assert_eq!(route(&good, HOST, TOKEN), Some(Route::State));
        assert_eq!(route(&good.replace("GET ", "POST "), HOST, TOKEN), None);
        assert_eq!(route(&good.replace(HOST, "untrusted.example"), HOST, TOKEN), None);
        assert_eq!(route(&request("/wrong/state.json", ""), HOST, TOKEN), None);
        assert_eq!(route(&request(&format!("/{TOKEN}/../secret"), ""), HOST, TOKEN), None);
        assert_eq!(route(&request(&path, "Origin: https://evil.example\r\n"), HOST, TOKEN), None);
        assert_eq!(route(&request(&path, "Sec-Fetch-Site: cross-site\r\n"), HOST, TOKEN), None);
        assert_eq!(route(&request(&path, "Host: 127.0.0.1:26541\r\n"), HOST, TOKEN), None);
        assert_eq!(route(&request(&path, "Content-Length: 4\r\n"), HOST, TOKEN), None);
    }

    #[test]
    fn real_loopback_http_returns_json_and_no_cors() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let host = addr.to_string();
        let server_host = host.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let state = Mutex::new(Arc::<str>::from(EMPTY));
            serve(&mut stream, &server_host, TOKEN, &state, &AtomicBool::new(false)).unwrap();
        });
        let mut client = TcpStream::connect(addr).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        write!(client, "GET /{TOKEN}/state.json HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        server.join().unwrap();
        let (headers, body) = answer.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 OK"));
        assert!(!headers.to_ascii_lowercase().contains("access-control-allow-origin"));
        assert!(headers.contains("Cache-Control: no-store"));
        assert_eq!(serde_json::from_str::<serde_json::Value>(body).unwrap()["snapshot"]["state"], "idle");
    }

    #[test]
    fn empty_state_is_valid_json() {
        let state: serde_json::Value = serde_json::from_str(EMPTY).unwrap();
        assert!(state["snapshot"]["track"].is_null());
        assert_eq!(state["snapshot"]["state"], "idle");
    }
}
