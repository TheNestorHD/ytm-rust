//! Opt-in native desktop window and editor for both overlay destinations.
use super::App;
use crate::lyric_overlay::{self as model, Prefs, Style};
use crate::plugins::overlay::{LyricLine, LyricCue};
use egui::{Color32, Rect, Ui, Vec2};
use std::{sync::{Arc, Mutex}, time::{Duration, Instant}};

#[derive(Default)]
struct Feedback { geometry: Option<[f32; 4]>, close: bool }
pub(super) struct State {
    pub(super) prefs: Prefs,
    feedback: Arc<Mutex<Feedback>>,
    shown: bool,
    selected: usize,
    message: String,
}
impl State {
    pub(super) fn new(json: &str) -> Self {
        Self { prefs: Prefs::load(json), feedback: Default::default(), shown: false, selected: 0, message: String::new() }
    }
    pub(super) fn enabled(&self) -> bool { cfg!(windows) && self.prefs.enabled }
    pub(super) fn toggle(&mut self) { if cfg!(windows) { self.prefs.enabled = !self.prefs.enabled; } }
    pub(super) fn saved(&self) -> String { serde_json::to_string(&self.prefs).unwrap_or_default() }
    pub(super) fn font_for_chrome(&self, editing: bool) -> Option<&str> {
        if self.enabled() || (editing && self.selected == 0) {
            Some(&self.prefs.desktop.font)
        } else if editing && self.selected > 0 {
            self.prefs.obs.get(self.selected - 1).and_then(Option::as_ref).map(|s| s.font.as_str())
        } else { None }
    }
    pub(super) fn apply(&mut self, command: model::Command) {
        use model::Command;
        match command {
            Command::Show if cfg!(windows) => self.prefs.enabled = true,
            Command::Hide => self.prefs.enabled = false,
            Command::Toggle => self.toggle(),
            Command::Theme(id) => self.prefs.desktop.select_preset(id),
            Command::Profile(id) => {
                if let Some(style) = self.prefs.obs.get(usize::from(id)).and_then(Option::as_ref) {
                    self.prefs.desktop = style.clone();
                } else {
                    log::warn!("desktop lyrics: profile {id} has no custom style");
                }
            }
            _ => {}
        }
    }
}
pub(super) fn tick(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.lyric_overlay;
    {
        let mut feedback = s.feedback.lock().unwrap_or_else(|e| e.into_inner());
        if feedback.close { s.prefs.enabled = false; feedback.close = false; }
        if let Some(g) = feedback.geometry.take() { s.prefs.geometry = Some(g); }
    }
    if s.enabled() || s.shown {
        if ctx.input(|i| i.viewport().visible() == Some(false)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}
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
#[cfg(windows)]
fn edit_held(key: u8) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
    let key = match key { 1 => VK_SHIFT, 2 => VK_CONTROL, _ => VK_MENU };
    (unsafe { GetAsyncKeyState(i32::from(key.0)) }) < 0
}
#[cfg(not(windows))]
fn edit_held(_key: u8) -> bool { false }

pub(super) fn popout(app: &mut App, ctx: &egui::Context) {
    let style = &app.lyric_overlay.prefs.desktop;
    let playing = app.playing() && !app.buffering;
    let valid = app.lyric_overlay.enabled() && !ctx.embed_viewports()
        && (!style.hide_paused || playing) && !app.buffering;
    let Some(timeline) = valid.then(|| timed(app, style.offset_ms)).flatten() else {
        app.lyric_overlay.shown = false;
        return;
    };
    let style = style.clone();
    let key = app.lyric_overlay.prefs.edit_key;
    let feedback = app.lyric_overlay.feedback.clone();
    let meta = if style.show_meta {
        app.playing_track().map(|t| format!("{} — {}", t.title, t.artist_line())).unwrap_or_default()
    } else { String::new() };
    let anchor = Instant::now();
    let speed = app.audio.status.speed().clamp(0.1, 4.0);
    let mut builder = egui::ViewportBuilder::default().with_title("ytm-rs lyrics")
        .with_decorations(false).with_transparent(true).with_always_on_top()
        .with_taskbar(false).with_active(false).with_mouse_passthrough(!edit_held(key))
        .with_resizable(true).with_min_inner_size([180.0, 60.0]).with_inner_size([650.0, 180.0]);
    if let Some([x, y, w, h]) = app.lyric_overlay.prefs.geometry {
        builder = builder.with_position([x, y]).with_inner_size([w, h]);
    }
    app.lyric_overlay.shown = true;
    ctx.show_viewport_deferred(egui::ViewportId::from_hash_of("desktop-lyrics"), builder, move |ui, class| {
        if class == egui::ViewportClass::EmbeddedWindow { return; }
        let ctx = ui.ctx().clone();
        let editing = edit_held(key);
        let id = egui::Id::unique("desktop-lyrics-editing");
        if ctx.data(|d| d.get_temp::<bool>(id)) != Some(editing) {
            ctx.data_mut(|d| d.insert_temp(id, editing));
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(!editing));
        }
        let elapsed = if playing { (anchor.elapsed().as_secs_f32().min(0.5) * speed * 1000.0) as i32 } else { 0 };
        let time = timeline.clock_ms.saturating_add(elapsed);
        let rect = ctx.content_rect();
        paint(ui, rect, &style, &timeline, time, &meta);
        let (outer, inner, close) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect, i.viewport().close_requested()));
        if let (Some(o), Some(i)) = (outer, inner) {
            let g = [o.min.x, o.min.y, i.width(), i.height()];
            if g.iter().all(|v| v.is_finite()) && g[2] >= 180.0 && g[3] >= 60.0 {
                feedback.lock().unwrap_or_else(|e| e.into_inner()).geometry = Some(g);
            }
        }
        if close {
            feedback.lock().unwrap_or_else(|e| e.into_inner()).close = true;
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        if editing {
            let painter = ui.painter();
            painter.rect_stroke(rect.shrink(1.0), 2.0, egui::Stroke::new(1.5, Color32::LIGHT_BLUE), egui::StrokeKind::Inside);
            let bar = Rect::from_min_size(rect.min, egui::vec2(rect.width(), 23.0));
            painter.rect_filled(bar, 0.0, Color32::from_rgb(34, 54, 83));
            painter.text(bar.center(), egui::Align2::CENTER_CENTER, tr!("settings-lyric-overlay-move"), egui::FontId::proportional(12.0), Color32::WHITE);
            let drag = ui.interact(bar, egui::Id::unique("lyrics-drag"), egui::Sense::click_and_drag());
            if drag.hovered() && ctx.input(|i| i.pointer.primary_pressed()) { ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); }
            let grip = Rect::from_min_max(rect.max - Vec2::splat(21.0), rect.max);
            ui.painter().rect_filled(grip, 2.0, Color32::LIGHT_BLUE);
            let resize = ui.interact(grip, egui::Id::unique("lyrics-resize"), egui::Sense::click_and_drag());
            if resize.hovered() && ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(egui::viewport::ResizeDirection::SouthEast));
            }
            if let Some(credit) = &timeline.credit {
                let r = Rect::from_min_size(rect.left_bottom() - egui::vec2(0.0, 20.0), egui::vec2(100.0, 20.0));
                if ui.interact(r, egui::Id::unique("lyrics-credit"), egui::Sense::click()).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(credit.url.clone()));
                }
                if let Some((_, url)) = &credit.submitter {
                    if ui.interact(r.translate(egui::vec2(100.0, 0.0)), egui::Id::unique("lyrics-contributor"), egui::Sense::click()).clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(url.clone()));
                    }
                }
            }
        }
        let delay = if playing && (style.karaoke || style.animation != 0) { 1000 / u64::from(style.fps) } else { 66 };
        ctx.request_repaint_after(Duration::from_millis(delay));
    });
}
fn rgb(c: [u8;3]) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }
fn rgba(c: [u8;3], a: u8) -> Color32 { Color32::from_rgba_unmultiplied(c[0], c[1], c[2], a) }
fn draw_line(ui: &Ui, rect: Rect, style: &Style, cue: &LyricCue, current: bool, time: i32) {
    let base = if current { rgb(style.active) } else { rgb(style.inactive) };
    let phase = if current && style.animation != 0 { (time.saturating_sub(cue.start_ms) as f32 / 250.0).clamp(0.0, 1.0) } else { 1.0 };
    let scale = if current { if style.animation == 3 { 0.88 + 0.12 * phase } else { 1.0 } } else { 0.73 };
    let size = (style.size * scale).min(rect.height() * if style.show_roman && cue.roman.is_some() { 0.58 } else { 0.88 }).max(8.0);
    let font = crate::theme::overlay_font_for(&style.font, style.bold, size, &cue.text);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = rect.width().max(1.0);
    job.wrap.max_rows = 2;
    let fmt = |color| egui::TextFormat { font_id: font.clone(), color, italics: style.italic, ..Default::default() };
    if current && style.karaoke && !cue.parts.is_empty() {
        for part in &cue.parts { job.append(&part.text, 0.0, fmt(if time >= part.start_ms { rgb(style.highlight) } else { base })); }
    } else { job.append(&cue.text, 0.0, fmt(base)); }
    let painter = ui.painter().with_clip_rect(rect);
    let galley = painter.layout_job(job);
    let roman = cue.roman.as_ref().filter(|_| style.show_roman).map(|r| painter.layout(r.text.clone(), crate::theme::overlay_font_for(&style.font, false, size*0.5, &r.text), base, rect.width().max(1.0)));
    let height = galley.size().y + roman.as_ref().map_or(0.0, |r| r.size().y);
    let left = |w: f32| match style.align { 0 => rect.left(), 2 => rect.right()-w, _ => rect.center().x-w/2.0 };
    let mut at = egui::pos2(left(galley.size().x), rect.center().y-height/2.0);
    if current && style.animation == 2 { at.y += (1.0-phase)*10.0; }
    let opacity = if current && style.animation == 1 { phase } else { 1.0 };
    if style.shadow {
        painter.galley_with_override_text_color(at+egui::vec2(1.5,2.5), galley.clone(), rgba(style.shadow_color,(opacity*190.0) as u8));
    }
    if style.outline > 0.0 {
        for (x,y) in [(-1.0,0.0),(1.0,0.0),(0.0,-1.0),(0.0,1.0)] {
            painter.galley_with_override_text_color(at+egui::vec2(x,y)*style.outline, galley.clone(), rgba(style.outline_color,(opacity*255.0) as u8));
        }
    }
    if opacity < 1.0 && !style.karaoke { painter.galley_with_override_text_color(at,galley.clone(),base.gamma_multiply(opacity)); }
    else { painter.galley(at,galley.clone(),base); }
    if let Some(roman) = roman { painter.galley(egui::pos2(left(roman.size().x),at.y+galley.size().y),roman,base); }
}
fn paint(ui: &Ui, rect: Rect, style: &Style, timeline: &LyricLine, time: i32, meta: &str) {
    let starts: Vec<_> = timeline.lines.iter().map(|l| (l.start_ms,l.end_ms)).collect();
    let (indices, active) = model::visible_indices(&starts,time,style.lines);
    if indices.is_empty() { return; }
    let painter = ui.painter();
    if style.background_opacity != 0 { painter.rect_filled(rect,8.0,rgba(style.background,(u16::from(style.background_opacity)*255/100) as u8)); }
    let mut area = rect.shrink(style.padding.min(rect.width().min(rect.height())*0.2));
    if !meta.is_empty() {
        painter.text(egui::pos2(area.center().x,area.top()),egui::Align2::CENTER_TOP,meta,egui::FontId::proportional(13.0),rgb(style.inactive));
        area.min.y += 18.0;
    }
    if let Some(c) = &timeline.credit {
        let text = c.submitter.as_ref().map_or_else(|| c.label.to_owned(),|(name,_)|format!("{} · {}",c.label,name));
        painter.text(egui::pos2(area.left(),area.bottom()),egui::Align2::LEFT_BOTTOM,text,egui::FontId::proportional(11.0),rgb(style.inactive));
        area.max.y -= 15.0;
    }
    let count=indices.len() as f32;
    let spacing=style.spacing.min(area.height().max(1.0)/(count*3.0));
    let height=((area.height()-spacing*(count-1.0))/count).max(1.0);
    for (slot,i) in indices.into_iter().enumerate() {
        let top=area.top()+slot as f32*(height+spacing);
        draw_line(ui,Rect::from_min_size(egui::pos2(area.left(),top),egui::vec2(area.width(),height)),style,&timeline.lines[i],Some(i)==active,time);
    }
}
fn preset_name(n: u8) -> &'static str {
    match n {
        0 => tr!("settings-lyric-overlay-minimal"), 2 => "Karaoke",
        3 => tr!("settings-lyric-overlay-cinema"), 4 => "Glass",
        5 => tr!("settings-lyric-overlay-neon"), 6 => "Retro", 7 => "Editorial",
        _ => tr!("settings-lyric-overlay-dynamic"),
    }
}
fn edit_style(ui: &mut Ui, style: &mut Style, obs: bool, message: &mut String) {
    let mut preset=style.preset;
    egui::ComboBox::from_id_salt("lyrics-preset").selected_text(preset_name(preset)).show_ui(ui,|ui|{
        for id in 0..model::PRESETS { ui.selectable_value(&mut preset,id,preset_name(id)); }
    });
    if preset!=style.preset || ui.button(tr!("settings-lyric-overlay-reset")).clicked() { style.select_preset(preset); }
    egui::ComboBox::from_id_salt("lyrics-font").selected_text(&style.font).show_ui(ui,|ui|{
        for font in ["Inter","DM Sans","Google Sans","Figtree","Instrument Sans","Arial","Georgia","Courier New","Segoe UI"] {
            ui.selectable_value(&mut style.font,font.to_owned(),font);
        }
        let ctx=ui.ctx().clone();
        if let Some(fonts)=crate::theme::installed_fonts(move||ctx.request_repaint()){
            egui::ScrollArea::vertical().max_height(220.0).show(ui,|ui|{
                for font in fonts { ui.selectable_value(&mut style.font,font.name.clone(),&font.name); }
            });
        }
    });
    ui.add(egui::Slider::new(&mut style.size,12.0..=96.0).text(tr!("settings-lyric-overlay-size")));
    ui.horizontal(|ui|{ui.checkbox(&mut style.bold,tr!("settings-lyric-overlay-bold"));ui.checkbox(&mut style.italic,tr!("settings-lyric-overlay-italic"));});
    for (color,label) in [
        (&mut style.active,tr!("settings-lyric-overlay-active")),(&mut style.inactive,tr!("settings-lyric-overlay-inactive")),
        (&mut style.highlight,tr!("settings-lyric-overlay-highlight")),(&mut style.background,tr!("settings-lyric-overlay-background")),
        (&mut style.outline_color,tr!("settings-lyric-overlay-outline")),(&mut style.shadow_color,tr!("settings-lyric-overlay-shadow")),
    ] { ui.horizontal(|ui| { ui.color_edit_button_srgb(color);ui.label(label); }); }
    ui.add(egui::Slider::new(&mut style.background_opacity,0..=100).suffix("%").text(tr!("settings-lyric-overlay-opacity")));
    ui.add(egui::Slider::new(&mut style.outline,0.0..=4.0).text(tr!("settings-lyric-overlay-outline")));
    ui.checkbox(&mut style.shadow,tr!("settings-lyric-overlay-shadow"));
    ui.add(egui::Slider::new(&mut style.lines,1..=5).text(tr!("settings-lyric-overlay-lines")));
    ui.add(egui::Slider::new(&mut style.spacing,0.0..=24.0).text(tr!("settings-lyric-overlay-spacing")));
    ui.add(egui::Slider::new(&mut style.padding,0.0..=48.0).text(tr!("settings-lyric-overlay-padding")));
    ui.horizontal(|ui|{ ui.label(tr!("settings-lyric-overlay-align"));for (id,text) in [(0,"←"),(1,"↔"),(2,"→")]{ui.selectable_value(&mut style.align,id,text);} });
    ui.horizontal_wrapped(|ui|{
        ui.label(tr!("settings-lyric-overlay-animation"));
        for (id,text) in [(0,tr!("settings-lyric-overlay-none")),(1,tr!("settings-lyric-overlay-fade")),(2,tr!("settings-lyric-overlay-slide")),(3,"Zoom")] {ui.selectable_value(&mut style.animation,id,text);}
    });
    ui.add(egui::Slider::new(&mut style.offset_ms,-2000..=2000).step_by(50.0).suffix(" ms").text(tr!("settings-lyric-overlay-offset")));
    ui.horizontal(|ui|{ui.label("FPS");for fps in [15,30,60]{ui.selectable_value(&mut style.fps,fps,fps.to_string());}});
    ui.checkbox(&mut style.karaoke,tr!("settings-lyric-overlay-karaoke"));
    ui.checkbox(&mut style.hide_paused,tr!("settings-lyric-overlay-hide-paused"));
    ui.checkbox(&mut style.show_roman,tr!("settings-romanization"));
    ui.checkbox(&mut style.show_meta,tr!("settings-lyric-overlay-meta"));
    if obs { ui.checkbox(&mut style.show_cover,tr!("settings-lyric-overlay-cover")); }
    style.normalize();
    let (rect,_)=ui.allocate_exact_size(egui::vec2(ui.available_width().min(560.0),150.0),egui::Sense::hover());
    ui.painter().rect_filled(rect,6.0,Color32::from_rgb(49,58,74));
    let lines=[(0,tr!("settings-lyric-overlay-preview-a")),(2000,tr!("settings-lyric-overlay-preview-b")),(4000,tr!("settings-lyric-overlay-preview-c"))]
        .into_iter().enumerate().map(|(index,(start_ms,text))|LyricCue{index,start_ms,end_ms:start_ms+2000,text:text.to_owned(),parts:Vec::new(),roman:None}).collect();
    let preview=LyricLine{key:"preview".into(),clock_ms:2500,advance_ms:0,lines,credit:None};
    paint(ui,rect,style,&preview,2500,if style.show_meta{"ytm-rs"}else{""});
    ui.horizontal(|ui|{
        if ui.button(tr!("settings-lyric-overlay-export")).clicked()
            && let Some(path)=rfd::FileDialog::new().add_filter("JSON",&["json"]).set_file_name("lyrics-theme.json").save_file() {
            let res=model::export(style).and_then(|text|Ok(std::fs::write(path,text)?));
            *message=res.map_or_else(|e|e.to_string(),|_|tr!("settings-lyric-overlay-saved").to_owned());
        }
        if ui.button(tr!("settings-lyric-overlay-import")).clicked()
            && let Some(path)=rfd::FileDialog::new().add_filter("JSON",&["json"]).pick_file() {
            let res=(||->anyhow::Result<Style>{use std::io::Read;let mut bytes=Vec::new();std::fs::File::open(path)?.take(16385).read_to_end(&mut bytes)?;model::import(&bytes)})();
            match res{Ok(s)=>{*style=s;*message=tr!("settings-lyric-overlay-loaded").to_owned();},Err(e)=>*message=e.to_string()}
        }
    });
}
pub(super) fn settings(app: &mut App, ui: &mut Ui) {
    ui.collapsing(tr!("settings-lyric-overlay-title"),|ui|{
        let state=&mut app.lyric_overlay;
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut state.selected,0,tr!("settings-lyric-overlay-desktop"));
            ui.selectable_value(&mut state.selected,1,"OBS · Default");
            for n in 1..model::PROFILES {ui.selectable_value(&mut state.selected,n+1,format!("OBS · {n}"));}
        });
        let selected=state.selected;
        ui.push_id(("lyrics-profile",selected),|ui|{
            if selected==0 {
                ui.add_enabled_ui(cfg!(windows),|ui|{
                    ui.checkbox(&mut state.prefs.enabled,tr!("settings-lyric-overlay-enable"));
                    ui.horizontal(|ui|{ui.label(tr!("settings-lyric-overlay-edit-key"));for (i,k) in ["Alt","Shift","Ctrl"].into_iter().enumerate(){ui.selectable_value(&mut state.prefs.edit_key,i as u8,k);}});
                    if ui.button(tr!("settings-lyric-overlay-reset-position")).clicked(){
                        state.prefs.geometry=Some([80.0,80.0,650.0,180.0]);
                        state.feedback.lock().unwrap_or_else(|e|e.into_inner()).geometry=None;
                        let id=egui::ViewportId::from_hash_of("desktop-lyrics");
                        ui.ctx().send_viewport_cmd_to(id,egui::ViewportCommand::OuterPosition(egui::pos2(80.0,80.0)));
                        ui.ctx().send_viewport_cmd_to(id,egui::ViewportCommand::InnerSize(egui::vec2(650.0,180.0)));
                    }
                    ui.label(tr!("settings-lyric-overlay-desktop-note"));
                    edit_style(ui,&mut state.prefs.desktop,false,&mut state.message);
                });
            } else {
                let n=selected-1;
                let style=&mut state.prefs.obs[n];
                let mut custom=style.is_some();
                if ui.checkbox(&mut custom,tr!("settings-lyric-overlay-custom")).changed(){*style=custom.then(Style::default);}
                if let Some(style)=style {edit_style(ui,style,true,&mut state.message);}
                if n==0 && !custom {ui.label(tr!("settings-lyric-overlay-legacy"));}
                if let Some(url)=app.plugins.lyrics_url(n){
                    if ui.button(tr!("settings-lyric-overlay-copy-url")).clicked(){ui.ctx().copy_text(url);}
                }else{ui.label(tr!("settings-lyric-overlay-start-obs"));}
            }
            if !state.message.is_empty(){ui.label(&state.message);}
            ui.label(tr!("settings-lyric-overlay-timed-only"));
        });
    });
}
