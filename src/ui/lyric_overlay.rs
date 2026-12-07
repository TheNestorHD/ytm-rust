//! Host-owned desktop lyrics and themed plugin settings.
use super::{App, pages, widgets};
use crate::{lyric_overlay::{self as model, Prefs, Style}, theme};
use crate::plugins::overlay::{LyricLine, LyricCue};
use egui::{Color32, Rect, Ui, Vec2};
use std::sync::Arc;
#[cfg(windows)]
use std::{sync::Mutex, time::{Duration, Instant}};

#[cfg(windows)]
mod native;

#[cfg(windows)]
#[derive(Default)]
struct Feedback {
    geometry: Option<[f32; 4]>,
    error: Option<String>,
    url: Option<String>,
}
pub(super) struct State {
    pub(super) prefs: Prefs,
    running: bool,
    selected: usize,
    message: String,
    #[cfg(windows)]
    worker: Option<native::Controller>,
    #[cfg(windows)]
    feedback: Arc<Mutex<Feedback>>,
    #[cfg(windows)]
    font_generation: u32,
    #[cfg(windows)]
    fonts: Option<Arc<egui::FontDefinitions>>,
    #[cfg(windows)]
    geometry_revision: u64,
    #[cfg(windows)]
    last_publish: Option<Instant>,
    #[cfg(windows)]
    last_key: String,
}
impl State {
    pub(super) fn new(json: &str) -> Self {
        Self { prefs: Prefs::load(json), running: false, selected: 0, message: String::new(),
            #[cfg(windows)] worker: None,
            #[cfg(windows)] feedback: Default::default(),
            #[cfg(windows)] font_generation: u32::MAX,
            #[cfg(windows)] fonts: None,
            #[cfg(windows)] geometry_revision: 0,
            #[cfg(windows)] last_publish: None,
            #[cfg(windows)] last_key: String::new(),
        }
    }
    pub(super) fn enabled(&self) -> bool { cfg!(windows) && self.running && self.prefs.enabled }
    pub(super) fn toggle(&mut self) {
        if self.running && cfg!(windows) { self.prefs.enabled = !self.prefs.enabled; }
    }
    pub(super) fn saved(&self) -> String { serde_json::to_string(&self.prefs).unwrap_or_default() }
    pub(super) fn font_for_chrome(&self, editing: Option<&str>) -> Option<&str> {
        if self.enabled() || editing == Some("desktop-lyrics") {
            Some(&self.prefs.desktop.font)
        } else if editing == Some("obs-overlays") {
            self.prefs.obs.get(self.selected).and_then(Option::as_ref).map(|s| s.font.as_str())
        } else { None }
    }
    pub(super) fn apply(&mut self, command: model::Command) {
        use model::Command;
        match command {
            Command::Show if cfg!(windows) && self.running => self.prefs.enabled = true,
            Command::Hide => self.prefs.enabled = false,
            Command::Toggle => self.toggle(),
            Command::Theme(id) => self.prefs.desktop.select_preset(id),
            Command::Profile(id) => {
                if let Some(style) = self.prefs.obs.get(usize::from(id)).and_then(Option::as_ref) {
                    self.prefs.desktop = style.clone();
                } else { log::warn!("desktop lyrics: profile {id} has no custom style"); }
            }
            _ => {}
        }
    }
    fn reset_position(&mut self) {
        self.prefs.geometry = None;
        #[cfg(windows)] {
            self.geometry_revision = self.geometry_revision.wrapping_add(1);
            self.feedback.lock().unwrap_or_else(|e|e.into_inner()).geometry = None;
            self.last_publish = None;
        }
    }
}

