//! Batteries-included cross-platform `winit` + `wgpu` desktop host for `paperpulp`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use paperpulp_core::{Desk, Event, Key, Vec2};

/// Everything needed to build and open a PaperPulp desktop app in one import:
/// `use paperpulp_desktop::prelude::*;`
pub mod voice;
#[cfg(feature = "accessibility")]
mod access_host;

pub mod prelude {
    pub use paperpulp_core::prelude::*;
    pub use crate::{show, DesktopApp};
}

/// Open a native PaperPulp desktop window showing `desk` in a single line.
pub fn show(title: impl Into<String>, desk: Desk) {
    let _ = DesktopApp::new(title, desk).run();
}
use paperpulp_wgpu::OverlayRenderer;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

/// Default multisampling. MSAA is PaperPulp's only anti-aliasing: 1 = no smoothing (jagged edges, cheapest on
/// weak GPUs like a Raspberry Pi's), 4 = smooth. Override with `DesktopApp::with_msaa` or `PAPERPULP_MSAA=1`.
const DEFAULT_MSAA: u32 = 4;
/// Longest time step handed to the desk. Physics (`Spring`, `Impulse`) clamp their own steps, so
/// this only needs to cover paced idle frames (6 fps breathing ≈ 0.17 s) while keeping a resumed
/// laptop from feeding the app minutes of time at once.
/// How often an `on_frame` hook runs while the desk is still (seconds).
const DEFAULT_HOOK_INTERVAL: f32 = 0.1;
const MAX_FRAME_DT: f32 = 0.25;

struct GpuState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    /// Multisample target; `None` when running at 1 sample (draw straight to the window).
    msaa_view: Option<wgpu::TextureView>,
    samples: u32,
    renderer: OverlayRenderer,
}

impl GpuState {
    fn make_msaa(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        w: u32,
        h: u32,
        samples: u32,
    ) -> Option<wgpu::TextureView> {
        if samples <= 1 {
            return None;
        }
        let view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("paperpulp_msaa"),
                size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        Some(view)
    }

    fn new(window: Arc<Window>, wanted_samples: u32) -> Self {
        let size = window.inner_size();
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(Arc::clone(&window)).expect("create surface");
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .expect("no compatible GPU adapter");

        // Ask only for what PaperPulp uses: wgpu's downlevel limits (small GPUs such as the Raspberry Pi 5's V3D
        // fall short of the desktop defaults, e.g. 15 inter-stage shader variables against 16 requested), but with
        // this adapter's own texture size limits so a large window can still be drawn.
        let required_limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("paperpulp"),
            required_limits,
            ..Default::default()
        }))
        .unwrap_or_else(|e| {
            let info = adapter.get_info();
            panic!("request device on {} ({:?}, {:?}): {e}", info.name, info.backend, info.device_type)
        });

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
                wgpu::PresentMode::Mailbox
            } else {
                wgpu::PresentMode::AutoVsync
            },
            // Low-latency swapchain: touches show up on the very next frame.
            desired_maximum_frame_latency: 1,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);
        // Use the requested sample count if this GPU supports it for the surface format; otherwise step
        // down (4 → 1). Sample count 1 is always supported.
        let features = adapter.get_texture_format_features(format);
        let samples = [wanted_samples.max(1), 4, 1]
            .into_iter()
            .find(|&n| n == 1 || (n <= wanted_samples.max(1) && features.flags.sample_count_supported(n)))
            .unwrap_or(1);
        let msaa_view = Self::make_msaa(&device, format, config.width, config.height, samples);
        let renderer = OverlayRenderer::new(&device, format, samples);

        Self { window, surface, device, queue, config, msaa_view, samples, renderer }
    }

    fn resize(&mut self, w: u32, h: u32) {
        if w > 0 && h > 0 {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
            self.msaa_view = Self::make_msaa(&self.device, self.config.format, w, h, self.samples);
        }
    }
}

