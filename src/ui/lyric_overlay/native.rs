//! A small CPU painter for the desktop plugin. A layered Win32 window composites
//! premultiplied BGRA pixels independently of the player's OpenGL/Vulkan surface.
//! Only the overlay's egui meshes and font atlas are rasterized here.
use super::{Feedback, Frame, paint, model};
use egui::{Color32, Pos2, Rect, Vec2, TextureId};
use egui::epaint::{ClippedPrimitive, ImageData, Mesh, Primitive, Vertex};
use std::{collections::{HashMap, hash_map::DefaultHasher}, hash::{Hash, Hasher}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, thread, time::Duration};
use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, HWND, HINSTANCE, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::Gdi::{BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, GetMonitorInfoW, MONITORINFO, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, SelectObject},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext},
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_MENU, VK_SHIFT},
            WindowsAndMessaging::*,
        },
    },
};

type Latest = Arc<Mutex<Option<Arc<Frame>>>>;
pub(super) struct Controller {
    latest: Latest,
    stop: Arc<AtomicBool>,
    wake: crossbeam_channel::Sender<()>,
    _thread: thread::JoinHandle<()>,
}
impl Controller {
    pub(super) fn new(feedback: Arc<Mutex<Feedback>>, ctx: egui::Context) -> anyhow::Result<Self> {
        let latest: Latest = Default::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (wake, rx) = crossbeam_channel::bounded(1);
        let (frames, stopped) = (latest.clone(), stop.clone());
        let worker = thread::Builder::new().name("desktop-lyrics".into()).spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&frames,&stopped,&rx,&feedback,&ctx)));
            let error = match result {
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(format!("Desktop Lyrics: {e:#}")),
                Err(_) => Some("Desktop Lyrics: software painter stopped unexpectedly".into()),
            };
            if let Some(error) = error.filter(|_| !stopped.load(Ordering::Relaxed)) {
                log::error!("{error}");
                feedback.lock().unwrap_or_else(|e|e.into_inner()).error=Some(error);
                ctx.request_repaint();
            }
        })?;
        Ok(Self { latest, stop, wake, _thread: worker })
    }
    pub(super) fn submit(&self, frame: Option<Frame>) {
        *self.latest.lock().unwrap_or_else(|e|e.into_inner())=frame.map(Arc::new);
        let _=self.wake.try_send(());
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.stop.store(true,Ordering::Relaxed);
        let _=self.wake.try_send(());
        // The worker owns its HWND and DIB and cleans them up on its own thread.
    }
}
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => LRESULT(0), // visibility is managed by the plugin
        _ => unsafe { DefWindowProcW(hwnd,msg,wp,lp) },
    }
}
fn monitor_bounds(p: POINT) -> [i32;4] {
    let mut info=MONITORINFO{cbSize:std::mem::size_of::<MONITORINFO>() as u32,..Default::default()};
    if unsafe { GetMonitorInfoW(MonitorFromPoint(p,MONITOR_DEFAULTTONEAREST),&mut info).as_bool() } {
        let r=info.rcWork;
        [r.left,r.top,r.right,r.bottom]
    } else { [0,0,1920,1080] }
}
fn cursor() -> POINT {
    let mut p=POINT::default();
    let _=unsafe { GetCursorPos(&mut p) };
    p
}
fn edit_held(key: u8) -> bool {
    let key=match key { 1=>VK_SHIFT,2=>VK_CONTROL,_=>VK_MENU };
    (unsafe{GetAsyncKeyState(i32::from(key.0))})<0
}
fn geometry(saved: Option<[f32;4]>) -> [i32;4] {
    if let Some(g)=saved {
        let mut g=g.map(|v|v.round() as i32);
        g[2]=g[2].clamp(320,4000);
        g[3]=g[3].clamp(100,900.min(3_000_000/g[2]));
        let work=monitor_bounds(POINT{x:g[0]+g[2]/2,y:g[1]+g[3]/2});
        g[0]=g[0].clamp(work[0]-g[2]+80,(work[2]-80).max(work[0]));
        g[1]=g[1].clamp(work[1],(work[3]-60).max(work[1]));
        return g;
    }
    let w=monitor_bounds(cursor());
    let width=900.min((w[2]-w[0]-40).max(320));
    let height=220.min((w[3]-w[1]-40).max(100));
    [w[0]+(w[2]-w[0]-width)/2,w[3]-height-70,width,height]
}
struct Window(HWND);
impl Window {
    fn new(g: [i32;4]) -> anyhow::Result<Self> {
        static REGISTERED: Mutex<bool> = Mutex::new(false);
        unsafe {
            let instance=HINSTANCE(GetModuleHandleW(None)?.0);
            let mut registered=REGISTERED.lock().unwrap_or_else(|e|e.into_inner());
            if !*registered {
                let class=WNDCLASSW{lpfnWndProc:Some(wndproc),hInstance:instance,lpszClassName:w!("ytm-rs.desktop.lyrics.alpha"),..Default::default()};
                anyhow::ensure!(RegisterClassW(&class)!=0,"cannot register desktop lyrics window");
                *registered=true;
            }
            let hwnd=CreateWindowExW(WS_EX_LAYERED|WS_EX_TRANSPARENT|WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST,
                w!("ytm-rs.desktop.lyrics.alpha"),w!("ytm-rs lyrics"),WS_POPUP,
                g[0],g[1],g[2],g[3],None,None,Some(instance),None)?;
            Ok(Self(hwnd))
        }
    }
    fn edit(&self, editing: bool) {
        unsafe {
            let style=GetWindowLongW(self.0,GWL_EXSTYLE);
            let transparent=WS_EX_TRANSPARENT.0 as i32;
            let new=if editing {style & !transparent}else{style|transparent};
            if style!=new {SetWindowLongW(self.0,GWL_EXSTYLE,new);}
        }
    }
    fn position(&self,g:[i32;4]) -> anyhow::Result<()> {
        unsafe { SetWindowPos(self.0,Some(HWND_TOPMOST),g[0],g[1],g[2],g[3],SWP_NOACTIVATE) }?;
        Ok(())
    }
    fn show(&self) { let _=unsafe{ShowWindow(self.0,SW_SHOWNOACTIVATE)}; }
}
impl Drop for Window { fn drop(&mut self){let _=unsafe{DestroyWindow(self.0)};} }