#[cfg(windows)]
#[derive(Clone)]
struct Frame {
    style: Style,
    timeline: LyricLine,
    playing: bool,
    speed: f32,
    anchor: Instant,
    meta: String,
    edit_key: u8,
    geometry: Option<[f32;4]>,
    geometry_revision: u64,
    font_generation: u32,
    fonts: Option<Arc<egui::FontDefinitions>>,
}
#[cfg(windows)]
impl Frame {
    fn time(&self) -> i32 {
        let elapsed = if self.playing { (self.anchor.elapsed().as_secs_f32().min(0.5) * self.speed * 1000.0) as i32 } else { 0 };
        self.timeline.clock_ms.saturating_add(elapsed)
    }
}
pub(super) fn tick(app: &mut App, ctx: &egui::Context) {
    app.lyric_overlay.running = app.plugins.needs_desktop_lyrics();
    #[cfg(windows)]
    tick_native(app, ctx);
    #[cfg(not(windows))]
    let _ = ctx;
}
#[cfg(windows)]
fn tick_native(app: &mut App, ctx: &egui::Context) {
    {
        let s = &mut app.lyric_overlay;
        let mut feedback = s.feedback.lock().unwrap_or_else(|e|e.into_inner());
        if let Some(g) = feedback.geometry.take() { s.prefs.geometry = Some(g); }
        if let Some(url) = feedback.url.take() { ctx.open_url(egui::OpenUrl::new_tab(url)); }
        if let Some(error) = feedback.error.take() {
            s.message = error;
            s.prefs.enabled = false;
        }
    }
    if !app.lyric_overlay.enabled() {
        let s = &mut app.lyric_overlay;
        s.worker.take();
        s.last_key.clear();
        s.last_publish = None;
        return;
    }
    ctx.request_repaint_after(Duration::from_millis(100));
    let playing = app.playing() && !app.buffering;
    let style = app.lyric_overlay.prefs.desktop.clone();
    // Explicitly clear the frame on loading, untimed or mismatched lyrics.
    let timeline = (!app.buffering && (!style.hide_paused || playing)).then(|| timed(app, style.offset_ms)).flatten();
    let Some(timeline) = timeline else {
        let s = &mut app.lyric_overlay;
        if !s.last_key.is_empty() {
            if let Some(w) = &s.worker { w.submit(None); }
            s.last_key.clear();
            s.last_publish = None;
        }
        return;
    };
    let key = format!("{}|{}", timeline.key, playing);
    let s = &app.lyric_overlay;
    if s.last_key == key && s.last_publish.is_some_and(|t| t.elapsed() < Duration::from_millis(100)) { return; }
    let meta = if style.show_meta {
        app.playing_track().map(|t| format!("{} — {}", t.title, t.artist_line())).unwrap_or_default()
    } else { String::new() };
    let speed = app.audio.status.speed().clamp(0.1,4.0);
    let s = &mut app.lyric_overlay;
    let generation = theme::fonts_generation();
    if s.font_generation != generation {
        s.fonts = theme::overlay_definitions().map(Arc::new);
        s.font_generation = generation;
    }
    let frame = Frame { style, timeline, playing, speed, anchor: Instant::now(), meta,
        edit_key: s.prefs.edit_key, geometry: s.prefs.geometry, geometry_revision: s.geometry_revision,
        font_generation: s.font_generation, fonts: s.fonts.clone() };
    if s.worker.is_none() {
        match native::Controller::new(s.feedback.clone(), ctx.clone()) {
            Ok(w) => s.worker = Some(w),
            Err(e) => { s.message = e.to_string(); s.prefs.enabled = false; return; }
        }
    }
    if let Some(w) = &s.worker { w.submit(Some(frame)); }
    s.last_key = key;
    s.last_publish = Some(Instant::now());
}
#[cfg(windows)]
fn timed(app: &App, offset: i32) -> Option<LyricLine> {
    let (id, set) = app.lyrics.as_ref()?;
    if app.playing_id() != Some(id.as_str()) { return None; }
    let lyrics = set.get(app.lyric_prefs.choose(id, set)?)?;
    if lyrics.sync == crate::lyrics::Sync::None { return None; }
    let pos = app.audio.status.position_smooth().as_secs_f64() - app.audio.status.lyric_latency().as_secs_f64();
    let t = ((pos - app.lyric_prefs.offset(id, lyrics.provider, lyrics.sync == crate::lyrics::Sync::Word)) * 1000.0) as i32;
    let roman = app.lyrics_extras.as_ref()
        .filter(|(v, s, target, _)| v == id && s == lyrics.provider.key() && target == &app.lyric_prefs.target)
        .map(|(_, _, _, extras)| extras.roman.as_slice());
    let timeline = LyricLine::from_profile(id, lyrics, t, offset, roman);
    (!timeline.lines.is_empty()).then_some(timeline)
}

fn rgb(c: [u8;3]) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }
fn rgba(c: [u8;3], a: u8) -> Color32 { Color32::from_rgba_unmultiplied(c[0], c[1], c[2], a) }
fn font(ui: &Ui, style: &Style, bold: bool, size: f32, text: &str) -> egui::FontId {
    let selected = theme::overlay_font_for(&style.font, bold, size, text);
    if ui.ctx().fonts(|f| f.definitions().families.contains_key(&selected.family)) { selected }
    else { egui::FontId::proportional(size) }
}
struct Fitted {
    main: Arc<egui::Galley>,
    roman: Option<Arc<egui::Galley>>,
    main_sweep: Vec<SweepSpan>,
    roman_sweep: Vec<SweepSpan>,
    height: f32,
}

#[derive(Clone, Copy)]
struct SweepSpan {
    start: i32,
    duration: i32,
    rtl: bool,
}
impl SweepSpan {
    fn fraction(self, time: i32) -> f32 {
        f32::from(model::sweep_step(time, self.start, self.duration)) / 200.0
    }
}

/// Use provider segments verbatim. Line-synced lyrics get a single visual
/// sweep across their actual cue interval, not invented timestamps per word.
fn spans_for(parts: &[crate::plugins::overlay::LyricPart], text: &str, start: i32, end: i32) -> Vec<SweepSpan> {
    if parts.is_empty() {
        vec![SweepSpan { start, duration: end.saturating_sub(start).max(0), rtl: crate::bidi::rtl_base(text) }]
    } else {
        parts.iter().map(|p| SweepSpan {
            start: p.start_ms, duration: p.duration_ms, rtl: crate::bidi::rtl_base(&p.text),
        }).collect()
    }
}

// Stable, opaque section tags retain the association between shaped glyphs
// and provider segments in the galley's mesh. Epaint discards section_index
// after shaping; colors are preserved. The tags are never painted directly.
fn segment_tag(index: usize) -> Color32 {
    Color32::from_rgb(index as u8, 63, 197)
}

fn tagged_section(job: &mut egui::text::LayoutJob, parts: &[crate::plugins::overlay::LyricPart], text: &str, format: egui::TextFormat) {
    if parts.is_empty() {
        job.append(text, 0.0, egui::TextFormat { color: segment_tag(0), ..format });
    } else {
        for (i, part) in parts.iter().enumerate() {
            job.append(&part.text, 0.0, egui::TextFormat { color: segment_tag(i), ..format.clone() });
        }
    }
}

// Split the existing shaped glyph quad at its horizontal fill edge. Keep
// texel-space UVs so egui normalizes against the FINAL atlas at tessellation.
// This also preserves italic geometry and avoids painting an alpha edge twice.
fn sweep_quad(mesh: &mut egui::Mesh, q: &[egui::epaint::Vertex], lo: f32, hi: f32, color: Color32) {
    if hi <= lo { return; }
    let interpolate = |a: egui::epaint::Vertex, b: egui::epaint::Vertex, t: f32| egui::epaint::Vertex {
        pos: a.pos + (b.pos - a.pos) * t,
        uv: a.uv + (b.uv - a.uv) * t,
        color,
    };
    let i = mesh.vertices.len() as u32;
    mesh.vertices.extend_from_slice(&[
        interpolate(q[0],q[1],lo), interpolate(q[0],q[1],hi),
        interpolate(q[2],q[3],lo), interpolate(q[2],q[3],hi),
    ]);
    mesh.indices.extend_from_slice(&[i,i+1,i+2,i+2,i+1,i+3]);
}

