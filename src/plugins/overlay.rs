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

pub const LYRIC_ADVANCE_MIN_MS: i32 = -2000;
pub const LYRIC_ADVANCE_MAX_MS: i32 = 2000;
pub const LYRIC_ADVANCE_STEP_MS: i32 = 50;
const LYRIC_ADVANCE_DEFAULT_MS: i32 = 800;

pub(super) fn normalize_lyric_advance(value: i32) -> i32 {
    let value = value.clamp(LYRIC_ADVANCE_MIN_MS, LYRIC_ADVANCE_MAX_MS);
    let half_step = LYRIC_ADVANCE_STEP_MS / 2;
    let rounded = value + if value >= 0 { half_step } else { -half_step };
    rounded / LYRIC_ADVANCE_STEP_MS * LYRIC_ADVANCE_STEP_MS
}

pub(super) fn lyric_advance_ms(prefs: Option<&PluginPrefs>) -> i32 {
    normalize_lyric_advance(prefs.and_then(|p| p.overlay_lyric_advance_ms).unwrap_or(LYRIC_ADVANCE_DEFAULT_MS))
}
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

/// A small timing window, rather than only the line audible at the instant of a
/// poll. The browser can advance smoothly between samples and preview the next line.
#[derive(Clone, Debug, Serialize)]
pub struct LyricLine {
    pub(crate) key: String,
    pub(crate) clock_ms: i32,
    pub(crate) advance_ms: i32,
    pub(crate) lines: Vec<LyricCue>,
    pub(crate) credit: Option<LyricCredit>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct LyricCue {
    pub(crate) index: usize,
    pub(crate) start_ms: i32,
    pub(crate) end_ms: i32,
    pub(crate) text: String,
    pub(crate) parts: Vec<LyricPart>,
    pub(crate) roman: Option<RomanLine>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RomanLine {
    pub(crate) text: String,
    pub(crate) parts: Vec<LyricPart>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct LyricPart {
    pub(crate) start_ms: i32,
    pub(crate) duration_ms: i32,
    pub(crate) text: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct LyricCredit {
    pub(crate) label: &'static str,
    pub(crate) url: String,
    pub(crate) submitter: Option<(String, String)>,
}

/// Prefer the provider's romanization, then the player's existing aligned extras.
/// Keep timed romanization when the source actually supplies it; never manufacture
/// word timestamps for a phonetic reading that has none.
fn roman_line(line: &crate::lyrics::Line, original: &str, fallback: Option<&str>) -> Option<RomanLine> {
    if !crate::translate::non_latin(original) && !crate::translate::non_latin(&line.text) {
        return None;
    }
    let valid = |r: &&str| !r.trim().is_empty() && !crate::translate::non_latin(r)
        && !r.trim().eq_ignore_ascii_case(original.trim()) && !r.trim().eq_ignore_ascii_case(line.text.trim());
    let shipped = line.romanization.as_deref().filter(valid);
    let text = shipped.or_else(|| fallback.filter(valid))?;
    let parts = if shipped.is_some() && !line.timed_roman.is_empty()
        && line.timed_roman.len() <= 48
        && line.timed_roman.iter().map(|p| p.text.len()).sum::<usize>() <= 1024
        && !line.timed_roman.iter().any(|p| p.bg || crate::translate::non_latin(&p.text))
    {
        line.timed_roman.iter().map(|p| LyricPart { start_ms: p.start, duration_ms: p.dur.max(0), text: p.text.clone() }).collect()
    } else { Vec::new() };
    Some(RomanLine { text: text.trim().chars().take(512).collect(), parts })
}

impl LyricLine {
    pub(super) fn from_lyrics(id: &str, lyrics: &crate::lyrics::Lyrics, clock_ms: i32, advance_ms: i32, roman: Option<&[Option<String>]>) -> Self {
        Self::window(id, lyrics, clock_ms, advance_ms, roman, 1)
    }

    pub(crate) fn from_profile(id: &str, lyrics: &crate::lyrics::Lyrics, clock_ms: i32, advance_ms: i32, roman: Option<&[Option<String>]>) -> Self {
        Self::window(id, lyrics, clock_ms, advance_ms, roman, 2)
    }

    fn window(id: &str, lyrics: &crate::lyrics::Lyrics, clock_ms: i32, advance_ms: i32, roman: Option<&[Option<String>]>, previous: usize) -> Self {
        let advance_ms = normalize_lyric_advance(advance_ms);
        let clock_ms = clock_ms.saturating_add(advance_ms);
        if lyrics.sync == crate::lyrics::Sync::None {
            return Self { key: format!("{id}:{}", lyrics.provider.key()), clock_ms, advance_ms, lines: Vec::new(), credit: None };
        }
        // Keep previous sung lines and several upcoming ones; skip instrumental
        // markers, but preserve their timing gaps. Never send the whole lyrics file.
        let sung = |line: &crate::lyrics::Line| !line.instrumental && (!line.text.trim().is_empty() || line.parts.iter().any(|p| !p.text.trim().is_empty()));
        let current = lyrics.lines.iter().rposition(|l| sung(l) && l.start <= clock_ms);
        let mut from = current.unwrap_or(0);
        for _ in 0..previous {
            if let Some(n) = lyrics.lines[..from].iter().rposition(sung) { from = n; } else { break; }
        }
        let lines = lyrics.lines.iter().enumerate().skip(from).filter(|(_, l)| sung(l)).take(3 + previous * 2).map(|(index, line)| {
            let text: String = crate::lyrics::line_words(line).chars().take(768).collect();
            // Use original word timing where possible. Fall back to a whole-line
            // highlight for complex/background-vocal or exceptionally long lines.
            let parts = if lyrics.sync == crate::lyrics::Sync::Word && !line.parts.is_empty() && line.parts.len() <= 96
                && !line.parts.iter().any(|p| p.bg)
                && line.parts.iter().map(|p| p.text.len()).sum::<usize>() <= 2048
            {
                line.parts.iter().map(|p| LyricPart { start_ms: p.start, duration_ms: p.dur.max(0), text: p.text.clone() }).collect()
            } else { Vec::new() };
            let end_ms = if line.dur > 0 {
                line.start.saturating_add(line.dur)
            } else {
                lyrics.lines[index + 1..].iter().find(|l| l.start > line.start)
                    .map_or_else(|| line.start.saturating_add(1500), |l| l.start)
            };
            let roman = roman_line(line, &text, roman.and_then(|lines| lines.get(index)).and_then(|r| r.as_deref()));
            LyricCue { index, start_ms: line.start, end_ms, text, parts, roman }
        }).collect();
        // Ordinary source names are deliberately not shown. Unison explicitly
        // requires source and contributor attribution, including their links.
        let credit = lyrics.unison.as_ref().map(|u| LyricCredit {
            label: "Unison",
            url: u.song_url(),
            submitter: u.submitter.as_ref().map(|(name, key)| (name.clone(), crate::lyrics::UnisonCredit::submitter_url(key))),
        });
        Self { key: format!("{id}:{}", lyrics.provider.key()), clock_ms, advance_ms, lines, credit }
    }
}

#[derive(Serialize)]
pub(super) struct StyledFrame<'a> {
    pub(super) style: &'a crate::lyric_overlay::Style,
    pub(super) lyric: Option<LyricLine>,
}

#[derive(Serialize)]
struct Frame<'a> {
    snapshot: &'a Snapshot,
    position_ms: u64,
    speed: f32,
    lyric: Option<&'a LyricLine>,
    config: &'a Config,
    profiles: &'a [Option<StyledFrame<'a>>; crate::lyric_overlay::PROFILES],
}

#[derive(Clone)]
pub(super) struct Handle {
    base: String,
    config: Config,
    state: Arc<Mutex<Arc<str>>>,
}

impl Handle {
    pub(super) fn base(&self) -> &str { &self.base }