struct Surface {
    dc:HDC, bitmap:HBITMAP, previous:HGDIOBJ, bits:*mut u8, size:[usize;2],
}
impl Surface {
    fn new(size:[usize;2])->anyhow::Result<Self>{
        let [w,h]=size;
        anyhow::ensure!(w>0&&h>0&&w*h<=3_000_000,"invalid desktop overlay size");
        unsafe {
            let dc=CreateCompatibleDC(None);
            anyhow::ensure!(!dc.0.is_null(),"cannot allocate desktop overlay DC");
            let info=BITMAPINFO{bmiHeader:BITMAPINFOHEADER{biSize:std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth:w as i32,biHeight:-(h as i32),biPlanes:1,biBitCount:32,biCompression:BI_RGB.0,..Default::default()},..Default::default()};
            let mut bits=std::ptr::null_mut();
            let bitmap=match CreateDIBSection(Some(dc),&info,DIB_RGB_COLORS,&mut bits,None,0){
                Ok(v)=>v,Err(e)=>{let _=DeleteDC(dc);return Err(e.into());}
            };
            let previous=SelectObject(dc,HGDIOBJ(bitmap.0));
            if bits.is_null()||previous.0.is_null()||previous.0 as isize == -1 {
                if !previous.0.is_null() && previous.0 as isize != -1 { SelectObject(dc,previous); }
                let _=DeleteObject(HGDIOBJ(bitmap.0));let _=DeleteDC(dc);
                anyhow::bail!("cannot select desktop overlay DIB");
            }
            Ok(Self{dc,bitmap,previous,bits:bits.cast(),size})
        }
    }
    fn pixels(&mut self)->&mut [u8]{
        // The top-down 32-bpp DIB has precisely width*height*4 bytes.
        unsafe{std::slice::from_raw_parts_mut(self.bits,self.size[0]*self.size[1]*4)}
    }
    fn present(&self,win:&Window,g:[i32;4])->anyhow::Result<()>{
        let dst=POINT{x:g[0],y:g[1]};
        let src=POINT::default();
        let size=SIZE{cx:g[2],cy:g[3]};
        let blend=BLENDFUNCTION{BlendOp:0,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:1};
        unsafe{UpdateLayeredWindow(win.0,None,Some(&dst),Some(&size),Some(self.dc),Some(&src),COLORREF(0),Some(&blend),ULW_ALPHA)}?;
        Ok(())
    }
}
impl Drop for Surface {
    fn drop(&mut self){unsafe{SelectObject(self.dc,self.previous);let _=DeleteObject(HGDIOBJ(self.bitmap.0));let _=DeleteDC(self.dc);}}
}
#[derive(Default)]
struct Software {
    ctx:egui::Context,
    textures:HashMap<TextureId,egui::ColorImage>,
    generation:Option<u32>,
}
impl Software {
    fn render(&mut self,surface:&mut Surface,f:&Frame,dpi:f32,time:i32,editing:bool){
        if self.generation!=Some(f.font_generation){
            if let Some(fonts)=&f.fonts{self.ctx.set_fonts((**fonts).clone());}
            self.generation=Some(f.font_generation);
        }
        let [w,h]=surface.size;
        let rect=Rect::from_min_size(Pos2::ZERO,egui::vec2(w as f32/dpi,h as f32/dpi));
        let mut raw=egui::RawInput{screen_rect:Some(rect),..Default::default()};
        if let Some(v)=raw.viewports.get_mut(&egui::ViewportId::ROOT){v.native_pixels_per_point=Some(dpi);}
        let mut out=self.ctx.run_ui(raw,|ui|{
            paint(ui,rect,&f.style,&f.timeline,time,&f.meta);
            if editing {
                let p=ui.painter();
                p.rect_stroke(rect.shrink(1.0),4.0,egui::Stroke::new(1.5,Color32::from_rgb(107,182,255)),egui::StrokeKind::Inside);
                let bar=Rect::from_min_size(rect.min,egui::vec2(rect.width(),22.0));
                p.rect_filled(bar,0.0,Color32::from_rgba_unmultiplied(27,40,57,220));
                p.text(bar.center(),egui::Align2::CENTER_CENTER,tr!("settings-lyric-overlay-move"),egui::FontId::proportional(11.0),Color32::WHITE);
                p.rect_filled(Rect::from_min_max(rect.max-Vec2::splat(20.0),rect.max),3.0,Color32::from_rgb(107,182,255));
            }
        });
        // Consume deltas in place: TexturesDelta checks for unapplied work in Drop.
        for (id,deltas) in out.textures_delta.set.drain() {
            for delta in deltas {
                let ImageData::Color(image)=delta.image;
                if let Some([x,y])=delta.pos {
                    if let Some(target)=self.textures.get_mut(&id){
                        let [dw,dh]=image.size;
                        if x+dw<=target.size[0]&&y+dh<=target.size[1]{
                            for row in 0..dh {
                                let at=(y+row)*target.size[0]+x;
                                target.pixels[at..at+dw].copy_from_slice(&image.pixels[row*dw..(row+1)*dw]);
                            }
                        }
                    }
                }else{self.textures.insert(id,(*image).clone());}
            }
        }
        let primitives=self.ctx.tessellate(out.shapes,out.pixels_per_point);
        let pixels=surface.pixels();
        pixels.fill(0); // every untouched pixel has exactly zero alpha
        for ClippedPrimitive{clip_rect,primitive} in primitives {
            if let Primitive::Mesh(mesh)=primitive {
                if let Some(texture)=self.textures.get(&mesh.texture_id) {
                    raster(pixels,[w,h],out.pixels_per_point,clip_rect,&mesh,texture);
                }
            }
        }
        for id in out.textures_delta.free.drain() {self.textures.remove(&id);}
    }
}
fn edge(a:Pos2,b:Pos2,p:Pos2)->f32{(b.x-a.x)*(p.y-a.y)-(b.y-a.y)*(p.x-a.x)}
fn top_left(a:Pos2,b:Pos2)->bool{b.y<a.y||(b.y==a.y&&b.x>a.x)}
fn inside(v:f32,a:Pos2,b:Pos2)->bool{v>0.0||(v==0.0&&top_left(a,b))}
fn sample(texture:&egui::ColorImage,u:f32,v:f32)->[f32;4]{
    let [w,h]=texture.size;
    let x=(u*w as f32-0.5).clamp(0.0,(w-1) as f32);
    let y=(v*h as f32-0.5).clamp(0.0,(h-1) as f32);
    let (x0,y0)=(x.floor() as usize,y.floor() as usize);
    let (x1,y1)=((x0+1).min(w-1),(y0+1).min(h-1));
    let (fx,fy)=(x-x0 as f32,y-y0 as f32);
    let a=texture.pixels[y0*w+x0].to_array();
    let b=texture.pixels[y0*w+x1].to_array();
    let c=texture.pixels[y1*w+x0].to_array();
    let d=texture.pixels[y1*w+x1].to_array();
    std::array::from_fn(|k| {
        (a[k] as f32*(1.0-fx)+b[k] as f32*fx)*(1.0-fy)
        +(c[k] as f32*(1.0-fx)+d[k] as f32*fx)*fy
    })
}
fn blend(dst:&mut [u8],src:[f32;4]){
    let alpha=src[3].round().clamp(0.0,255.0) as u32;
    let inv=255-alpha;
    // Source is premultiplied; DWM expects BGRA, not RGBA.
    for (i,k) in [2,1,0,3].into_iter().enumerate(){
        let s=src[k].round().clamp(0.0,alpha as f32) as u32;
        dst[i]=(s+(u32::from(dst[i])*inv+127)/255).min(255) as u8;
    }
}
fn raster(dst:&mut [u8],size:[usize;2],scale:f32,clip:Rect,mesh:&Mesh,texture:&egui::ColorImage){
    if texture.size.contains(&0){return;}
    let [w,h]=size;
    let clip=Rect::from_min_max(clip.min*scale,clip.max*scale);
    for tri in mesh.indices.chunks_exact(3) {
        let Some(&a)=mesh.vertices.get(tri[0] as usize)else{continue};
        let Some(&b)=mesh.vertices.get(tri[1] as usize)else{continue};
        let Some(&c)=mesh.vertices.get(tri[2] as usize)else{continue};
        let mut v=[a,b,c];
        for vertex in &mut v{vertex.pos=vertex.pos*scale;}
        let mut area=edge(v[0].pos,v[1].pos,v[2].pos);
        if area.abs()<0.0001||!area.is_finite(){continue;}
        if area<0.0{v.swap(1,2);area=-area;}
        let [a,b,c]:[Vertex;3]=v;
        let min=a.pos.min(b.pos).min(c.pos).max(clip.min);
        let max=a.pos.max(b.pos).max(c.pos).min(clip.max);
        let (x0,y0)=(min.x.floor().clamp(0.0,w as f32) as usize,min.y.floor().clamp(0.0,h as f32) as usize);
        let (x1,y1)=(max.x.ceil().clamp(0.0,w as f32) as usize,max.y.ceil().clamp(0.0,h as f32) as usize);
        let ca=a.color.to_array();let cb=b.color.to_array();let cc=c.color.to_array();
        for y in y0..y1 {
            for x in x0..x1 {
                let p=egui::pos2(x as f32+0.5,y as f32+0.5);
                if !clip.contains(p){continue;}
                let ea=edge(b.pos,c.pos,p);let eb=edge(c.pos,a.pos,p);let ec=edge(a.pos,b.pos,p);
                if !inside(ea,b.pos,c.pos)||!inside(eb,c.pos,a.pos)||!inside(ec,a.pos,b.pos){continue;}
                let (aa,bb,ccw)=(ea/area,eb/area,ec/area);
                let u=a.uv.x*aa+b.uv.x*bb+c.uv.x*ccw;
                let v=a.uv.y*aa+b.uv.y*bb+c.uv.y*ccw;
                let tex=sample(texture,u,v);
                let src=std::array::from_fn(|k|(ca[k] as f32*aa+cb[k] as f32*bb+cc[k] as f32*ccw)*tex[k]/255.0);
                let at=(y*w+x)*4;
                blend(&mut dst[at..at+4],src);
            }
        }
    }
}
fn stamp(f:&Frame,time:i32)->u64{
    let mut h=DefaultHasher::new();
    f.timeline.key.hash(&mut h);
    f.meta.hash(&mut h);
    let cues:Vec<_>=f.timeline.lines.iter().map(|c|(c.start_ms,c.end_ms)).collect();
    let (indices,active)=model::visible_indices(&cues,time,f.style.lines);
    indices.hash(&mut h);active.hash(&mut h);
    for i in indices{
        let c=&f.timeline.lines[i];
        c.index.hash(&mut h);c.text.hash(&mut h);
        if let Some(r)=&c.roman{r.text.hash(&mut h);}
        if Some(i)==active {
            if f.style.karaoke {
                // Fraction, not merely the word's start bit. This invalidates the
                // cached DIB through the sweep but not once its pixels stop changing.
                let hash_parts=|parts:&[crate::plugins::overlay::LyricPart],h:&mut DefaultHasher|{
                    if parts.is_empty() {
                        model::sweep_step(time,c.start_ms,c.end_ms.saturating_sub(c.start_ms)).hash(h);
                    } else {
                        for p in parts {
                            p.start_ms.hash(h);p.duration_ms.hash(h);p.text.hash(h);
                            model::sweep_step(time,p.start_ms,p.duration_ms).hash(h);
                        }
                    }
                };
                hash_parts(&c.parts,&mut h);
                if let Some(r)=&c.roman {if f.style.show_roman {hash_parts(&r.parts,&mut h);}}
            }
            if f.style.animation!=0{time.saturating_sub(c.start_ms).clamp(0,260).hash(&mut h);}
        }
    }
    if let Some(c)=&f.timeline.credit{c.label.hash(&mut h);c.submitter.hash(&mut h);}
    h.finish()
}
#[derive(Clone,Copy)]
struct Drag { origin:POINT, geometry:[i32;4], resize:bool }
fn run(latest:&Latest,stop:&AtomicBool,rx:&crossbeam_channel::Receiver<()>,feedback:&Arc<Mutex<Feedback>>,root:&egui::Context)->anyhow::Result<()>{
    // Native pixel geometry is used on this thread, including negative monitor coordinates.
    unsafe{SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);}
    let mut window:Option<Window>=None;
    let mut surface:Option<Surface>=None;
    let mut painter:Option<Software>=None;
    let mut last:Option<(u64,[i32;4],u32,bool,u32,super::Style)>=None;
    let mut g=[0;4];
    let mut revision=u64::MAX;
    let mut drag:Option<Drag>=None;
    let mut was_down=false;
    let mut was_editing=false;
    let mut delay=Duration::from_millis(250);
    while !stop.load(Ordering::Relaxed){
        let _=rx.recv_timeout(delay);
        if stop.load(Ordering::Relaxed){break;}
        unsafe{
            let mut msg=MSG::default();
            while PeekMessageW(&mut msg,None,0,0,PM_REMOVE).as_bool(){let _=TranslateMessage(&msg);DispatchMessageW(&msg);}
        }
        let frame=latest.lock().unwrap_or_else(|e|e.into_inner()).clone();
        let Some(f)=frame.filter(|f|f.anchor.elapsed()<Duration::from_secs(2))else{
            window.take();surface.take();painter.take();last=None;drag=None;
            was_editing=false;was_down=false;delay=Duration::from_millis(250);continue;
        };
        let editing=edit_held(f.edit_key);
        let down=(unsafe{GetAsyncKeyState(i32::from(VK_LBUTTON.0))})<0;
        let mut moved=false;
        if window.is_none()||revision!=f.geometry_revision{
            g=geometry(f.geometry);revision=f.geometry_revision;drag=None;moved=true;last=None;
        }
        if window.is_none(){window=Some(Window::new(g)?);was_down=down;}
        let win=window.as_ref().unwrap();
        let dpi=(unsafe{GetDpiForWindow(win.0)} as f32/96.0).clamp(0.75,4.0);
        if editing!=was_editing{win.edit(editing);was_editing=editing;}
        let mouse=cursor();
        if editing && down && !was_down {
            let x=mouse.x-g[0];let y=mouse.y-g[1];
            if x>=0&&y>=0&&x<g[2]&&y<g[3]{
                let resize=x>=g[2]-(22.0*dpi) as i32&&y>=g[3]-(22.0*dpi) as i32;
                if resize||y<(24.0*dpi) as i32{drag=Some(Drag{origin:mouse,geometry:g,resize});}
                else if y>=g[3]-(18.0*dpi) as i32 {
                    if let Some(c)=&f.timeline.credit {
                        let url=if x<(120.0*dpi) as i32{Some(c.url.clone())}else{c.submitter.as_ref().map(|(_,url)|url.clone())};
                        if let Some(url)=url{
                            feedback.lock().unwrap_or_else(|e|e.into_inner()).url=Some(url);
                            root.request_repaint();
                        }
                    }
                }
            }
        }
        if !editing||!down{drag=None;}
        if let Some(d)=drag {
            let (dx,dy)=(mouse.x-d.origin.x,mouse.y-d.origin.y);
            let mut next=d.geometry;
            if d.resize{
                next[2]=(next[2]+dx).clamp(320,4000);
                next[3]=(next[3]+dy).clamp(100,900.min(3_000_000/next[2]));
            }else{next[0]+=dx;next[1]+=dy;}
            moved|=g!=next;g=next;
        }
        was_down=down;
        if moved {
            win.position(g)?;
            feedback.lock().unwrap_or_else(|e|e.into_inner()).geometry=Some(g.map(|v|v as f32));
            root.request_repaint();
        }
        let time=f.time();
        let key=(stamp(&f,time),g,dpi.to_bits(),editing,f.font_generation,f.style.clone());
        if last.as_ref()!=Some(&key){
            let size=[g[2] as usize,g[3] as usize];
            if surface.as_ref().is_none_or(|s|s.size!=size){surface=Some(Surface::new(size)?);}
            let surface=surface.as_mut().unwrap();
            painter.get_or_insert_with(Software::default).render(surface,&f,dpi,time,editing);
            surface.present(win,g)?;
            win.show();
            last=Some(key);
        }
        let fps=u64::from(f.style.fps.clamp(15,60));
        delay=Duration::from_millis(if editing||f.playing{1000/fps}else{66});
    }
    Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn alpha_is_premultiplied_and_not_a_black_color_key(){
        let mut p=[0,0,0,0];
        blend(&mut p,[0.0,0.0,0.0,127.0]);assert_eq!(p,[0,0,0,127]);
        blend(&mut p,[100.0,30.0,10.0,128.0]);assert_eq!(p,[10,30,100,191]);
    }
    #[test]
    fn shared_triangle_edges_do_not_double_blend(){
        let white=egui::ColorImage::new([1,1],vec![Color32::WHITE]);
        let c=Color32::from_rgba_unmultiplied(255,255,255,128);
        let mut mesh=Mesh::default();
        mesh.vertices=[(0.,0.),(4.,0.),(4.,4.),(0.,4.)].into_iter().map(|(x,y)|Vertex{pos:egui::pos2(x,y),uv:Pos2::ZERO,color:c}).collect();
        mesh.indices=vec![0,1,2,0,2,3];
        let mut dst=vec![0;4*4*4];
        raster(&mut dst,[4,4],1.0,Rect::from_min_size(Pos2::ZERO,Vec2::splat(4.0)),&mesh,&white);
        assert!(dst.chunks_exact(4).all(|p|p[3]==128));
    }
}