/// Recolor a cached, fully shaped galley with a progressive sweep. Each
/// segment's visible width is accumulated across wrapped rows; an unsung
/// row stays dim, a sung row fills from the reading direction.
fn swept_galley(galley: &Arc<egui::Galley>, spans: &[SweepSpan], time: i32, base: Color32, lit: Color32) -> Arc<egui::Galley> {
    if spans.is_empty() { return galley.clone(); }
    let mut bounds = Vec::with_capacity(galley.rows.len());
    let mut totals = vec![0.0_f32; spans.len()];
    for row in &galley.rows {
        let mut widths: Vec<Option<(f32,f32)>> = vec![None; spans.len()];
        for glyph in &row.glyphs {
            if glyph.uv_rect.is_nothing() { continue; }
            let first = glyph.first_vertex as usize;
            let Some(q) = row.visuals.mesh.vertices.get(first..first+4) else { continue; };
            let tag = q[0].color.r() as usize;
            let Some(bound) = widths.get_mut(tag) else { continue; };
            let lo = q.iter().map(|v|v.pos.x).fold(f32::INFINITY,f32::min);
            let hi = q.iter().map(|v|v.pos.x).fold(f32::NEG_INFINITY,f32::max);
            *bound = Some(bound.map_or((lo,hi),|(a,b)|(a.min(lo),b.max(hi))));
        }
        for (i, b) in widths.iter().enumerate() {
            if let Some((lo,hi)) = b { totals[i] += hi-lo; }
        }
        bounds.push(widths);
    }
    let steps: Vec<_> = spans.iter().map(|s|s.fraction(time)).collect();
    let mut used = vec![0.0_f32; spans.len()];
    let mut painted = (**galley).clone();
    let (mut vertices,mut indices) = (0,0);
    for (placed, widths) in painted.rows.iter_mut().zip(bounds) {
        let source = placed.row.clone();
        let row = Arc::make_mut(&mut placed.row);
        let mut mesh = egui::Mesh::with_texture(source.visuals.mesh.texture_id);
        // Our layouts use glyphs only, no background/underline geometry.
        for (glyph, old) in row.glyphs.iter_mut().zip(&source.glyphs) {
            glyph.first_vertex = mesh.vertices.len() as u32;
            if old.uv_rect.is_nothing() { continue; }
            let first = old.first_vertex as usize;
            let Some(q) = source.visuals.mesh.vertices.get(first..first+4) else { continue; };
            let tag = q[0].color.r() as usize;
            if old.is_color {
                sweep_quad(&mut mesh,q,0.0,1.0,Color32::from_white_alpha(base.a()));
                continue;
            }
            let Some((lo,hi)) = widths.get(tag).copied().flatten() else {
                sweep_quad(&mut mesh,q,0.0,1.0,base);
                continue;
            };
            let remaining = totals[tag]*steps[tag]-used[tag];
            if remaining <= 0.0 {
                sweep_quad(&mut mesh,q,0.0,1.0,base);
            } else if remaining >= hi-lo || steps[tag]>=1.0 {
                sweep_quad(&mut mesh,q,0.0,1.0,lit);
            } else {
                let left=(q[0].pos.x+q[2].pos.x)*0.5;
                let right=(q[1].pos.x+q[3].pos.x)*0.5;
                let front=if spans[tag].rtl { hi-remaining } else { lo+remaining };
                let cut=((front-left)/(right-left).max(0.0001)).clamp(0.0,1.0);
                let (a,b)=if spans[tag].rtl {(base,lit)} else {(lit,base)};
                sweep_quad(&mut mesh,q,0.0,cut,a);
                sweep_quad(&mut mesh,q,cut,1.0,b);
            }
        }
        for (i,b) in widths.iter().enumerate() {
            if let Some((lo,hi))=b { used[i]+=hi-lo; }
        }
        row.visuals.glyph_index_start=0;
        row.visuals.glyph_vertex_range=0..mesh.vertices.len();
        vertices+=mesh.vertices.len();
        indices+=mesh.indices.len();
        row.visuals.mesh=mesh;
    }
    painted.num_vertices=vertices;
    painted.num_indices=indices;
    Arc::new(painted)
}
/// Align every wrapped row around the same horizontal anchor, not just
/// the bounding box of the widest row.
fn text_alignment(style: &Style) -> egui::Align {
    match style.align {
        0 => egui::Align::LEFT,
        2 => egui::Align::RIGHT,
        _ => egui::Align::Center,
    }
}

