//! Bounded, versioned styles shared by the native and OBS lyric renderers.
use serde::{Deserialize, Serialize};

pub const PROFILES: usize = 4;
pub const PRESETS: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command { Show, Hide, Toggle, Theme(u8), Profile(u8) }

impl Command {
    pub fn parse(name: &str, value: Option<u64>) -> Option<Self> {
        Some(match name {
            "lyrics_show" if value.is_none() => Self::Show,
            "lyrics_hide" if value.is_none() => Self::Hide,
            "lyrics_toggle" if value.is_none() => Self::Toggle,
            "lyrics_theme" => Self::Theme(u8::try_from(value?).ok().filter(|n| *n < PRESETS)?),
            "lyrics_profile" => Self::Profile(u8::try_from(value?).ok().filter(|n| usize::from(*n) < PROFILES)?),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub preset: u8,
    pub font: String,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub active: [u8; 3],
    pub inactive: [u8; 3],
    pub highlight: [u8; 3],
    pub background: [u8; 3],
    pub background_opacity: u8,
    pub outline: f32,
    pub outline_color: [u8; 3],
    pub shadow: bool,
    pub shadow_color: [u8; 3],
    pub align: u8,
    pub lines: u8,
    pub spacing: f32,
    pub padding: f32,
    pub animation: u8,
    pub karaoke: bool,
    pub offset_ms: i32,
    pub hide_paused: bool,
    pub show_roman: bool,
    pub show_meta: bool,
    pub show_cover: bool,
    pub fps: u8,
}
impl Default for Style {
    fn default() -> Self {
        Self { preset: 1, font: "Inter".into(), size: 42.0, bold: true, italic: false,
            active: [255, 255, 255], inactive: [166, 171, 185], highlight: [255, 210, 87],
            background: [0, 0, 0], background_opacity: 0, outline: 1.0,
            outline_color: [0, 0, 0], shadow: true, shadow_color: [0, 0, 0],
            align: 1, lines: 3, spacing: 4.0, padding: 12.0, animation: 2,
            karaoke: false, offset_ms: 800, hide_paused: false, show_roman: true,
            show_meta: false, show_cover: false, fps: 30 }
    }
}
impl Style {
    pub fn preset(id: u8) -> Self {
        let mut s = Self { preset: id.min(PRESETS - 1), ..Default::default() };
        match s.preset {
            0 => { s.lines = 1; s.size = 36.0; s.animation = 0; }
            2 => { s.karaoke = true; s.size = 46.0; }
            3 => { s.lines = 1; s.background_opacity = 65; s.size = 36.0; s.animation = 1; }
            4 => { s.background = [43, 53, 73]; s.background_opacity = 70; s.outline = 0.0; }
            5 => { s.active = [242, 184, 255]; s.highlight = [126, 242, 255]; s.inactive = [180, 129, 217]; s.outline_color = [97, 33, 149]; s.outline = 2.0; s.karaoke = true; }
            6 => { s.font = "Courier New".into(); s.active = [133, 255, 130]; s.inactive = [75, 156, 77]; s.background = [15, 24, 15]; s.background_opacity = 80; s.animation = 0; }
            7 => { s.font = "Georgia".into(); s.italic = true; s.bold = false; s.active = [255, 237, 205]; s.inactive = [180, 171, 153]; s.animation = 1; }
            _ => {}
        }
        s
    }
    /// A visual preset doesn't change the destination's timing or visibility preferences.
    pub fn select_preset(&mut self, id: u8) {
        let (offset_ms, hide_paused, show_roman, show_meta, show_cover, fps) =
            (self.offset_ms, self.hide_paused, self.show_roman, self.show_meta, self.show_cover, self.fps);
        *self = Self { offset_ms, hide_paused, show_roman, show_meta, show_cover, fps, ..Self::preset(id) };
    }
    pub fn normalize(&mut self) {
        self.preset = self.preset.min(PRESETS - 1);
        // Family names only, never paths, CSS expressions or markup.
        self.font = self.font.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.')).take(80).collect::<String>().trim().to_owned();
        if self.font.is_empty() { self.font = "Inter".into(); }
        self.size = finite(self.size, 12.0, 96.0, 42.0);
        self.outline = finite(self.outline, 0.0, 4.0, 1.0);
        self.spacing = finite(self.spacing, 0.0, 24.0, 4.0);
        self.padding = finite(self.padding, 0.0, 48.0, 12.0);
        self.background_opacity = self.background_opacity.min(100);
        self.align = self.align.min(2);
        self.lines = self.lines.clamp(1, 5);
        self.animation = self.animation.min(3);
        self.offset_ms = self.offset_ms.clamp(-2000, 2000);
        if !matches!(self.fps, 15 | 30 | 60) { self.fps = 30; }
    }
}
fn finite(n: f32, min: f32, max: f32, default: f32) -> f32 {
    if n.is_finite() { n.clamp(min, max) } else { default }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub enabled: bool,
    pub desktop: Style,
    /// Slot zero is the existing OBS URL. None preserves the legacy style.
    pub obs: [Option<Style>; PROFILES],
    pub geometry: Option<[f32; 4]>,
    pub edit_key: u8,
}
impl Default for Prefs {
    fn default() -> Self {
        let mut desktop = Style::preset(0);
        desktop.hide_paused = true;
        desktop.offset_ms = 0;
        Self { enabled: false, desktop, obs: Default::default(), geometry: None, edit_key: 0 }
    }
}
impl Prefs {
    pub fn load(json: &str) -> Self {
        let mut p: Self = serde_json::from_str(json).unwrap_or_default();
        p.desktop.normalize();
        for s in p.obs.iter_mut().flatten() { s.normalize(); }
        p.edit_key = p.edit_key.min(2);
        p.geometry = p.geometry.filter(|g| g.iter().all(|v| v.is_finite())
            && g[0].abs() < 100_000.0 && g[1].abs() < 100_000.0
            && (180.0..=4000.0).contains(&g[2]) && (60.0..=2160.0).contains(&g[3]));
        p
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile { version: u8, style: Style }
pub fn export(style: &Style) -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(&ThemeFile { version: 1, style: style.clone() })?)
}
pub fn import(bytes: &[u8]) -> anyhow::Result<Style> {
    anyhow::ensure!(bytes.len() <= 16 * 1024, "theme file too large");
    let mut f: ThemeFile = serde_json::from_slice(bytes)?;
    anyhow::ensure!(f.version == 1, "unsupported theme version");
    f.style.normalize();
    Ok(f.style)
}
/// Bounded window around the actual active line; a long gap is not an active lyric.
pub fn visible_indices(starts: &[(i32, i32)], time: i32, count: u8) -> (Vec<usize>, Option<usize>) {
    let count = usize::from(count.clamp(1, 5));
    let active = starts.iter().rposition(|(start, _)| *start <= time)
        .filter(|&n| time <= starts[n].1.saturating_add(1000));
    let next = starts.iter().position(|(start, _)| *start > time);
    let Some(center) = active.or(next) else { return (Vec::new(), None); };
    let first = center.saturating_sub((count - 1) / 2);
    ((first..(first + count).min(starts.len())).collect(), active)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_round_trip_and_import_is_bounded() {
        for id in 0..PRESETS {
            let s = Style::preset(id);
            assert_eq!(import(export(&s).unwrap().as_bytes()).unwrap(), s);
        }
        let s = Style { size: 10000.0, font: "bad; url(https://evil)".into(), lines: 99, fps: 0, ..Default::default() };
        let r = import(export(&s).unwrap().as_bytes()).unwrap();
        assert_eq!((r.size, r.lines, r.fps), (96.0, 5, 30));
        assert!(!r.font.contains(';'));
        assert!(import(br#"{"version":2,"style":{}}"#).is_err());
        assert!(import(br#"{"version":1,"style":{"token":"secret"}}"#).is_err());
        assert!(import(&[0; 16385]).is_err());
    }
    #[test]
    fn old_configuration_and_new_profiles_are_independent() {
        let mut p = Prefs::default();
        assert!(!p.enabled && p.obs.iter().all(Option::is_none));
        p.obs[2] = Some(Style::preset(5));
        let p = Prefs::load(&serde_json::to_string(&p).unwrap());
        assert!(p.obs[0].is_none());
        assert_eq!(p.obs[2].as_ref().unwrap().preset, 5);
        assert_eq!(p.desktop.preset, 0);
    }
    #[test]
    fn commands_validate_ranges_and_presets_keep_timing() {
        assert_eq!(Command::parse("lyrics_theme", Some(7)), Some(Command::Theme(7)));
        assert_eq!(Command::parse("lyrics_theme", Some(8)), None);
        assert_eq!(Command::parse("lyrics_profile", Some(4)), None);
        assert_eq!(Command::parse("lyrics_show", Some(1)), None);
        let mut s = Style::default();
        s.offset_ms = -300;
        s.hide_paused = true;
        s.select_preset(5);
        assert_eq!((s.preset, s.offset_ms, s.hide_paused), (5, -300, true));
    }
    #[test]
    fn windows_are_bounded_and_do_not_invent_active_lines() {
        let cues = [(0, 1000), (2000, 3000), (4000, 5000), (6000, 7000), (8000, 9000)];
        assert_eq!(visible_indices(&cues, 4200, 3), (vec![1,2,3], Some(2)));
        assert_eq!(visible_indices(&cues, -1, 1), (vec![0], None));
        assert_eq!(visible_indices(&cues, 12000, 5), (vec![], None));
    }
}