/// Fallback fonts worth trying, by job, in the order they're added: for each job the first file that exists wins.
/// Symbols before emoji, so characters with both a text and an emoji form (☀ ❄) draw as text, the way they're typed.
/// Apple Color Emoji is left out on purpose: it is ~180 MB and would all be read at startup; add it yourself with
/// `desk.text.add_fallback_file(...)` if you want it.
pub const SYSTEM_FALLBACK_FONTS: &[(&str, &[&str])] = &[
    (
        "symbols",
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "C:\\Windows\\Fonts\\seguisym.ttf",
        ],
    ),
    (
        "more symbols",
        &["/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf", "/System/Library/Fonts/Apple Symbols.ttf"],
    ),
    (
        "CJK",
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/System/Library/Fonts/PingFang.ttc",
            "C:\\Windows\\Fonts\\msyh.ttc",
        ],
    ),
    (
        "emoji",
        &[
            "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
            "/usr/share/fonts/noto/NotoColorEmoji.ttf",
            "/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf",
            "/usr/share/fonts/google-noto-color-emoji-fonts/NotoColorEmoji.ttf",
            "C:\\Windows\\Fonts\\seguiemj.ttf",
        ],
    ),
];

/// Add the first existing font for each job in `SYSTEM_FALLBACK_FONTS` as a text fallback. Returns the files used.
pub fn add_system_fallback_fonts(text: &mut paperpulp_core::text::TextEngine) -> Vec<std::path::PathBuf> {
    let mut used = Vec::new();
    for (_job, candidates) in SYSTEM_FALLBACK_FONTS {
        if let Some(path) = candidates.iter().map(std::path::Path::new).find(|p| p.is_file()) {
            if text.add_fallback_file(path).is_ok() {
                used.push(path.to_path_buf());
            }
        }
    }
    used
}

type FrameHook = Box<dyn FnMut(&mut Desk, f32)>;

/// Simple desktop runner: hand it a title and a `Desk` and it handles Linux/macOS/Windows
/// with MSAA vector text (4x by default, configurable) and low-latency same-frame touch response.
pub struct DesktopApp {
    title: String,
    initial_size: (f64, f64),
    desk: Desk,
    hook: Option<FrameHook>,
    gpu: Option<GpuState>,
    pending: Vec<Event>,
    cursor: Vec2,
    modifiers: ModifiersState,
    last_frame: Instant,
    /// When the `on_frame` hook last ran (it can run between frames, without drawing).
    last_hook: Instant,
    /// Requested MSAA samples (falls back if the GPU can't do it).
    msaa: u32,
    /// Longest the frame hook may go unrun (seconds) while nothing else wants frames.
    hook_interval: f32,
    /// Most frames per second (0 = the monitor's refresh rate).
    max_fps: f32,
    /// Something outside the desk (resize, first show) wants a frame.
    needs_redraw: bool,
    /// Files are being dragged over the window, and whether the pointer has moved since (if it hasn't, its last
    /// position is from before the drag and says nothing about where the files are).
    file_drag: bool,
    moved_during_drag: bool,
    /// Ask winit for X11 (XWayland) instead of Wayland: winit 0.30 has no file drops on Wayland.
    prefer_x11: bool,
    /// For the accessibility adapter, which must be made with the window (see `resumed`).
    proxy: Option<EventLoopProxy<HostEvent>>,
    #[cfg(feature = "accessibility")]
    access: Option<accesskit_winit::Adapter>,
    /// The latest line for the screen reader's announcement region, and whether it interrupts.
    #[cfg(feature = "accessibility")]
    announce: Option<(String, bool)>,
}

/// What other threads (and the accessibility adapter) send the event loop.
pub enum HostEvent {
    /// A `Waker` fired: draw soon.
    Wake,
    /// A screen reader started, asked for something, or went away.
    #[cfg(feature = "accessibility")]
    Access(accesskit_winit::Event),
}

#[cfg(feature = "accessibility")]
impl From<accesskit_winit::Event> for HostEvent {
    fn from(e: accesskit_winit::Event) -> Self {
        HostEvent::Access(e)
    }
}