fn layout_line(ui: &Ui, style: &Style, cue: &LyricCue, current: bool, _time: i32, width: f32, size: f32, opacity: f32) -> Fitted {
    let color = (if current { rgb(style.active) } else { rgb(style.inactive) }).gamma_multiply(opacity);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width.max(1.0);
    job.halign = text_alignment(style);
    // No arbitrary max_rows: measure all wrapped glyphs, including long words.
    let face = font(ui, style, current && style.bold, size, &cue.text);
    let format = egui::TextFormat { font_id: face, color, italics: style.italic, ..Default::default() };
    let sweeping = current && style.karaoke;
    let main_sweep = if sweeping {
        tagged_section(&mut job,&cue.parts,&cue.text,format);
        spans_for(&cue.parts,&cue.text,cue.start_ms,cue.end_ms)
    } else {
        job.append(&cue.text,0.0,format);
        Vec::new()
    };
    job.wrap.break_anywhere = false;
    let painter = ui.painter();
    let mut main = painter.layout_job(job.clone());
    if main.size().x > width + 0.1 {
        job.wrap.break_anywhere = true;
        main = painter.layout_job(job);
    }
    let mut roman_sweep=Vec::new();
    let roman = cue.roman.as_ref().filter(|_| style.show_roman).map(|r| {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = width.max(1.0);
        job.halign = text_alignment(style);
        job.wrap.break_anywhere = true;
        let format=egui::TextFormat {
            font_id: font(ui, style, false, size * 0.55, &r.text),
            color: rgb(style.inactive).gamma_multiply(opacity), ..Default::default()
        };
        if sweeping {
            tagged_section(&mut job,&r.parts,&r.text,format);
            roman_sweep=spans_for(&r.parts,&r.text,cue.start_ms,cue.end_ms);
        } else { job.append(&r.text,0.0,format); }
        painter.layout_job(job)
    });
    let height = main.size().y + roman.as_ref().map_or(0.0, |r| r.size().y + 2.0);
    Fitted { main, roman, main_sweep, roman_sweep, height }
}
fn fit_line(ui: &Ui, style: &Style, cue: &LyricCue, current: bool, time: i32, area: Vec2, target: f32, opacity: f32) -> Fitted {
    let mut size = target.min(area.y * 0.94).max(2.0);
    let fits = |f: &Fitted| f.height <= area.y + 0.1 && f.main.size().x <= area.x + 0.1
        && f.roman.as_ref().is_none_or(|r| r.size().x <= area.x + 0.1);
    let mut f = layout_line(ui, style, cue, current, time, area.x, size, opacity);
    // Limit work and round to half a point so glyphs can be cached between frames.
    for _ in 0..10 {
        if fits(&f) || size <= 2.0 { break; }
        let ratio = (area.y / f.height.max(1.0)).min(area.x / f.main.size().x.max(1.0)).min(0.92);
        size = ((size * ratio * 0.96 * 2.0).floor() / 2.0).max(2.0);
        f = layout_line(ui, style, cue, current, time, area.x, size, opacity);
    }
    f
}
fn draw_line(ui: &Ui, rect: Rect, style: &Style, cue: &LyricCue, current: bool, time: i32) {
    if rect.height() <= 4.0 || rect.width() <= 4.0 { return; }
    let age = (time.saturating_sub(cue.start_ms) as f32 / 260.0).clamp(0.0, 1.0);
    let phase = 1.0 - (1.0 - age).powi(3);
    let scale = if current { if style.animation == 3 { 0.94 + 0.06*phase } else { 1.0 } } else { 0.64 };
    let opacity = if current { if style.animation == 1 { 0.45 + 0.55*phase } else { 1.0 } } else { 0.78 };
    // Reserve room for outline, shadow and slide BEFORE measuring the full text.
    let inset = style.outline + if style.shadow { 3.5 } else { 1.5 };
    let inner = rect.shrink(inset.min(rect.height()*0.12));
    let slide = if current && style.animation == 2 { (1.0-phase)*5.0 } else { 0.0 };
    let f = fit_line(ui, style, cue, current, time, egui::vec2(inner.width(), (inner.height()-2.0*slide).max(2.0)), style.size*scale, opacity);
    // A centered egui galley has its local origin at the center, and a
    // right-aligned galley at the right edge. Don't subtract its width again.
    let x = match text_alignment(style) {
        egui::Align::LEFT => inner.left(),
        egui::Align::RIGHT => inner.right(),
        egui::Align::Center => inner.center().x,
    };
    let y = (inner.center().y - f.height/2.0 + slide).clamp(inner.top(), (inner.bottom()-f.height).max(inner.top()));
    let at = egui::pos2(x,y);
    let painter = ui.painter().with_clip_rect(rect);
    let draw = |g: &Arc<egui::Galley>, at: egui::Pos2| {
        if style.shadow {
            painter.galley_with_override_text_color(at+egui::vec2(1.0,2.0),g.clone(),rgba(style.shadow_color,(opacity*175.0) as u8));
        }
        if style.outline > 0.0 {
            for (x,y) in [(-1.0,0.0),(1.0,0.0),(0.0,-1.0),(0.0,1.0)] {
                painter.galley_with_override_text_color(at+egui::vec2(x,y)*style.outline,g.clone(),rgba(style.outline_color,(opacity*230.0) as u8));
            }
        }
        painter.galley(at,g.clone(),Color32::WHITE);
    };
    let lit=rgb(style.highlight).gamma_multiply(opacity);
    let main=swept_galley(&f.main,&f.main_sweep,time,rgb(style.active).gamma_multiply(opacity),lit);
    draw(&main,at);
    if let Some(roman) = f.roman {
        let roman=swept_galley(&roman,&f.roman_sweep,time,rgb(style.inactive).gamma_multiply(opacity),lit);
        draw(&roman,egui::pos2(x,at.y+f.main.size().y+2.0));
    }
}
fn slots(area: Rect, indices: &[usize], active: Option<usize>, spacing: f32) -> Vec<Rect> {
    if indices.is_empty() { return Vec::new(); }
    let count=indices.len() as f32;
    let spacing=spacing.min(area.height().max(1.0)/(count*5.0));
    // The active line gets substantially more room than context lines, rather
    // than three identical strips (the original clipping bug).
    let weight = |i: usize| if Some(i)==active { 2.6 } else { 1.0 };
    let total: f32 = indices.iter().map(|&i|weight(i)).sum();
    let height=(area.height()-spacing*(count-1.0)).max(1.0);
    let mut y=area.top();
    indices.iter().map(|&i| {
        let h=height*weight(i)/total;
        let r=Rect::from_min_size(egui::pos2(area.left(),y),egui::vec2(area.width(),h));
        y+=h+spacing;
        r
    }).collect()
}
fn paint(ui: &Ui, rect: Rect, style: &Style, timeline: &LyricLine, time: i32, meta: &str) {
    let starts: Vec<_> = timeline.lines.iter().map(|l| (l.start_ms,l.end_ms)).collect();
    let (mut indices, active) = model::visible_indices(&starts,time,style.lines);
    if indices.is_empty() { return; }
    let painter = ui.painter();
    if style.background_opacity != 0 {
        painter.rect_filled(rect.shrink(1.0),12.0,rgba(style.background,(u16::from(style.background_opacity)*255/100) as u8));
    }
    let mut area = rect.shrink(style.padding.min(rect.width().min(rect.height())*0.12));
    if !meta.is_empty() && area.height()>70.0 {
        let g=painter.layout(meta.to_owned(),egui::FontId::proportional(12.0),rgb(style.inactive),area.width());
        let p=egui::pos2(area.center().x-g.size().x/2.0,area.top());
        painter.galley(p,g.clone(),Color32::WHITE);
        area.min.y += g.size().y+5.0;
    }
    if let Some(c) = &timeline.credit {
        let text = c.submitter.as_ref().map_or_else(|| c.label.to_owned(),|(name,_)|format!("{} · {}",c.label,name));
        painter.text(egui::pos2(area.left(),area.bottom()),egui::Align2::LEFT_BOTTOM,text,egui::FontId::proportional(10.0),rgb(style.inactive));
        area.max.y -= 13.0;
    }
    // Context is optional when the window is tiny; the current line is not.
    let max_lines = ((area.height()/27.0).floor() as usize).clamp(1,5);
    while indices.len() > max_lines {
        if indices.first().copied() != active { indices.remove(0); }
        else { indices.pop(); }
    }
    for (i,row) in indices.iter().zip(slots(area,&indices,active,style.spacing)) {
        draw_line(ui,row,style,&timeline.lines[*i],Some(*i)==active,time);
    }
}