    pub(super) fn publish(&self, snap: &Snapshot, position_ms: u64, speed: f32, lyric: Option<&LyricLine>, profiles: &[Option<StyledFrame<'_>>; crate::lyric_overlay::PROFILES]) {
        let frame = Frame { snapshot: snap, position_ms, speed, lyric, config: &self.config, profiles };
        if let Ok(json) = serde_json::to_string(&frame)
            && json.len() <= 512 * 1024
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
            // Browsers may pre-open sockets without immediately sending a request.
            // A small bounded pool prevents one idle socket from stalling all sources.
            thread::scope(|scope| {
                let (tx, rx) = crossbeam_channel::bounded::<TcpStream>(8);
                for _ in 0..3 {
                    let rx = rx.clone();
                    let (host, token, shared, stopped, owner_stop) = (&host, &token_owned, &shared, &stopped, &owner_stop);
                    scope.spawn(move || {
                        while !stopped.load(Ordering::Relaxed) && !owner_stop.load(Ordering::Relaxed) {
                            match rx.recv_timeout(Duration::from_millis(50)) {
                                Ok(mut stream) => { let _ = serve(&mut stream, host, token, shared, owner_stop); }
                                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                            }
                        }
                    });
                }
                drop(rx);
                while !stopped.load(Ordering::Relaxed) && !owner_stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, peer)) if peer.ip().is_loopback() => { let _ = tx.try_send(stream); }
                        Ok(_) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(10)),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => { log::warn!("OBS overlay listener stopped: {e}"); break; }
                    }
                }
                drop(tx);
            });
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
    fn lyric_window_previews_next_line_and_keeps_word_timing() {
        use crate::lyrics::{Line, Lyrics, Part, Provider, Sync};
        let lines = (0..10).map(|n| Line {
            start: n * 2000,
            dur: 1500,
            text: format!("Line {n}"),
            instrumental: n == 4,
            parts: if n == 3 { vec![Part { start: 6000, dur: 1000, text: "Example".into(), bg: false }] } else { vec![] },
            ..Default::default()
        }).collect();
        let mut lyrics = Lyrics { lines, sync: Sync::Word, provider: Provider::PortatoRich, language: None, songwriters: vec![], unison: None };
        let first = LyricLine::from_lyrics("test", &lyrics, -500, 0, None);
        assert_eq!(first.lines[0].index, 0);
        assert_eq!(first.clock_ms, -500);
        let window = LyricLine::from_lyrics("test", &lyrics, 6500, 0, None);
        assert_eq!(window.lines.iter().map(|line| line.index).collect::<Vec<_>>(), vec![2, 3, 5, 6, 7]);
        assert_eq!(window.lines[1].parts[0].start_ms, 6000);
        assert_eq!(window.lines[1].end_ms, 7500);
        assert!(window.credit.is_none());
        let advanced = LyricLine::from_lyrics("test", &lyrics, 5300, 800, None);
        assert_eq!(advanced.clock_ms, 6100);
        assert_eq!(advanced.advance_ms, 800);
        assert_eq!(advanced.lines[1].index, 3);
        let delayed = LyricLine::from_lyrics("test", &lyrics, 6500, -800, None);
        assert_eq!(delayed.clock_ms, 5700);
        assert_eq!(delayed.lines[1].index, 2);
        lyrics.unison = Some(crate::lyrics::UnisonCredit { video_id: "test".into(), submitter: Some(("Contributor".into(), "key".into())) });
        assert_eq!(LyricLine::from_lyrics("test", &lyrics, 6500, 0, None).credit.unwrap().label, "Unison");
    }

    #[test]
    fn lyric_advance_is_bounded_quantized_and_persistent() {
        let old: PluginPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(lyric_advance_ms(None), 800);
        assert_eq!(lyric_advance_ms(Some(&old)), 800);
        assert_eq!(normalize_lyric_advance(i32::MAX), 2000);
        assert_eq!(normalize_lyric_advance(i32::MIN), -2000);
        assert_eq!(normalize_lyric_advance(-827), -850);
        assert_eq!(normalize_lyric_advance(823), 800);
        let mut prefs = PluginPrefs::default();
        prefs.overlay_lyric_advance_ms = Some(-450);
        let saved = serde_json::to_string(&prefs).unwrap();
        let restored: PluginPrefs = serde_json::from_str(&saved).unwrap();
        assert_eq!(lyric_advance_ms(Some(&restored)), -450);
    }

    #[test]
    fn romanization_prefers_shipped_and_only_adds_latin_reading() {
        use crate::lyrics::{Line, Lyrics, Part, Provider, Sync};
        let japanese = Line {
            start: 1000, dur: 2000, text: "こんにちは".into(),
            romanization: Some("konnichiwa".into()),
            timed_roman: vec![Part { start: 1000, dur: 2000, text: "konnichiwa".into(), bg: false }],
            ..Default::default()
        };
        let russian = Line { start: 3000, dur: 2000, text: "Привет".into(), ..Default::default() };
        let arabic = Line { start: 5000, dur: 2000, text: "مرحبا".into(), ..Default::default() };
        let latin = Line { start: 7000, dur: 2000, text: "Hello".into(), ..Default::default() };
        let lyrics = Lyrics { lines: vec![japanese, russian, arabic, latin], sync: Sync::Word, provider: Provider::PortatoRich, language: None, songwriters: vec![], unison: None };
        let fallback = vec![Some("ignored".into()), Some("Privet".into()), Some("مرحبا".into()), Some("Hello again".into())];
        let window = LyricLine::from_lyrics("test", &lyrics, 1500, 0, Some(&fallback));
        let first = window.lines[0].roman.as_ref().unwrap();
        assert_eq!(first.text, "konnichiwa");
        assert_eq!(first.parts[0].start_ms, 1000);
        let second = window.lines[1].roman.as_ref().unwrap();
        assert_eq!(second.text, "Privet");
        assert!(second.parts.is_empty());
        assert!(window.lines[2].roman.is_none());
        assert!(window.lines[3].roman.is_none());
    }

    #[test]
    fn empty_state_is_valid_json() {
        let state: serde_json::Value = serde_json::from_str(EMPTY).unwrap();
        assert!(state["snapshot"]["track"].is_null());
        assert_eq!(state["snapshot"]["state"], "idle");
    }
}