impl DesktopApp {
    pub fn new(title: impl Into<String>, mut desk: Desk) -> Self {
        #[cfg(feature = "clipboard")]
        Self::install_clipboard(&mut desk);
        // The reader's own settings (shared by every PaperPulp app), their gear tab, and the system voice.
        desk.load_user_prefs();
        desk.add_prefs_panel(true);
        if let Some(voice) = voice::system_voice() {
            desk.set_narrator(voice);
        }
        Self {
            title: title.into(),
            initial_size: (960.0, 560.0),
            desk,
            hook: None,
            gpu: None,
            pending: Vec::new(),
            cursor: Vec2::ZERO,
            modifiers: ModifiersState::empty(),
            last_frame: Instant::now(),
            last_hook: Instant::now(),
            hook_interval: DEFAULT_HOOK_INTERVAL,
            max_fps: std::env::var("PAPERPULP_MAX_FPS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0),
            msaa: std::env::var("PAPERPULP_MSAA").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(DEFAULT_MSAA),
            needs_redraw: true,
            file_drag: false,
            moved_during_drag: false,
            prefer_x11: std::env::var("PAPERPULP_X11").is_ok_and(|v| v.trim() == "1"),
            proxy: None,
            #[cfg(feature = "accessibility")]
            access: None,
            #[cfg(feature = "accessibility")]
            announce: None,
        }
    }

    /// No gear tab for the reader's preferences (a kiosk, an instrument panel). Cmd/Ctrl+, still opens them: an app
    /// shouldn't be able to lock a reader out of their own reading settings.
    pub fn without_prefs_tab(mut self) -> Self {
        self.desk.add_prefs_panel(false);
        self
    }

    /// Linux: run under X11 (XWayland) rather than Wayland, because winit 0.30 delivers dropped files on X11, macOS
    /// and Windows but not on Wayland. Needs an X server or XWayland (Raspberry Pi OS desktops have one). The
    /// `PAPERPULP_X11=1` environment variable does the same without recompiling. Elsewhere this does nothing.
    pub fn with_x11(mut self) -> Self {
        self.prefer_x11 = true;
        self
    }

    pub fn with_size(mut self, w: f64, h: f64) -> Self {
        self.initial_size = (w, h);
        self
    }

    /// Plug the system clipboard into the desk (done by `new`; see `clipboard::copy`). The clipboard is opened on
    /// the first copy and kept for the window's life: on X11 and Wayland the copied text lives in this process until
    /// something else is copied (or a clipboard manager takes it), so it's gone when the app closes.
    #[cfg(feature = "clipboard")]
    fn install_clipboard(desk: &mut Desk) {
        let mut board: Option<arboard::Clipboard> = None;
        desk.set_clipboard(move |text: &str| {
            if board.is_none() {
                board = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
            }
            match board.as_mut() {
                Some(b) => b.set_text(text.to_string()).map_err(|e| e.to_string()),
                None => Err("no clipboard".into()),
            }
        });
    }

    /// Add the system's usual symbol, CJK and emoji fonts as text fallbacks (see `add_system_fallback_fonts`), so
    /// `→ ✓ ★`, `漢字` and `🦊` draw instead of `?`. Opt-in: it reads a few tens of megabytes of font at startup.
    pub fn with_system_fonts(mut self) -> Self {
        add_system_fallback_fonts(&mut self.desk.text);
        self
    }

    /// Optional same-frame callback run after every `desk.frame(...)` so app code can react immediately.
    pub fn on_frame(mut self, hook: impl FnMut(&mut Desk, f32) + 'static) -> Self {
        self.hook = Some(Box::new(hook));
        self
    }

    /// Multisample anti-aliasing: `1` (none: jagged edges, cheapest; good for a Raspberry Pi kiosk read from a
    /// distance), `4` (default, smooth). Unsupported counts fall back to what the GPU can do. The
    /// `PAPERPULP_MSAA` environment variable sets the starting value without recompiling.
    pub fn with_msaa(mut self, samples: u32) -> Self {
        self.msaa = samples.max(1);
        self
    }

    /// How often the `on_frame` hook runs while nothing on the desk is moving (default 0.1 s, ten times a second).
    /// Between frames it runs *without drawing*: only a change it makes (setting a `Var`, pushing a sample) costs a
    /// frame. While the desk is animating it runs with every frame. `0.0` polls it as often as the display refreshes.
    pub fn with_hook_interval(mut self, secs: f32) -> Self {
        self.hook_interval = secs.max(0.0);
        self
    }

    /// Cap the frame rate (default: the monitor's refresh rate; drawing faster only throws frames away). A lower cap
    /// saves GPU on small boards: `with_max_fps(30.0)`, or the `PAPERPULP_MAX_FPS` environment variable.
    pub fn with_max_fps(mut self, fps: f32) -> Self {
        self.max_fps = fps.max(0.0);
        self
    }

    /// Shortest time between frames: the cap, or the monitor's refresh (60 Hz if it won't say).
    fn min_frame_gap(&self) -> f32 {
        let refresh = self
            .gpu
            .as_ref()
            .and_then(|g| g.window.current_monitor())
            .and_then(|m| m.refresh_rate_millihertz())
            .map(|mhz| mhz as f32 / 1000.0)
            .filter(|hz| *hz >= 20.0)
            .unwrap_or(60.0);
        let fps = if self.max_fps > 0.0 { self.max_fps.min(refresh) } else { refresh };
        1.0 / fps.max(1.0)
    }

    /// Show the effort meter: a thin bar along the bottom edge, how much of each frame's time the drawing takes
    /// (`Desk::show_frame_meter`). For finding slow pieces; `PAPERPULP_FRAME_METER=1` does the same without code.
    pub fn with_frame_meter(mut self) -> Self {
        self.desk.show_frame_meter(true);
        self
    }

    pub fn run(mut self) -> Result<(), winit::error::EventLoopError> {
        // `PAPERPULP_SNAPSHOT=out.png`: draw the app once, without a window, and stop (README pictures, checking a
        // layout at another text size with `PAPERPULP_TEXT_SCALE=1.5`, pressing keys first with
        // `PAPERPULP_SNAPSHOT_KEYS="`qqn"`: each character is pressed where it sits on a US keyboard; a capital
        // is Shift + that key).
        // `PAPERPULP_FRAME_METER=1`: the effort meter along the window's bottom edge (any app, no code change).
        if std::env::var("PAPERPULP_FRAME_METER").is_ok_and(|v| !v.is_empty() && v != "0") {
            self.desk.show_frame_meter(true);
        }
        if let Some(path) = std::env::var_os("PAPERPULP_SNAPSHOT") {
            self.snapshot(std::path::Path::new(&path));
            return Ok(());
        }
        let mut builder = EventLoop::<HostEvent>::with_user_event();
        #[cfg(target_os = "linux")]
        if self.prefer_x11 {
            use winit::platform::x11::EventLoopBuilderExtX11;
            builder.with_x11();
        }
        let event_loop = builder.build()?;
        event_loop.set_control_flow(ControlFlow::Poll);
        // Other threads (bubbles via `Voice`, data feeds with a waker) wake the loop through this proxy.
        let proxy = event_loop.create_proxy();
        self.proxy = Some(proxy.clone());
        self.desk.waker().set_hook(move || {
            let _ = proxy.send_event(HostEvent::Wake);
        });
        event_loop.run_app(&mut self)
    }

    /// The window's first second and a half, drawn on the CPU at 2× into a PNG. Never opens a window or a GPU.
    fn snapshot(&mut self, path: &std::path::Path) {
        if let Some(scale) = std::env::var("PAPERPULP_TEXT_SCALE").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            self.desk.theme.text_scale = scale.clamp(paperpulp_core::text_size::SCALE_MIN, paperpulp_core::text_size::SCALE_MAX);
        }
        let viewport = Vec2::new(self.initial_size.0 as f32, self.initial_size.1 as f32);
        let keys: Vec<char> = std::env::var("PAPERPULP_SNAPSHOT_KEYS").unwrap_or_default().chars().collect();
        let tick = |desk: &mut Desk, events: &[Event], hook: &mut Option<FrameHook>| {
            if let Some(h) = hook {
                h(desk, 1.0 / 60.0);
            }
            let start = Instant::now();
            let _ = desk.frame(viewport, 1.0 / 60.0, events);
            if desk.frame_meter_shown() {
                desk.note_frame_work(start.elapsed().as_secs_f32(), 1.0 / 60.0); // CPU only here: no GPU, no upload
            }
        };
        for _ in 0..90 {
            tick(&mut self.desk, &[], &mut self.hook);
        }
        for ch in keys {
            // A capital is Shift + that key (a glyph keyboard's step backward).
            let (pos, shift) = (paperpulp_core::piece::KeyPos::of(ch), ch.is_ascii_uppercase());
            tick(&mut self.desk, &[Event::KeyAt { pos, shift }, Event::Key(Key::Char(ch))], &mut self.hook);
            for _ in 0..20 {
                tick(&mut self.desk, &[], &mut self.hook);
            }
        }
        let list = self.desk.frame(viewport, 1.0 / 60.0, &[]);
        let fb = paperpulp_core::testkit::Framebuffer::rasterize(&list, viewport.x as u32 * 2, viewport.y as u32 * 2);
        match fb.save_png(path) {
            Ok(()) => println!("PaperPulp snapshot: {}", path.display()),
            Err(e) => eprintln!("PaperPulp snapshot {} failed: {e}", path.display()),
        }
    }