fn preset_name(n: u8) -> &'static str {
    match n {
        0 => tr!("settings-lyric-overlay-minimal"), 2 => "Karaoke",
        3 => tr!("settings-lyric-overlay-cinema"), 4 => "Glass",
        5 => tr!("settings-lyric-overlay-neon"), 6 => "Retro", 7 => "Editorial",
        8 => tr!("settings-lyric-overlay-obs-white"),
        9 => tr!("settings-lyric-overlay-obs-gold"),
        _ => tr!("settings-lyric-overlay-dynamic"),
    }
}
fn choose(ui: &mut Ui, name: &str, selected: usize, labels: &[&str]) -> Option<usize> {
    let btn=pages::dropdown_button(ui,labels.get(selected).copied().unwrap_or(labels[0]),200.0,name);
    let mut choice=None;
    widgets::menu_popup(&btn).show(|ui|{
        widgets::menu_body(ui,200.0);
        for (i,label) in labels.iter().enumerate(){
            if pages::option_row(ui,label,selected==i).clicked(){choice=Some(i);ui.close();}
        }
    });
    choice
}
fn switch_row(ui: &mut Ui, name: &str, value: &mut bool) {
    pages::setting_row(ui,name,None,|ui|{pages::toggle(ui,value,name);});
    pages::divider(ui);
}
fn number_row(ui: &mut Ui,name: &str,value: &mut f32,range:(f32,f32,f32),suffix:&str) {
    pages::setting_row_wide(ui,name,None,pages::SLIDER_W,|ui|{
        pages::step_slider_home(ui,value,range,None,None,|v|format!("{v:.0}{suffix}"),name);
    });
    pages::divider(ui);
}
fn color_row(ui: &mut Ui,name: &str,value: &mut [u8;3]) {
    pages::setting_row(ui,name,None,|ui|{
        let mut c=rgb(*value);
        super::colorpick::button(ui,&mut c,name);
        *value=[c.r(),c.g(),c.b()];
    });
    pages::divider(ui);
}
fn preview(ui: &mut Ui, style: &Style) {
    // Same measured layout as the actual native overlay. A representative,
    // intentionally long wrapped lyric is included to expose bad sizing.
    widgets::note(ui,tr!("settings-lyric-overlay-preview"),theme::regular(13.0),theme::text_dim());
    ui.add_space(8.0);
    let (rect,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),210.0),egui::Sense::hover());
    let p=ui.painter();
    p.rect_filled(rect,12.0,Color32::from_rgb(31,39,54));
    let cell=16.0;
    for y in 0..(rect.height()/cell).ceil() as usize {
        for x in 0..(rect.width()/cell).ceil() as usize {
            if (x+y)%2==0 {
                p.with_clip_rect(rect.shrink(2.0)).rect_filled(Rect::from_min_size(rect.min+egui::vec2(x as f32*cell,y as f32*cell),Vec2::splat(cell)),0.0,Color32::from_rgb(38,47,64));
            }
        }
    }
    let lines=[(0,tr!("settings-lyric-overlay-preview-a")),(2000,tr!("settings-lyric-overlay-preview-b")),(4000,tr!("settings-lyric-overlay-preview-c"))]
        .into_iter().enumerate().map(|(index,(start_ms,text))|LyricCue{index,start_ms,end_ms:start_ms+2000,text:text.to_owned(),parts:Vec::new(),roman:None}).collect();
    let sample=LyricLine{key:"preview".into(),clock_ms:2500,advance_ms:0,lines,credit:None};
    paint(ui,rect.shrink(5.0),style,&sample,2500,if style.show_meta{"ytm-rs"}else{""});
    ui.add_space(12.0);
}
fn edit_style(ui: &mut Ui, style: &mut Style, obs: bool, message: &mut String) {
    pages::settings_section(ui,tr!("settings-lyric-overlay-preset"),None,None,|ui|{
        pages::setting_row(ui,tr!("settings-lyric-overlay-preset"),None,|ui|{
            let names:Vec<_>=(0..model::PRESETS).map(preset_name).collect();
            if let Some(id)=choose(ui,tr!("settings-lyric-overlay-preset"),style.preset as usize,&names) { style.select_preset(id as u8); }
        });
        pages::divider(ui);
        pages::setting_row(ui,tr!("settings-lyric-overlay-reset"),None,|ui|{
            if widgets::pill(ui,tr!("settings-lyric-overlay-reset"),None,false).clicked(){style.select_preset(style.preset);}
        });
        if !pages::filtering(){preview(ui,style);}
    });
    pages::settings_section(ui,tr!("settings-lyric-overlay-appearance"),None,None,|ui|{
        let name=tr!("settings-lyric-overlay-choose-font");
        pages::setting_row(ui,name,None,|ui|{
            let btn=pages::dropdown_button(ui,&style.font,200.0,name);
            widgets::menu_popup(&btn).show(|ui|{
                widgets::menu_body(ui,240.0);
                egui::ScrollArea::vertical().max_height(300.0).show(ui,|ui|{
                    for font in ["Inter","DM Sans","Google Sans","Figtree","Instrument Sans","Segoe UI","Georgia","Consolas"] {
                        if pages::option_row(ui,font,style.font==font).clicked(){style.font=font.into();ui.close();}
                    }
                    let ctx=ui.ctx().clone();
                    if let Some(fonts)=theme::installed_fonts(move||ctx.request_repaint()){
                        for font in fonts {
                            if pages::option_row(ui,&font.name,style.font==font.name).clicked(){style.font=font.name.clone();ui.close();}
                        }
                    }
                });
            });
        });
        pages::divider(ui);
        number_row(ui,tr!("settings-lyric-overlay-size"),&mut style.size,(12.0,96.0,1.0),"");
        switch_row(ui,tr!("settings-lyric-overlay-bold"),&mut style.bold);
        switch_row(ui,tr!("settings-lyric-overlay-italic"),&mut style.italic);
        color_row(ui,tr!("settings-lyric-overlay-active"),&mut style.active);
        color_row(ui,tr!("settings-lyric-overlay-inactive"),&mut style.inactive);
        color_row(ui,tr!("settings-lyric-overlay-highlight"),&mut style.highlight);
        color_row(ui,tr!("settings-lyric-overlay-background"),&mut style.background);
        let mut opacity=style.background_opacity as f32;
        number_row(ui,tr!("settings-lyric-overlay-opacity"),&mut opacity,(0.0,100.0,1.0),"%");
        style.background_opacity=opacity.round() as u8;
        color_row(ui,tr!("settings-lyric-overlay-outline"),&mut style.outline_color);
        pages::setting_row_wide(ui,tr!("settings-lyric-overlay-outline"),None,pages::SLIDER_W,|ui|{
            pages::step_slider_home(ui,&mut style.outline,(0.0,4.0,0.25),None,None,|v|format!("{v:.2}"),tr!("settings-lyric-overlay-outline"));
        });
        pages::divider(ui);
        switch_row(ui,tr!("settings-lyric-overlay-shadow"),&mut style.shadow);
        color_row(ui,tr!("settings-lyric-overlay-shadow"),&mut style.shadow_color);
    });
    pages::settings_section(ui,tr!("settings-lyric-overlay-layout"),None,None,|ui|{
        let mut lines=style.lines as f32;
        number_row(ui,tr!("settings-lyric-overlay-lines"),&mut lines,(1.0,5.0,1.0),"");
        style.lines=lines.round() as u8;
        number_row(ui,tr!("settings-lyric-overlay-spacing"),&mut style.spacing,(0.0,24.0,1.0),"");
        number_row(ui,tr!("settings-lyric-overlay-padding"),&mut style.padding,(0.0,48.0,1.0),"");
        pages::setting_row(ui,tr!("settings-lyric-overlay-align"),None,|ui|{
            if let Some(n)=choose(ui,tr!("settings-lyric-overlay-align"),style.align as usize,&["←","↔","→"]){style.align=n as u8;}
        });
        pages::divider(ui);
        pages::setting_row(ui,tr!("settings-lyric-overlay-animation"),None,|ui|{
            if let Some(n)=choose(ui,tr!("settings-lyric-overlay-animation"),style.animation as usize,&[tr!("settings-lyric-overlay-none"),tr!("settings-lyric-overlay-fade"),tr!("settings-lyric-overlay-slide"),"Zoom"]){style.animation=n as u8;}
        });
        pages::divider(ui);
        let mut offset=style.offset_ms as f32;
        number_row(ui,tr!("settings-lyric-overlay-offset"),&mut offset,(-2000.0,2000.0,50.0)," ms");
        style.offset_ms=offset.round() as i32;
        pages::setting_row(ui,"FPS",None,|ui|{
            if let Some(i)=choose(ui,"FPS",match style.fps{15=>0,60=>2,_=>1},&["15","30","60"]){style.fps=[15,30,60][i];}
        });
        pages::divider(ui);
        switch_row(ui,tr!("settings-lyric-overlay-karaoke"),&mut style.karaoke);
        switch_row(ui,tr!("settings-lyric-overlay-hide-paused"),&mut style.hide_paused);
        switch_row(ui,tr!("settings-romanization"),&mut style.show_roman);
        switch_row(ui,tr!("settings-lyric-overlay-meta"),&mut style.show_meta);
        if obs {switch_row(ui,tr!("settings-lyric-overlay-cover"),&mut style.show_cover);}
    });
    style.normalize();
    pages::settings_section(ui,tr!("settings-lyric-overlay-actions"),None,None,|ui|{
        pages::setting_row(ui,tr!("settings-lyric-overlay-export"),None,|ui|{
            if widgets::pill(ui,tr!("settings-lyric-overlay-export"),None,false).clicked()
                && let Some(path)=rfd::FileDialog::new().add_filter("JSON",&["json"]).set_file_name("lyrics-theme.json").save_file() {
                let res=model::export(style).and_then(|text|Ok(std::fs::write(path,text)?));
                *message=res.map_or_else(|e|e.to_string(),|_|tr!("settings-lyric-overlay-saved").to_owned());
            }
        });
        pages::divider(ui);
        pages::setting_row(ui,tr!("settings-lyric-overlay-import"),None,|ui|{
            if widgets::pill(ui,tr!("settings-lyric-overlay-import"),None,false).clicked()
                && let Some(path)=rfd::FileDialog::new().add_filter("JSON",&["json"]).pick_file() {
                let res=(||->anyhow::Result<Style>{use std::io::Read;let mut bytes=Vec::new();std::fs::File::open(path)?.take(16385).read_to_end(&mut bytes)?;model::import(&bytes)})();
                match res{Ok(s)=>{*style=s;*message=tr!("settings-lyric-overlay-loaded").to_owned();},Err(e)=>*message=e.to_string()}
            }
        });
    });
}
pub(super) fn desktop_settings(app: &mut App, ui: &mut Ui) {
    let state=&mut app.lyric_overlay;
    pages::settings_section(ui,tr!("settings-lyric-overlay-title"),None,Some(tr!("settings-lyric-overlay-timed-only")),|ui|{
        pages::setting_row(ui,tr!("settings-lyric-overlay-enable"),Some(tr!("settings-lyric-overlay-enable-plugin")),|ui|{
            ui.add_enabled_ui(state.running && cfg!(windows),|ui|{
                pages::toggle(ui,&mut state.prefs.enabled,tr!("settings-lyric-overlay-enable"));
            });
        });
        pages::divider(ui);
        pages::setting_row(ui,tr!("settings-lyric-overlay-edit-key"),Some(tr!("settings-lyric-overlay-desktop-note")),|ui|{
            if let Some(n)=choose(ui,tr!("settings-lyric-overlay-edit-key"),state.prefs.edit_key as usize,&["Alt","Shift","Ctrl"]){state.prefs.edit_key=n as u8;}
        });
        pages::divider(ui);
        pages::setting_row(ui,tr!("settings-lyric-overlay-reset-position"),None,|ui|{
            if widgets::pill(ui,tr!("settings-lyric-overlay-reset"),None,false).clicked(){state.reset_position();}
        });
    });
    edit_style(ui,&mut state.prefs.desktop,false,&mut state.message);
    if !state.message.is_empty() && !pages::filtering(){widgets::note(ui,&state.message,theme::regular(13.0),theme::text_dim());}
}
pub(super) fn obs_settings(app: &mut App, ui: &mut Ui, plugin_id: &str, legacy_offset: i32) {
    let state=&mut app.lyric_overlay;
    pages::settings_section(ui,tr!("settings-lyric-overlay-title"),None,Some(tr!("settings-lyric-overlay-timed-only")),|ui|{
        pages::setting_row(ui,tr!("settings-lyric-overlay-profile"),None,|ui|{
            if let Some(n)=choose(ui,tr!("settings-lyric-overlay-profile"),state.selected,&["Default","OBS 1","OBS 2","OBS 3"]){state.selected=n;}
        });
        pages::divider(ui);
        let style=&mut state.prefs.obs[state.selected];
        pages::setting_row(ui,tr!("settings-lyric-overlay-custom"),(state.selected==0).then(||tr!("settings-lyric-overlay-legacy")),|ui|{
            let mut custom=style.is_some();
            if pages::toggle(ui,&mut custom,tr!("settings-lyric-overlay-custom")).changed(){
                *style=custom.then(||Style{offset_ms:legacy_offset,..Style::default()});
            }
        });
        pages::divider(ui);
        let url=app.plugins.lyrics_url(plugin_id,state.selected);
        pages::setting_row(ui,tr!("settings-lyric-overlay-copy-url"),if url.is_none(){Some(tr!("settings-lyric-overlay-start-obs"))}else{None},|ui|{
            ui.add_enabled_ui(url.is_some(),|ui|{
                if widgets::pill(ui,tr!("settings-lua-copy"),None,false).clicked() && let Some(url)=url {ui.ctx().copy_text(url);}
            });
        });
    });
    if let Some(style)=&mut state.prefs.obs[state.selected]{
        ui.push_id(state.selected,|ui|edit_style(ui,style,true,&mut state.message));
    }
    if !state.message.is_empty() && !pages::filtering(){widgets::note(ui,&state.message,theme::regular(13.0),theme::text_dim());}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_current_lyric_fits_default_small_window() {
        let ctx=egui::Context::default();
        let mut out=ctx.run_ui(egui::RawInput::default(),|ui|{
            let cue=LyricCue{index:0,start_ms:0,end_ms:3000,text:"A very long line with several more words than will fit on one line at the default font size, including an unbrokenwordunbrokenwordunbrokenword.".into(),parts:vec![],roman:None};
            let style=Style::default();
            let area=egui::vec2(610.0,78.0);
            let fit=fit_line(ui,&style,&cue,true,1000,area,style.size,1.0);
            assert!(!fit.main.elided);
            assert!(fit.height<=area.y+0.1,"{} exceeds {}",fit.height,area.y);
            assert!(fit.main.size().x<=area.x+0.1);
        });
        // No renderer in these layout-only tests; explicitly discard texture work.
        out.textures_delta.clear();
    }
    #[test]
    fn long_original_and_romanization_fit_together() {
        let ctx=egui::Context::default();
        let mut out=ctx.run_ui(egui::RawInput::default(),|ui|{
            let cue=LyricCue{index:0,start_ms:0,end_ms:3000,text:"A long lyric with another long line to check the actual measured height".into(),parts:vec![],
                roman:Some(crate::plugins::overlay::RomanLine{text:"A second reading with several additional words and spaces".into(),parts:vec![]})};
            let style=Style::default();
            let area=egui::vec2(320.0,85.0);
            let fitted=fit_line(ui,&style,&cue,true,1000,area,style.size,1.0);
            assert!(!fitted.main.elided);
            assert!(!fitted.roman.as_ref().unwrap().elided);
            assert!(fitted.height<=area.y+0.1);
        });
        // No renderer in these layout-only tests; explicitly discard texture work.
        out.textures_delta.clear();
    }
    #[test]
    fn every_wrapped_row_and_romanization_share_the_selected_anchor() {
        let ctx=egui::Context::default();
        let mut out=ctx.run_ui(egui::RawInput::default(),|ui|{
            let cue=LyricCue {
                index:0,start_ms:0,end_ms:3000,
                text:"This is a long phrase that wraps across several lines with a short ending.".into(),
                parts:vec![],
                roman:Some(crate::plugins::overlay::RomanLine {
                    text:"Another long reading that also wraps into several rows.".into(),parts:vec![]
                })
            };
            for align in [0,1,2] {
                let style=Style{align,..Style::default()};
                let fit=layout_line(ui,&style,&cue,true,1000,150.0,30.0,1.0);
                for galley in [&fit.main,fit.roman.as_ref().unwrap()] {
                    assert!(galley.rows.len()>1);
                    assert!(!galley.elided);
                    assert!(galley.rows.iter().any(|row|
                        (row.rect_without_leading_space().width()-galley.rows[0].rect_without_leading_space().width()).abs()>2.0));
                    for row in &galley.rows {
                        let rect=row.rect_without_leading_space();
                        let anchor=match align {
                            0=>rect.left(),
                            2=>rect.right(),
                            _=>rect.center().x,
                        };
                        // egui snaps row positions to physical pixels.
                        assert!(anchor.abs()<=1.0,"alignment {align}: row anchor {anchor}");
                    }
                }
            }
        });
        out.textures_delta.clear();
    }
    #[test]
    fn sweep_splits_glyphs_and_respects_word_intervals() {
        let ctx=egui::Context::default();
        let mut out=ctx.run_ui(egui::RawInput::default(),|ui|{
            use crate::plugins::overlay::LyricPart;
            let cue=LyricCue{index:0,start_ms:1000,end_ms:3000,text:"A B".into(),roman:None,parts:vec![
                LyricPart{start_ms:1000,duration_ms:1000,text:"A ".into()},
                LyricPart{start_ms:2000,duration_ms:1000,text:"B".into()},
            ]};
            let style=Style::preset(8);
            let fit=layout_line(ui,&style,&cue,true,1500,400.0,32.0,1.0);
            assert_eq!(fit.main_sweep.len(),2);
            let dim=Color32::GRAY;
            let lit=Color32::WHITE;
            let before=swept_galley(&fit.main,&fit.main_sweep,900,dim,lit);
            let during=swept_galley(&fit.main,&fit.main_sweep,1500,dim,lit);
            let after=swept_galley(&fit.main,&fit.main_sweep,3000,dim,lit);
            let colors=|g:&egui::Galley|g.rows.iter().flat_map(|r|r.visuals.mesh.vertices.iter().map(|v|v.color)).collect::<Vec<_>>();
            assert!(colors(&before).iter().all(|c|*c==dim));
            assert!(colors(&after).iter().all(|c|*c==lit));
            let mixed=colors(&during);
            assert!(mixed.contains(&dim)&&mixed.contains(&lit));
            assert!(during.num_vertices>fit.main.num_vertices);
            assert_eq!(during.rect,fit.main.rect);
            // The second word is still dim even while the first glyph is split.
            let row=&during.rows[0];
            let last=row.glyphs.iter().find(|g|g.chr=='B').unwrap().first_vertex as usize;
            assert_eq!(row.visuals.mesh.vertices[last].color,dim);
        });
        out.textures_delta.clear();
    }
    #[test]
    fn line_sweep_without_word_timings_is_one_span_across_wrapped_rows() {
        let ctx=egui::Context::default();
        let mut out=ctx.run_ui(egui::RawInput::default(),|ui|{
            let cue=LyricCue{index:0,start_ms:0,end_ms:4000,text:"A first line\nA second line".into(),parts:vec![],roman:None};
            let style=Style::preset(9);
            let fit=layout_line(ui,&style,&cue,true,2000,400.0,30.0,1.0);
            assert_eq!(fit.main_sweep.len(),1);
            let g=swept_galley(&fit.main,&fit.main_sweep,2000,Color32::GRAY,Color32::WHITE);
            assert_eq!(g.rows.len(),2);
            assert!(g.rows[0].visuals.mesh.vertices.iter().any(|v|v.color==Color32::WHITE));
            assert!(g.rows[1].visuals.mesh.vertices.iter().any(|v|v.color==Color32::GRAY));
        });
        out.textures_delta.clear();
    }
    #[test]
    fn active_slot_gets_the_largest_share() {
        let r=Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(650.0,180.0));
        let rows=slots(r,&[1,2,3],Some(2),5.0);
        assert!(rows[1].height()>2.0*rows[0].height());
        assert!(rows.last().unwrap().bottom()<=r.bottom()+0.01);
    }
}