    /// Give the screen reader the desk as it is now (only does any work while one is listening). Takes just the
    /// fields it needs, so it can run while the GPU state is borrowed for a frame.
    #[cfg(feature = "accessibility")]
    fn push_tree(
        access: &mut Option<accesskit_winit::Adapter>,
        desk: &mut Desk,
        title: &str,
        announce: &mut Option<(String, bool)>,
        scale: f64,
    ) {
        if let Some(line) = desk.take_screen_reader_lines().pop() {
            *announce = Some(line);
        }
        let Some(access) = access.as_mut() else { return };
        let tree = desk.access_tree();
        access.update_if_active(|| access_host::tree_update(&tree, title, scale, announce.as_ref()));
    }

    #[cfg(feature = "accessibility")]
    fn push_access_tree(&mut self) {
        let scale = self.scale() as f64;
        Self::push_tree(&mut self.access, &mut self.desk, &self.title, &mut self.announce, scale);
    }

    fn scale(&self) -> f32 {
        self.gpu.as_ref().map(|g| g.window.scale_factor() as f32).unwrap_or(1.0)
    }
}

impl ApplicationHandler<HostEvent> for DesktopApp {
    /// A `Waker` fired on some thread (draw soon), or the screen reader wants something.
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: HostEvent) {
        match event {
            HostEvent::Wake => {}
            #[cfg(feature = "accessibility")]
            HostEvent::Access(e) => {
                use accesskit_winit::WindowEvent as Ak;
                match e.window_event {
                    Ak::InitialTreeRequested => {
                        // A screen reader is listening: from now on bubbles and alarms go to it, not Read aloud.
                        self.desk.set_screen_reader_active(true);
                        self.push_access_tree();
                    }
                    Ak::ActionRequested(req) => {
                        if let Some(a) = access_host::action(req.action) {
                            self.desk.access_action(req.target_node.0, a);
                        }
                    }
                    Ak::AccessibilityDeactivated => self.desk.set_screen_reader_active(false),
                }
            }
        }
        self.needs_redraw = true;
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_none() {
            let attrs = Window::default_attributes()
                .with_title(&self.title)
                .with_inner_size(LogicalSize::new(self.initial_size.0, self.initial_size.1));
            // The accessibility adapter has to exist before the window is first shown.
            #[cfg(feature = "accessibility")]
            let attrs = attrs.with_visible(false);
            let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
            #[cfg(feature = "accessibility")]
            {
                if let Some(proxy) = self.proxy.clone() {
                    self.access = Some(accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, proxy));
                }
                window.set_visible(true);
            }
            self.gpu = Some(GpuState::new(window, self.msaa));
            self.last_frame = Instant::now();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        #[cfg(feature = "accessibility")]
        if let (Some(access), Some(gpu)) = (self.access.as_mut(), self.gpu.as_ref()) {
            access.process_event(&gpu.window, &event);
        }
        let scale = self.scale();
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(focused) => {
                self.desk.set_focused(focused);
                self.needs_redraw = true;
            }
            WindowEvent::Resized(sz) => {
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(sz.width, sz.height);
                }
                self.needs_redraw = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Vec2::new(position.x as f32 / scale, position.y as f32 / scale);
                self.moved_during_drag |= self.file_drag;
                self.pending.push(Event::PointerMove(self.cursor));
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => match state {
                ElementState::Pressed => self.pending.push(Event::PointerDown(self.cursor)),
                ElementState::Released => self.pending.push(Event::PointerUp(self.cursor)),
            },
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 30.0,
                };
                if self.modifiers.control_key() || self.modifiers.super_key() {
                    if dy > 0.0 {
                        self.pending.push(Event::Key(Key::ZoomIn));
                    } else if dy < 0.0 {
                        self.pending.push(Event::Key(Key::ZoomOut));
                    }
                } else {
                    self.pending.push(Event::Scroll(self.cursor, dy));
                }
            }
            WindowEvent::KeyboardInput { event: key_ev, .. }
                if key_ev.state == ElementState::Pressed =>
            {
                // Where the key sits, for glyph keyboards (never with a shortcut modifier held: those stay shortcuts).
                let shortcut = self.modifiers.control_key() || self.modifiers.super_key() || self.modifiers.alt_key();
                if !shortcut {
                    if let winit::keyboard::PhysicalKey::Code(code) = key_ev.physical_key {
                        if let Some(pos) = key_pos(code) {
                            self.pending.push(Event::KeyAt { pos, shift: self.modifiers.shift_key() });
                        }
                    }
                }
                let mapped = match key_ev.logical_key {
                    WinitKey::Named(NamedKey::Enter) => Some(Key::Enter),
                    WinitKey::Named(NamedKey::Escape) => Some(Key::Escape),
                    WinitKey::Named(NamedKey::Space) => Some(Key::Space),
                    WinitKey::Named(NamedKey::ArrowLeft) => Some(Key::Left),
                    WinitKey::Named(NamedKey::ArrowRight) => Some(Key::Right),
                    WinitKey::Named(NamedKey::ArrowUp) => Some(Key::Up),
                    WinitKey::Named(NamedKey::ArrowDown) => Some(Key::Down),
                    WinitKey::Named(NamedKey::Tab) if self.modifiers.shift_key() => Some(Key::BackTab),
                    WinitKey::Named(NamedKey::Tab) => Some(Key::Tab),
                    WinitKey::Named(NamedKey::Backspace) => Some(Key::Backspace),
                    WinitKey::Named(NamedKey::Delete) => Some(Key::Delete),
                    WinitKey::Named(NamedKey::Home) => Some(Key::Home),
                    WinitKey::Named(NamedKey::End) => Some(Key::End),
                    WinitKey::Named(NamedKey::PageUp) => Some(Key::PageUp),
                    WinitKey::Named(NamedKey::PageDown) => Some(Key::PageDown),
                    WinitKey::Character(ref s) => {
                        let ch = s.chars().next();
                        if self.modifiers.control_key() || self.modifiers.super_key() {
                            match ch {
                                Some('+' | '=') => Some(Key::ZoomIn),
                                Some('-' | '_') => Some(Key::ZoomOut),
                                Some('0') => Some(Key::ZoomReset),
                                Some(',') => Some(Key::Preferences),
                                Some('r' | 'R') if self.modifiers.shift_key() => Some(Key::ReadAloud),
                                _ => None,
                            }
                        } else {
                            ch.map(Key::Char)
                        }
                    }
                    _ => None,
                };
                if let Some(k) = mapped {
                    self.pending.push(Event::Key(k));
                }
            }
            // Files dragged from a file manager (X11, macOS, Windows; not Wayland: see `with_x11`).
            WindowEvent::HoveredFile(_) => {
                if !self.file_drag {
                    self.file_drag = true;
                    self.moved_during_drag = false;
                    self.desk.files_hovering(true);
                }
            }
            WindowEvent::HoveredFileCancelled => {
                self.file_drag = false;
                self.desk.files_hovering(false);
            }
            WindowEvent::DroppedFile(path) => {
                // Several files arrive as several events in a row; each goes in on its own, which a `.multiple` tray
                // collects and a single one ends up holding the last of.
                let at = self.moved_during_drag.then_some(self.cursor);
                self.desk.drop_files(&[path], at);
                self.file_drag = false;
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last_frame).as_secs_f32().clamp(0.0, MAX_FRAME_DT);
                self.last_frame = now;
                self.needs_redraw = false;

                let Some(gpu) = &mut self.gpu else { return };
                let scale = gpu.window.scale_factor() as f32;
                let logical = Vec2::new(
                    gpu.config.width as f32 / scale,
                    gpu.config.height as f32 / scale,
                );
                let events = std::mem::take(&mut self.pending);
                let list = self.desk.frame(logical, dt, &events);
                if let Some(hook) = &mut self.hook {
                    let hook_dt = (now - self.last_hook).as_secs_f32().clamp(0.0, MAX_FRAME_DT);
                    self.last_hook = now;
                    hook(&mut self.desk, hook_dt);
                }
                #[cfg(feature = "accessibility")]
                if self.desk.screen_reader_active() {
                    Self::push_tree(&mut self.access, &mut self.desk, &self.title, &mut self.announce, scale as f64);
                }
                // The effort meter times the frame's own work: this part, and encoding + submit below; never the waits
                // for a window texture or for the display (vsync would read as "always full").
                let laid_out = now.elapsed();

                let frame = match gpu.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                        gpu.surface.configure(&gpu.device, &gpu.config);
                        return;
                    }
                    _ => return,
                };
                let encode_start = Instant::now();
                let resolve_view = frame.texture.create_view(&Default::default());
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("paperpulp_pass"),
                        color_attachments: &[Some(match &gpu.msaa_view {
                            // Multisampled: draw into the MSAA target, resolve into the window.
                            Some(msaa) => wgpu::RenderPassColorAttachment {
                                view: msaa,
                                depth_slice: None,
                                resolve_target: Some(&resolve_view),
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Discard,
                                },
                            },
                            // MSAA x1: draw straight into the window.
                            None => wgpu::RenderPassColorAttachment {
                                view: &resolve_view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            },
                        })],
                        ..Default::default()
                    });
                    gpu.renderer.render(
                        &gpu.device,
                        &gpu.queue,
                        &mut pass,
                        &list,
                        gpu.config.width,
                        gpu.config.height,
                        scale,
                    );
                }
                gpu.queue.submit([encoder.finish()]);
                if self.desk.frame_meter_shown() {
                    let hz = gpu.window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map_or(60.0, |mhz| mhz as f32 / 1000.0);
                    let work = (laid_out + encode_start.elapsed()).as_secs_f32();
                    self.desk.note_frame_work(work, 1.0 / hz.max(1.0));
                }
                gpu.queue.present(frame);
            }
            _ => {}
        }
    }

    /// Redraw now if input is waiting or the desk is due; otherwise sleep until it is.
    /// A slow rotary chart, say, asks for one frame per visible half-pixel of paper travel.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_none() {
            return;
        }
        // The app's hook polls on its own schedule *without drawing*: it reads sensors, sets Vars, and only a real
        // change (which wakes the desk) costs a frame. A still app with a hook draws nothing at all.
        let hook_due = self.last_hook + Duration::from_secs_f32(self.hook_interval.min(3_600.0));
        if self.hook.is_some() && Instant::now() >= hook_due && self.desk.next_frame_in() > 0.0 {
            let now = Instant::now();
            let dt = (now - self.last_hook).as_secs_f32().clamp(0.0, MAX_FRAME_DT);
            self.last_hook = now;
            if let Some(hook) = &mut self.hook {
                hook(&mut self.desk, dt);
            }
        }
        let gap = self.min_frame_gap();
        let Some(gpu) = &self.gpu else { return };
        let wait = self.desk.next_frame_in().max(0.0);
        // Never faster than the display can show (or the cap): with mailbox presentation nothing else stops a
        // continuous animation from drawing as fast as the GPU can go, and the extra frames are thrown away.
        let wait = wait.max(gap);
        let due = self.last_frame + Duration::from_secs_f32(wait.min(3_600.0));
        // Input and wake-ups draw as soon as the next frame slot opens (at once after idle; within one refresh
        // while animating, so a 1000 Hz mouse can't outrun the display either).
        let slot = self.last_frame + Duration::from_secs_f32(gap);
        let urgent = self.needs_redraw || !self.pending.is_empty();
        let now = Instant::now();
        if (urgent && now >= slot) || now >= due {
            event_loop.set_control_flow(ControlFlow::Poll);
            gpu.window.request_redraw();
        } else {
            let mut until = if urgent { slot } else { due };
            if self.hook.is_some() {
                // Wake for the hook's next poll too (it runs without a frame unless it changes something).
                let next_hook = self.last_hook + Duration::from_secs_f32(self.hook_interval.max(gap));
                until = until.min(next_hook);
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(until));
        }
    }
}

/// A physical key code as a `KeyPos` (US-layout names: the key where Q sits is `Char('q')` on any layout).
fn key_pos(code: winit::keyboard::KeyCode) -> Option<paperpulp_core::piece::KeyPos> {
    use paperpulp_core::piece::KeyPos;
    use winit::keyboard::KeyCode as C;
    let letters = [
        (C::KeyA, 'a'), (C::KeyB, 'b'), (C::KeyC, 'c'), (C::KeyD, 'd'), (C::KeyE, 'e'), (C::KeyF, 'f'), (C::KeyG, 'g'),
        (C::KeyH, 'h'), (C::KeyI, 'i'), (C::KeyJ, 'j'), (C::KeyK, 'k'), (C::KeyL, 'l'), (C::KeyM, 'm'), (C::KeyN, 'n'),
        (C::KeyO, 'o'), (C::KeyP, 'p'), (C::KeyQ, 'q'), (C::KeyR, 'r'), (C::KeyS, 's'), (C::KeyT, 't'), (C::KeyU, 'u'),
        (C::KeyV, 'v'), (C::KeyW, 'w'), (C::KeyX, 'x'), (C::KeyY, 'y'), (C::KeyZ, 'z'),
        (C::Digit0, '0'), (C::Digit1, '1'), (C::Digit2, '2'), (C::Digit3, '3'), (C::Digit4, '4'), (C::Digit5, '5'),
        (C::Digit6, '6'), (C::Digit7, '7'), (C::Digit8, '8'), (C::Digit9, '9'),
        (C::Backquote, '`'), (C::Minus, '-'), (C::Equal, '='), (C::BracketLeft, '['), (C::BracketRight, ']'),
        (C::Backslash, '\\'), (C::Semicolon, ';'), (C::Quote, '\''), (C::Comma, ','), (C::Period, '.'), (C::Slash, '/'),
    ];
    if let Some(&(_, ch)) = letters.iter().find(|(k, _)| *k == code) {
        return Some(KeyPos::Char(ch));
    }
    Some(match code {
        C::Escape => KeyPos::Escape,
        C::Tab => KeyPos::Tab,
        C::Enter | C::NumpadEnter => KeyPos::Enter,
        C::Backspace => KeyPos::Backspace,
        C::Delete => KeyPos::Delete,
        C::IntlBackslash => KeyPos::IntlBackslash,
        C::Space => KeyPos::Space,
        C::F1 => KeyPos::F(1),
        C::F2 => KeyPos::F(2),
        C::F3 => KeyPos::F(3),
        C::F4 => KeyPos::F(4),
        C::F5 => KeyPos::F(5),
        C::F6 => KeyPos::F(6),
        C::F7 => KeyPos::F(7),
        C::F8 => KeyPos::F(8),
        C::F9 => KeyPos::F(9),
        C::F10 => KeyPos::F(10),
        C::F11 => KeyPos::F(11),
        C::F12 => KeyPos::F(12),
        _ => return None,
    })
}

#[cfg(test)]
mod font_tests {
    #[test]
    fn system_fallbacks_take_at_most_one_font_per_job() {
        let mut text = paperpulp_core::text::TextEngine::new();
        let used = super::add_system_fallback_fonts(&mut text);
        assert!(used.len() <= super::SYSTEM_FALLBACK_FONTS.len());
        eprintln!("fallbacks here: {used:?}");
        let _ = text.measure(paperpulp_core::text::FontRole::Ui, "→ ✓ ★ 漢字 🦊", 14.0);
    }
}
