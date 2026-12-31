#[cfg(not(target_os = "android"))]
use crate::settings;
use crate::ui::{Action, Signal, Ui, View};
use crate::{bindings, render, ui, window_size};
use anyhow::{Context, Result};
#[cfg(not(target_os = "android"))]
use clannad_remake::story::OPENING_SHOTS;
use clannad_remake::story::Scene;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalPosition,
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{CursorIcon, Fullscreen, ResizeDirection, Window, WindowId},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum WindowGrip {
    #[default]
    Content,
    Move,
    Resize(ResizeDirection),
}

impl WindowGrip {
    fn at(window: &Window, position: PhysicalPosition<f64>) -> Self {
        if window.fullscreen().is_some() {
            return Self::Content;
        }
        let scale = window.scale_factor();
        let pos = position.to_logical::<f64>(scale);
        let size = window.inner_size().to_logical::<f64>(scale);
        const EDGE: f64 = 5.;
        const DRAG_BAND_HEIGHT: f64 = 32.;
        use ResizeDirection::*;
        let edge = match (
            pos.x < EDGE,
            pos.x >= size.width - EDGE,
            pos.y < EDGE,
            pos.y >= size.height - EDGE,
        ) {
            (true, _, true, _) => Some(NorthWest),
            (_, true, true, _) => Some(NorthEast),
            (true, _, _, true) => Some(SouthWest),
            (_, true, _, true) => Some(SouthEast),
            (true, _, _, _) => Some(West),
            (_, true, _, _) => Some(East),
            (_, _, true, _) => Some(North),
            (_, _, _, true) => Some(South),
            _ => None,
        };
        if let Some(direction) = edge
            && !window.is_maximized()
        {
            Self::Resize(direction)
        } else if pos.y < DRAG_BAND_HEIGHT {
            Self::Move
        } else {
            Self::Content
        }
    }

    fn cursor(self) -> CursorIcon {
        match self {
            Self::Content => CursorIcon::Default,
            Self::Move => CursorIcon::Grab,
            Self::Resize(direction) => direction.into(),
        }
    }
}

#[cfg(target_os = "android")]
struct TouchPress {
    id: u64,
    anchor: (f32, f32),
    scrolled: bool,
    deferred: bool,
}

struct App {
    works: crate::tomoyo_after::Works,
    work_config: std::path::PathBuf,
    #[cfg(target_os = "android")]
    pad: clannad_remake::gamepad::Mobile,
    renderer: Option<render::Renderer>,
    ui: Ui,
    next_frame: Instant,
    smoke: bool,
    stage: usize,
    stage_started: Instant,
    smoke_position: String,
    error: Option<String>,
    occluded: bool,
    font_ime: Option<[i32; 4]>,
    window_grip: WindowGrip,
    resize_direction: Option<ResizeDirection>,
    native_aspect: bool,
    consumed_window_press: bool,
    mouse_position: Option<(f32, f32)>,
    #[cfg(target_os = "android")]
    touch: Option<TouchPress>,
    #[cfg(target_os = "android")]
    gestures: crate::touch::Gestures,
    #[cfg(target_os = "android")]
    active: bool,
    #[cfg(target_os = "android")]
    original_audio: crate::audio::documents::Gate,
    /// 下一次允许向下屏推送的时刻。副屏 20Hz 足够，没必要每帧跨一次 JNI。
    #[cfg(target_os = "android")]
    dualscreen_at: Instant,
    /// 系统读屏（触摸浏览或语音反馈服务）当前是否开启。
    ///
    /// 播报路由靠它区分 `Auto`：检测到读屏就走系统通道，绝不再拉起内置 TTS。
    #[cfg(target_os = "android")]
    a11y_screen_reader: bool,
    /// 上一次推给 Java 的「无障碍是否激活」。只在边沿上跨 JNI：
    /// 休眠态必须零 JNI 推送，不能每帧都去问一次。
    #[cfg(target_os = "android")]
    a11y_reported: bool,
}
impl App {
    fn new(ui: Ui, smoke: bool) -> Self {
        Self {
            works: Default::default(),
            work_config: clannad_remake::persistence::save_directory().expect("app storage").join("settings.json"),
            #[cfg(target_os = "android")]
            pad: Default::default(),
            renderer: None,
            ui,
            next_frame: Instant::now(),
            smoke,
            stage: 0,
            stage_started: Instant::now(),
            smoke_position: String::new(),
            error: None,
            occluded: false,
            font_ime: None,
            window_grip: WindowGrip::Content,
            resize_direction: None,
            native_aspect: false,
            consumed_window_press: false,
            mouse_position: None,
            #[cfg(target_os = "android")]
            touch: None,
            #[cfg(target_os = "android")]
            gestures: crate::touch::Gestures::default(),
            #[cfg(target_os = "android")]
            active: false,
            #[cfg(target_os = "android")]
            original_audio: Default::default(),
            #[cfg(target_os = "android")]
            dualscreen_at: Instant::now(),
            #[cfg(target_os = "android")]
            a11y_screen_reader: false,
            #[cfg(target_os = "android")]
            a11y_reported: false,
        }
    }
    fn signal(&mut self, signal: Signal, events: &ActiveEventLoop) {
        match signal {
            Signal::Quit => { crate::updates::shutdown(); events.exit(); }
            Signal::TomoyoAfter => self.works.begin(&mut self.ui, &self.work_config, false),
            Signal::ReturnToMain => self.works.leave(&mut self.ui),
            Signal::Fullscreen if cfg!(target_os = "android") => {}
            Signal::Fullscreen => {
                self.ui.settings.fullscreen = !self.ui.settings.fullscreen;
                self.ui.save_settings();
                self.apply_window_settings();
            }
            Signal::ApplyWindowSettings => self.apply_window_settings(),
            Signal::None => {}
        }
    }
    fn apply_window_settings(&mut self) {
        if cfg!(target_os = "android") {
            return;
        }
        if let Some(renderer) = &self.renderer {
            let fullscreen = self.ui.settings.fullscreen;
            self.window_grip = WindowGrip::Content;
            self.resize_direction = None;
            renderer.window.set_cursor(CursorIcon::Default);
            renderer
                .window
                .set_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)));
        }
    }
    fn smoke_step(&mut self, events: &ActiveEventLoop) {
        if !self.smoke || self.stage_started.elapsed() < Duration::from_millis(650) {
            return;
        }
        match self.stage {
            0 => {
                self.ui.perform(Action::Jump("prologue.1000160".into()));
                assert_eq!(self.ui.engine.node().scene, Scene::Snow);
            }
            1 => {
                self.ui.perform(Action::Jump("hill.00040".into()));
            }
            2 => {
                self.ui.perform(Action::Jump("hill.00160".into()));
            }
            3 => {
                self.ui.perform(Action::Jump("hill.sigh".into()));
                assert!(self.ui.audio.speaking());
            }
            4 => {
                self.ui.perform(Action::Start(true));
            }
            5 => {
                self.ui.perform(Action::Jump("hill.nod".into()));
            }
            6 => {
                // Advance once per real frame. Tight-loop clicks cannot finish
                // a transition when the reading preference forbids skipping it.
                if self.ui.engine.node().id != "hill.question" {
                    self.ui.perform(Action::Advance);
                    return;
                }
                assert_eq!(self.ui.engine.node().id, "hill.question");
                assert!(self.ui.audio.speaking());
                self.smoke_position = self.ui.engine.node().id.clone();
                self.ui.save(1);
            }
            7 => {
                self.ui.perform(Action::Jump("hill.surprised".into()));
                assert_eq!(self.ui.engine.node().scene, Scene::NagisaD);
            }
            8 => {
                self.ui.perform(Action::Advance);
                self.ui.perform(Action::Advance);
                self.ui.load(1);
                assert_eq!(self.ui.engine.node().id, self.smoke_position);
            }
            9 => {
                self.ui.perform(Action::Jump("hill.breeze".into()));
                assert_eq!(self.ui.engine.node().scene, Scene::NagisaE);
                assert!(!self.ui.audio.speaking());
            }
            10 => {
                self.ui.perform(Action::Jump("hill.uphill".into()));
                assert_eq!(self.ui.engine.node().scene, Scene::Uphill);
                assert_eq!(self.ui.director.state.resource, "BG011");
            }
            11 => {
                self.ui.load(1);
                assert_eq!(self.ui.engine.node().id, self.smoke_position);
                self.ui.perform(Action::Open(View::History));
            }
            12 => {
                self.ui.perform(Action::Back);
                self.ui.perform(Action::Open(View::Settings));
            }
            13 => {
                self.ui.perform(Action::Back);
                self.ui.perform(Action::Rollback);
            }
            14 => {
                self.ui.perform(Action::Open(View::Scenes));
            }
            15 => {
                println!(
                    "SMOKE_OK shots=10 adapter={:?} audio={} node={}",
                    self.renderer.as_ref().unwrap().adapter_name,
                    self.ui.audio.available(),
                    self.ui.engine.node().id
                );
                events.exit();
            }
            _ => {}
        }
        if self.stage <= 10 {
            eprintln!(
                "SMOKE_SHOT stage={} scene={:?}",
                self.stage,
                self.ui.engine.node().scene
            );
        }
        self.stage += 1;
        self.stage_started = Instant::now();
    }
}
impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        #[cfg(target_os = "android")]
        let attributes = Window::default_attributes();
        #[cfg(not(target_os = "android"))]
        let attributes = Window::default_attributes()
            .with_title("CLANNAD")
            .with_decorations(false)
            .with_inner_size({
                let (width, height) = settings::WINDOW_SIZES[self.ui.settings.window_size];
                winit::dpi::LogicalSize::new(width, height)
            })
            .with_fullscreen(
                self.ui
                    .settings
                    .fullscreen
                    .then_some(Fullscreen::Borderless(None)),
            )
            .with_min_inner_size(window_size::MIN_SIZE)
            .with_visible(false);
        let result = (|| -> Result<render::Renderer> {
            #[cfg(target_os = "linux")]
            let attributes = {
                // X11 reads the window icon; Wayland shells resolve the matching
                // desktop entry by app ID instead.
                const APP_ID: &str = "org.springhill.clannad-remake";
                let image = image::load_from_memory(include_bytes!("../assets/branding/app-icon.png"))
                    .context("decode Linux application icon")?
                    .thumbnail(256, 256)
                    .into_rgba8();
                let (width, height) = image.dimensions();
                let icon = winit::window::Icon::from_rgba(image.into_raw(), width, height)?;
                let attributes = attributes.with_window_icon(Some(icon));
                if winit::platform::x11::ActiveEventLoopExtX11::is_x11(events) {
                    winit::platform::x11::WindowAttributesExtX11::with_name(
                        attributes, APP_ID, "clannad-remake",
                    )
                } else {
                    winit::platform::wayland::WindowAttributesExtWayland::with_name(
                        attributes, APP_ID, "clannad-remake",
                    )
                }
            };
            let window = Arc::new(events.create_window(attributes)?);
            #[cfg(target_os = "linux")]
            if winit::platform::x11::ActiveEventLoopExtX11::is_x11(events) {
                match window_size::set_x11_aspect(&window) {
                    Ok(()) => self.native_aspect = true,
                    Err(error) => eprintln!("X11 window aspect hint: {error}"),
                }
            }
            pollster::block_on(render::Renderer::new(window, events))
        })();
        match result {
            Ok(renderer) => {
                self.ui.set_available_fonts(renderer.font_families());
                // Decode/upload the scene library before starting real-time audio.
                #[cfg(not(target_os = "android"))]
                self.ui.start_audio();
                #[cfg(target_os = "android")]
                self.set_android_active(renderer.window.has_focus());
                eprintln!("Renderer: {}", renderer.adapter_name);
                renderer.window.set_visible(true);
                renderer.window.request_redraw();
                self.renderer = Some(renderer);
            }
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                events.exit();
            }
        }
    }
    #[cfg(target_os = "android")]
    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.set_android_active(false);
        self.renderer = None;
        self.font_ime = None;
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.works.loading() && matches!(&event, WindowEvent::Touch(_) | WindowEvent::MouseInput {..}
            | WindowEvent::KeyboardInput {..} | WindowEvent::MouseWheel {..}) {return;}
        #[cfg(target_os = "android")]
        if !self.original_audio.ready && matches!(&event, WindowEvent::Touch(_) | WindowEvent::MouseInput{..} | WindowEvent::MouseWheel{..} | WindowEvent::KeyboardInput{..} | WindowEvent::Ime(_)) { return; }
        if matches!(&event, WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. }) {
            self.ui.mouse_activity();
        }
        // A page switch can change its geometry while the mouse stays still.
        // Re-map the physical position before the next click or scroll.
        if matches!(&event, WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. })
            && let (Some(renderer), Some((x, y))) = (&self.renderer, self.mouse_position)
        {
            self.ui.pointer_moved(renderer.logical_pointer(x, y, self.ui.ignores_safe_area()));
        }
        match event {
            WindowEvent::CloseRequested => {
                if !self.smoke && self.ui.view != View::Title {
                    self.ui.autosave();
                }
                events.exit();
            }
            WindowEvent::Resized(size) => {
                #[cfg(target_os = "android")]
                self.cancel_android_touch();
                if let Some(r) = &mut self.renderer {
                    let size = if cfg!(target_os = "android") || self.native_aspect {
                        size
                    } else {
                        window_size::constrain(&r.window, size, self.resize_direction)
                    };
                    r.resize(size.width, size.height);
                }
            }
            WindowEvent::Occluded(value) => {
                self.occluded = value;
                self.next_frame = Instant::now();
            }
            WindowEvent::Focused(focused) => {
                self.ui.audio.set_focused(focused);
                #[cfg(target_os = "android")]
                if self.renderer.is_some() {
                    self.set_android_active(focused);
                }
                if !focused {
                    self.ui.blur_text_search();
                    self.ui.clear_held_inputs();
                    self.ui.finish_slider();
                    self.ui.set_settings_shift(false);
                }
            }
            #[cfg(target_os = "android")]
            WindowEvent::Touch(touch) if self.active => self.android_touch(touch, events),
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse_position = Some((position.x as f32, position.y as f32));
                if let Some(r) = &self.renderer {
                    let pointer = r.logical_pointer(position.x as f32, position.y as f32, self.ui.ignores_safe_area());
                    let mut grip = WindowGrip::at(&r.window, position);
                    if grip == WindowGrip::Move
                        && (self.ui.gallery_hit(pointer) || self.ui.timeline_header_hit(pointer))
                    {
                        grip = WindowGrip::Content;
                    }
                    if grip != self.window_grip {
                        r.window.set_cursor(grip.cursor());
                        self.window_grip = grip;
                    }
                    self.ui.pointer_moved(pointer);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.mouse_position = None;
                if let Some(r) = &self.renderer
                    && self.window_grip != WindowGrip::Content
                {
                    r.window.set_cursor(CursorIcon::Default);
                }
                self.window_grip = WindowGrip::Content;
                self.ui.pointer_moved((-1., -1.));
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                if button == MouseButton::Left
                    && let Some(r) = &self.renderer
                {
                    self.resize_direction = None;
                    self.consumed_window_press = match self.window_grip {
                        _ if self.ui.is_fast_forwarding() => false,
                        WindowGrip::Move => r.window.drag_window().is_ok(),
                        WindowGrip::Resize(direction) => {
                            let started = r.window.drag_resize_window(direction).is_ok();
                            if started {
                                self.resize_direction = Some(direction);
                            }
                            started
                        }
                        WindowGrip::Content => false,
                    };
                    if self.consumed_window_press {
                        return;
                    }
                }
                self.ui.mouse_pressed(button);
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.ui.set_settings_shift(modifiers.state().shift_key());
                self.ui.set_settings_ctrl(modifiers.state().control_key());
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button,
                ..
            } => {
                if button == MouseButton::Left && std::mem::take(&mut self.consumed_window_press) {
                    self.resize_direction = None;
                    return;
                }
                let artwork = self
                    .renderer
                    .as_ref()
                    .map_or(&[][..], render::Renderer::presented_artwork);
                let signal = self.ui.mouse_released(button, artwork);
                self.signal(signal, events);
            }
            WindowEvent::DroppedFile(path) => self.ui.art_drop(path),
            WindowEvent::MouseWheel { delta, .. } => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) if self.ui.view == View::Timeline => {
                        (p.y / 60.) as f32
                    }
                    MouseScrollDelta::PixelDelta(p) => p.y as f32,
                };
                let signal = self.ui.wheel(y);
                self.signal(signal, events);
            }
            WindowEvent::Ime(Ime::Commit(text)) => self.ui.type_search_query(&text),
            WindowEvent::Ime(Ime::Preedit(text, _)) => self.ui.search_preedit(text),
            WindowEvent::Ime(Ime::Disabled) => self.ui.search_preedit(String::new()),
            WindowEvent::KeyboardInput { event, device_id: _device_id, .. } => {
                // winit keeps the native key code for Android gamepad buttons.
                #[cfg(target_os = "android")]
                if let winit::keyboard::PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Android(code)) = event.physical_key
                    && let Some(button) = clannad_remake::gamepad::android_button(code)
                {
                    if self.active && !event.repeat {
                        for input in self.pad.button(_device_id, button, event.state.is_pressed(), &self.ui.settings.gamepad) {
                            let signal = self.ui.gamepad(input);
                            self.signal(signal, events);
                        }
                    }
                    return;
                }
                // 下屏的历史浮层开着时，十字键上下就是滚它。
                // 放在「重复事件过滤」之前：按住应该连续滚，而不是滚一格就停。
                #[cfg(target_os = "android")]
                if self.ui.subscreen_reading() && self.ui.subscreen_history && event.state == ElementState::Pressed {
                    let step = match event.logical_key {
                        Key::Named(NamedKey::ArrowUp) => Some(-1.),
                        Key::Named(NamedKey::ArrowDown) => Some(1.),
                        _ => None,
                    };
                    if let Some(step) = step {
                        crate::dualscreen::android::nudge(step);
                        return;
                    }
                }
                #[cfg(target_os = "android")]
                if let Some(inputs) = self.pad.navigation(_device_id, &event.logical_key) {
                    if self.active && self.ui.settings.gamepad.enabled && event.state.is_pressed() {
                        for input in inputs {
                            let signal = self.ui.gamepad(input);
                            self.signal(signal, events);
                        }
                    }
                    return;
                }
                #[cfg(target_os = "android")]
                if event.logical_key == Key::Named(NamedKey::BrowserBack) {
                    if event.state == ElementState::Pressed && !event.repeat {
                        self.android_back(events);
                    }
                    return;
                }
                let held = ui::HeldInput::Key(event.physical_key);
                if event.state == ElementState::Released {
                    if event.logical_key == Key::Named(NamedKey::Space) {
                        self.ui.release_gallery_space();
                    }
                    self.ui.release_input(held);
                    return;
                }
                self.ui.keyboard_activity();
                if self.ui.controller_key(&event.logical_key) { return; }
                if event.repeat
                    && !self.ui.text_search_active()
                    && !(matches!(self.ui.view, View::Settings | View::Fonts)
                        && matches!(
                            event.logical_key,
                            Key::Named(
                                NamedKey::ArrowLeft
                                    | NamedKey::ArrowRight
                                    | NamedKey::ArrowUp
                                    | NamedKey::ArrowDown
                                    | NamedKey::Home
                                    | NamedKey::End
                            )
                        ))
                {
                    return;
                }
                if !event.repeat
                    && let Some(name) = bindings::keyboard(&event.logical_key)
                    && self.ui.hold_skip_input(&name, held)
                {
                    return;
                }
                let signal = self.ui.key_pressed(&event.logical_key);
                self.signal(signal, events);
            }
            WindowEvent::RedrawRequested => {
                // 保底消费一次待处理的无障碍事件：任何生命周期切换与冷启动顺序下
                // 都不许把读屏状态或节点动作丢在队列里。
                #[cfg(target_os = "android")]
                self.apply_a11y_events(events);
                #[cfg(target_os = "android")]
                if !self.active || self.renderer.is_none() {
                    return;
                }
                #[cfg(target_os = "android")]
                let advance = self.original_audio.ready || self.ui.view == View::Title;
                #[cfg(not(target_os = "android"))]
                let advance = true;
                if advance && !self.works.loading() { self.ui.update(); }
                let ignore_safe_area = self.ui.ignores_safe_area();
                if let Some(renderer) = &self.renderer {
                    self.ui.set_display_bounds(
                        renderer.ui_bounds(ignore_safe_area), renderer.surface_bounds(ignore_safe_area),
                        renderer.canvas_bounds(ignore_safe_area),
                    );
                }
                let work = clannad_remake::content::active_work();
                let presenting = !self.works.loading();
                if presenting {
                    if let Err(e)=clannad_remake::overlay::begin_work_frame(&work){eprintln!("准备内容更新失败：{e}");}
                    if self.works.in_after() && matches!(self.ui.view, View::Title | View::BookTimeline)
                        && let Some(renderer)=&self.renderer {
                        self.ui.book_viewport(renderer.ui_bounds(ignore_safe_area),renderer.geometry(ignore_safe_area).0);
                    }
                }
                let frame = if presenting {self.ui.frame()} else {self.ui.tomoyo_loading_frame(self.works.message())};
                #[cfg(target_os = "android")]
                self.publish_dualscreen();
                #[cfg(target_os = "android")]
                self.publish_accessibility(ignore_safe_area);
                if let Some(renderer) = &mut self.renderer {
                    let ime_rect = self.ui.text_search_rect().map(|[x, y, w, h]| {
                        let (scale, ox, oy) = renderer.geometry(ignore_safe_area);
                        [ox + x * scale, oy + y * scale, w * scale, h * scale]
                            .map(|v| v.round() as i32)
                    });
                    if self.font_ime != ime_rect {
                        if self.font_ime.is_some() != ime_rect.is_some() {
                            renderer.window.set_ime_allowed(ime_rect.is_some());
                        }
                        if let Some([x, y, w, h]) = ime_rect {
                            renderer.window.set_ime_cursor_area(
                                winit::dpi::PhysicalPosition::new(x, y),
                                winit::dpi::PhysicalSize::new(w as u32, h as u32),
                            );
                        }
                        self.font_ime = ime_rect;
                    }
                    renderer.window.set_cursor_visible(self.ui.cursor_visible());
                    let drawn = renderer.draw(frame);
                    #[cfg(target_os = "android")]
                    if matches!(&drawn, Ok(true)) && presenting {
                        clannad_remake::overlay::confirm_healthy(&work);
                        crate::updates::cleanup_apks_after_launch();
                        if !self.works.in_after(){self.original_audio.after_present(&mut self.ui);}
                    }
                    if let Err(error) = drawn {
                        self.error = Some(format!("{error:#}"));
                        events.exit();
                        return;
                    }
                }
                self.smoke_step(events);
                self.next_frame = Instant::now() + self.frame_interval();
            }
            _ => {}
        }
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        #[cfg(target_os = "android")]
        if !self.works.in_after() && !self.works.loading() && let Err(error)=self.original_audio.poll(&mut self.ui,self.active) {
            self.error=Some(error.to_string());events.exit();return;
        }
        #[cfg(target_os = "android")]
        if !self.active {
            events.set_control_flow(ControlFlow::Wait);
            return;
        }
        #[cfg(target_os = "android")]
        if let Some(event) = self.pad.disconnected() {
            self.ui.gamepad(event);
        }
        if self.works.tick(&mut self.ui, &self.work_config) {
            self.next_frame = Instant::now();
        }
        if self.occluded || self.renderer.is_none() {
            events.set_control_flow(ControlFlow::Wait);
            return;
        }
        if Instant::now() >= self.next_frame {
            if let Some(renderer) = &self.renderer {
                renderer.window.request_redraw();
            }
            self.next_frame = Instant::now() + self.frame_interval();
        }
        events.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}
impl App {
    /// 把这一帧的阅读状态推给下屏。失败静默：下屏是可选输出。
    #[cfg(target_os = "android")]
    fn publish_dualscreen(&mut self) {
        if !self.active || !self.original_audio.ready || !self.ui.settings.subscreen_reader
            || !crate::dualscreen::attached()
        {
            self.ui.set_subscreen_history(false);
            return;
        }
        let now = Instant::now();
        if now < self.dualscreen_at {
            return;
        }
        self.dualscreen_at = now + Duration::from_millis(50);
        // 面板一开，浮层就该自己收掉：那时候上屏在演存档/设置，
        // 下屏还挂着一张对话记录只会挡住「上屏打开了面板」这句提示。
        if self.ui.view != View::Play {
            self.ui.set_subscreen_history(false);
        }
        let panel = self.ui.dualscreen_panel();
        if let Err(error) = crate::dualscreen::android::send(&panel) {
            crate::dualscreen::android::set_state(0);
            static REPORTED: std::sync::Once = std::sync::Once::new();
            REPORTED.call_once(|| eprintln!("CLANNAD_SUBSCREEN_UNAVAILABLE {error:#}"));
        }
    }

    /// 消费 Android 无障碍回调。
    ///
    /// JNI 回调线程只入队并唤醒事件循环；这里才碰 `Ui`，跨线程触碰 `Ui` 迟早
    /// 会和渲染线程抢同一份状态。
    #[cfg(target_os = "android")]
    fn apply_a11y_events(&mut self, events: &ActiveEventLoop) {
        use crate::a11y::android::AndroidEvent;
        use crate::a11y::ids::NodeId;
        use crate::settings::AccessibilityMode;
        for event in crate::a11y::android::bridge::take() {
            match event {
                AndroidEvent::ScreenReaderChanged(active) => {
                    self.a11y_screen_reader = active;
                    if active {
                        // `Off` 时即便检测到读屏也不激活：玩家明确关掉了。
                        if self.ui.settings.accessibility.mode != AccessibilityMode::Off {
                            self.ui.a11y_activate(crate::a11y::Activation::ScreenReaderDetected);
                        }
                    } else if self.ui.settings.accessibility.mode == AccessibilityMode::Auto {
                        self.ui.a11y_deactivate();
                        let _ = crate::a11y::android::bridge::stop_speech();
                    }
                }
                AndroidEvent::NodeAction {
                    node_id,
                    action,
                    custom_id,
                } => {
                    let signal = self
                        .ui
                        .a11y_perform_node_action(NodeId::from_raw(node_id), action, custom_id);
                    self.signal(signal, events);
                }
                AndroidEvent::SpeechFinished { generation } => {
                    self.ui.a11y_speech_finished(generation);
                }
            }
        }
    }

    /// 把这一帧的无障碍产物推给 Java：耳标音、脏快照与播报。
    ///
    /// 休眠态下一步都不做：零语义树、零 JNI、零 TTS、零耳标音。
    #[cfg(target_os = "android")]
    fn publish_accessibility(&mut self, ignore_safe_area: bool) {
        let active = self.ui.a11y_active();
        if active != self.a11y_reported {
            self.a11y_reported = active;
            // 停用边沿：Java 侧必须清掉残留的树。玩家在面板里把输出模式切到「关闭」
            // 而 TalkBack 还开着时，`AccessibilityHost` 自己不会重算激活状态，
            // 不清就会留下一棵焦点还在、点哪都不动的幽灵面板树。
            if !active {
                let _ = crate::a11y::android::bridge::clear_tree();
                let _ = crate::a11y::android::bridge::stop_speech();
            }
            // 主屏激活时抑制副屏：两屏各念一遍等于玩家自己和自己抢话。
            let _ = crate::a11y::android::bridge::set_subscreen_suppressed(active);
        }
        if !active {
            return;
        }
        for samples in self.ui.a11y_take_earcons() {
            self.ui.audio.play_earcon(samples);
        }
        // 渲染器没就绪时绝不能先取快照：`a11y_take_snapshot` 会吃掉脏标记，
        // 这一帧的树就永远推不出去了。
        if let Some(geometry) = self.renderer.as_ref().map(|renderer| {
            // 换算口径与 IME 坐标完全同源：分叉一次，读屏点击位置就错一次。
            let (scale, ox, oy) = renderer.geometry(ignore_safe_area);
            crate::a11y::android::Geometry::new(scale, ox, oy)
        }) && let Some(snapshot) = self.ui.a11y_take_snapshot()
        {
            let json = crate::a11y::android::encode_snapshot(&snapshot, geometry);
            if let Err(error) = crate::a11y::android::bridge::send_tree(&json) {
                static REPORTED: std::sync::Once = std::sync::Once::new();
                REPORTED.call_once(|| eprintln!("CLANNAD_A11Y_TREE_UNAVAILABLE {error:#}"));
            }
        }
        let mode = self.ui.settings.accessibility.mode;
        let screen_reader = self.a11y_screen_reader;
        for announcement in self.ui.a11y_take_announcements() {
            match crate::a11y::android::route(mode, screen_reader) {
                crate::a11y::android::Route::Speech => {
                    let request = crate::a11y::android::speech_request(
                        &announcement,
                        self.ui.settings.accessibility,
                    );
                    if let Err(error) = crate::a11y::android::bridge::speak(&request) {
                        // 送不出去就必须立刻释放这一代的通道锁，否则 BGM ducking
                        // 与 `Auto` 翻页会永远卡在「朗读还在出声」。
                        self.ui.a11y_speech_finished(announcement.generation);
                        static REPORTED: std::sync::Once = std::sync::Once::new();
                        REPORTED.call_once(|| {
                            eprintln!("CLANNAD_A11Y_SPEECH_UNAVAILABLE {error:#}")
                        });
                    }
                }
                crate::a11y::android::Route::Host => {
                    let assertive = matches!(announcement.live, accesskit::Live::Assertive);
                    if let Err(error) =
                        crate::a11y::android::bridge::announce(&announcement.text, assertive)
                    {
                        static REPORTED: std::sync::Once = std::sync::Once::new();
                        REPORTED.call_once(|| {
                            eprintln!("CLANNAD_A11Y_ANNOUNCE_UNAVAILABLE {error:#}")
                        });
                    }
                }
                crate::a11y::android::Route::Drop => {}
            }
        }
    }

    /// 处理下屏点击。所有指令都复用手柄/触屏同一条 `Action` 通路，
    /// 不另开一套「副屏专用」的推进逻辑——两套真相迟早会分叉。
    #[cfg(target_os = "android")]
    fn apply_subscreen_commands(&mut self, events: &ActiveEventLoop) {
        use crate::dualscreen::{Cmd, Target};
        for command in crate::dualscreen::android::take() {
            if !self.active || !self.original_audio.ready || !self.ui.subscreen_reading() {
                break;
            }
            if self.ui.view != View::Play && !matches!(command, Cmd::Back | Cmd::Theme(_) | Cmd::Up | Cmd::Down | Cmd::Left | Cmd::Right) {
                continue;
            }
            // 十字键先分流：它要的是「移动光标」，和 Advance/Rollback 不是一回事。
            if let Some(key) = command.arrow() {
                // 浮层开着时上下不是「移动光标」，是滚那张列表。
                if self.ui.subscreen_history
                    && matches!(command, Cmd::Up | Cmd::Down)
                {
                    crate::dualscreen::android::nudge(if command == Cmd::Up {
                        -1.
                    } else {
                        1.
                    });
                    continue;
                }
                let signal = self.ui.key_pressed(&key);
                self.signal(signal, events);
                continue;
            }
            let options = self.ui.director.choice_options().len();
            let action = match command {
                // A delayed tap on the previous line must not pick a new choice.
                Cmd::Advance if options > 0 => continue,
                Cmd::Advance => Action::Advance,
                Cmd::Rollback => Action::Rollback,
                Cmd::Up | Cmd::Down | Cmd::Left | Cmd::Right => continue,
                Cmd::Choose(index) if index < options && self.ui.subscreen_shows_choices() => Action::Choice(index),
                Cmd::Choose(_) => continue,
                Cmd::ToggleAuto => Action::Auto,
                Cmd::ToggleSkip => Action::Skip,
                Cmd::Replay => Action::Replay,
                // 下屏在面板态只留一个「返回」：上屏开着存档/设置，玩家
                // 总不能为了退出来再去摸机器上的实体键。
                Cmd::Back => Action::Back,
                // 历史浮层画在下屏，上屏不动——所以这里只改一个开关，不派 `Action`。
                Cmd::History(open) => {
                    self.ui.set_subscreen_history(open);
                    continue;
                }
                Cmd::Theme(theme) => {
                    if self.ui.settings.subscreen_theme != theme {
                        self.ui.settings.subscreen_theme = theme;
                        self.ui.save_settings();
                        // 下屏下个 tick 就会拿到新主题；这里唤醒一次，
                        // 不用等下一次剧情推进或 20 Hz 的例行推送。
                    }
                    continue;
                }
                Cmd::Open(Target::Pause) => Action::Open(View::Pause),
                Cmd::Open(Target::Save) => Action::Open(View::Save),
                Cmd::Open(Target::Load) => Action::Open(View::Load),
            };
            let signal = self.ui.perform(action);
            self.signal(signal, events);
        }
    }

    #[cfg(target_os = "android")]
    fn android_back(&mut self, events: &ActiveEventLoop) {
        if !self.original_audio.ready {return;}
        if self.ui.subscreen_history && self.ui.subscreen_reading() {
            self.ui.set_subscreen_history(false);
            return;
        }
        self.cancel_android_touch();
        let signal = self.ui.android_back();
        self.signal(signal, events);
    }

    fn frame_interval(&self) -> Duration {
        Duration::from_millis(if self.ui.settings.reduce_cpu { 33 } else { 16 })
    }
}
#[cfg(not(target_os = "android"))]
pub fn desktop_main() -> Result<()> {
    let smoke = std::env::args().any(|a| a == "--smoke-test");
    anyhow::ensure!(
        !(std::env::args().any(|a| a == "--x11") && std::env::args().any(|a| a == "--wayland")),
        "请只选择一种 Linux 窗口后端：--x11 或 --wayland"
    );
    let save_dir = if smoke {
        std::env::temp_dir().join(format!("clannad-runtime-smoke-{}", std::process::id()))
    } else {
        clannad_remake::persistence::save_directory()?
    };
    let mut ui = Ui::new(save_dir.clone())?;
    if std::env::args().any(|a| a == "--preview") {
        ui.perform(Action::Start(true));
    }
    if std::env::args().any(|a| a == "--timeline") {
        ui.perform(Action::Open(View::Timeline));
    }
    if std::env::args().any(|a| a == "--gallery") {
        ui.perform(Action::Open(View::Scenes));
    }
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--verbose-audio") {
        ui.enable_verbose_audio_diagnostics();
    }
    if let Some(position) = args.iter().position(|a| a == "--calendar") {
        let day = args
            .get(position + 1)
            .context("--calendar 后需要四位日期，例如 0428")?;
        ui.perform(Action::Calendar(day.clone()));
    }
    if let Some(position) = args.iter().position(|a| a == "--shot") {
        let key = args.get(position + 1).context("--shot 后需要场景名称")?;
        let node = OPENING_SHOTS
            .iter()
            .find(|(name, _, _)| name == key)
            .map(|(_, _, node)| node.to_string())
            .or_else(|| {
                ui.engine
                    .story
                    .nodes
                    .iter()
                    .find(|n| n.id == *key)
                    .map(|n| n.id.clone())
            })
            .context("未知场景，可用开场场景名称或剧情节点编号")?;
        ui.perform(Action::Jump(node));
    }
    let mut builder = EventLoop::builder();
    #[cfg(target_os = "linux")]
    if std::env::args().any(|a| a == "--x11") {
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_x11();
    }
    #[cfg(target_os = "linux")]
    if std::env::args().any(|a| a == "--wayland") {
        use winit::platform::wayland::EventLoopBuilderExtWayland;
        builder.with_wayland();
    }
    run(builder.build()?, ui, smoke, save_dir)
}

#[cfg(not(target_os = "android"))]
fn run(event_loop: EventLoop<()>, ui: Ui, smoke: bool, save_dir: std::path::PathBuf) -> Result<()> {
    let mut app = App::new(ui, smoke);
    event_loop.run_app(&mut app)?;
    if smoke {
        let _ = std::fs::remove_dir_all(save_dir);
    }
    if let Some(error) = app.error {
        anyhow::bail!(error)
    }
    Ok(())
}

#[cfg(target_os = "android")]
impl App {
    fn cancel_android_touch(&mut self) {
        self.touch = None;
        self.gestures.clear();
        self.ui.cancel_touch();
    }

    fn set_android_active(&mut self, active: bool) {
        if self.active == active {
            return;
        }
        self.active = active;
        #[cfg(target_os = "android")]
        if !active {
            self.ui.defer_apk_install();
            self.pad.suspend();
            self.ui.gamepad(clannad_remake::gamepad::Event::Reset);
        }
        self.next_frame = Instant::now();
        if active {
            if self.original_audio.ready && !self.ui.audio.set_stream_active(true) {
                self.ui.start_audio();
            }
            self.ui.reset_frame_clock();
        } else {
            self.cancel_android_touch();
            self.ui.audio.set_stream_active(false);
            if self.ui.view != View::Title {
                self.ui.autosave();
            }
        }
    }

    fn android_touch(&mut self, touch: winit::event::Touch, events: &ActiveEventLoop) {
        use crate::touch::{Area, Phase};
        use winit::event::TouchPhase;
        // Android reports both touch and stick motion as Touch::Moved. Never
        // infer a controller from a debug-formatted device ID or a pixel drag.
        if self.ui.subscreen_reading()
            && self.ui.settings.gamepad.enabled
            && self.pad.reader_axis(&touch, self.gestures.has_contacts())
        {
            if let Some(command) = self.pad_command(&touch) {
                crate::dualscreen::android::push(command);
            }
            return;
        }
        let Some(renderer) = self.renderer.as_ref() else {
            return;
        };
        let ignore_safe_area = self.ui.ignores_safe_area();
        let p = renderer.logical_pointer(touch.location.x as f32, touch.location.y as f32, ignore_safe_area);
        let inside = renderer.touch_in_bounds(touch.location.x as f32, touch.location.y as f32, ignore_safe_area);
        if touch.phase == TouchPhase::Started { self.ui.mouse_activity(); }
        let phase = match touch.phase {
            TouchPhase::Started => Phase::Start,
            TouchPhase::Moved => Phase::Move,
            TouchPhase::Ended => Phase::End,
            TouchPhase::Cancelled => Phase::Cancel,
        };
        let area = if self.ui.dialogue_touch_available() {
            Area::Dialogue
        } else if inside && self.ui.timeline_pinch_allowed(p) {
            Area::Timeline
        } else {
            Area::Other
        };
        let gesture = self.gestures.update(touch.id, phase, p, area, Instant::now());
        if gesture.began {
            self.touch = None;
            self.ui.cancel_touch();
        }
        if let Some(pinch) = gesture.pinch {
            self.ui.timeline_pinch(pinch);
        }
        if let Some(tap) = gesture.tap
            // 系统读屏激活时双指轻点是 TalkBack 的手势：不能再让游戏把它当成
            // 「隐藏对话框」，否则读屏玩家一划就把自己正在听的台词关掉。
            // 只开内置自发声、没开 TalkBack 的玩家不受影响：那双指轻点仍归游戏。
            && !(matches!(tap, crate::touch::Tap::TwoFingers)
                && self.a11y_screen_reader
                && self.ui.a11y_active())
            && self.ui.apply_dialogue_tap(tap)
        {
            self.touch = None;
            self.ui.cancel_touch();
            renderer.window.request_redraw();
            return;
        }
        if gesture.suppress {
            return;
        }
        if touch.phase == TouchPhase::Started {
            if self.touch.is_none() && inside {
                let deferred = self.ui.defer_dialogue_touch_press();
                self.touch = Some(TouchPress {
                    id: touch.id,
                    anchor: p,
                    scrolled: false,
                    deferred,
                });
                self.ui.pointer_moved(p);
                if !deferred {
                    self.ui.mouse_pressed(MouseButton::Left);
                }
            }
            return;
        }
        let Some(press) = self.touch.as_mut() else {
            return;
        };
        if press.id != touch.id {
            return;
        }
        match touch.phase {
            TouchPhase::Moved => {
                self.ui.pointer_moved(p);
                let dy = p.1 - press.anchor.1;
                if self.ui.touch_scrollable() && dy.abs() >= 32. {
                    self.ui.wheel(dy.signum());
                    press.scrolled = true;
                    press.anchor = p;
                }
            }
            TouchPhase::Ended if !press.scrolled && inside => {
                let deferred = press.deferred;
                self.touch = None;
                if deferred && gesture.tap.is_none() {
                    self.ui.cancel_touch();
                    return;
                }
                self.ui.pointer_moved(p);
                if deferred {
                    self.ui.mouse_pressed(MouseButton::Left);
                }
                let signal = self
                    .ui
                    .mouse_released(MouseButton::Left, renderer.presented_artwork());
                self.signal(signal, events);
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.ui.cancel_touch();
                self.touch = None;
            }
            _ => {}
        }
    }
}

#[cfg(target_os = "android")]
static EXIT_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "android")]
static BACK_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "android")]
static WAKE_GAME: std::sync::OnceLock<winit::event_loop::EventLoopProxy<()>> =
    std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub(crate) fn wake_android() {
    if let Some(proxy) = WAKE_GAME.get() { let _ = proxy.send_event(()); }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_setInsets(
    _env: *mut std::ffi::c_void, _class: *mut std::ffi::c_void,
    left: i32, top: i32, right: i32, bottom: i32,
) {
    render::layout::set_insets([left, top, right, bottom]);
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_requestBack(
    _env: *mut std::ffi::c_void, _class: *mut std::ffi::c_void,
) {
    BACK_REQUESTED.store(true, std::sync::atomic::Ordering::Release);
    if let Some(proxy) = WAKE_GAME.get() { let _ = proxy.send_event(()); }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_requestExit(
    _env: *mut std::ffi::c_void,
    _class: *mut std::ffi::c_void,
) {
    EXIT_REQUESTED.store(true, std::sync::atomic::Ordering::Release);
    if let Some(proxy) = WAKE_GAME.get() {
        let _ = proxy.send_event(());
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_subscreenState(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
    state: jni::sys::jint,
) {
    crate::dualscreen::android::set_state(state);
}

/// 副屏点击的入口。运行在 Java UI 线程，只做解析和入队，
/// 真正的状态推进留给事件循环线程，避免跨线程碰 `Ui`。
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_subscreenCommand(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
    raw: jni::objects::JString,
) {
    let Ok(value) = env.get_string(&raw) else { return };
    let value: String = value.into();
    if let Some(command) = crate::dualscreen::Cmd::parse(&value) {
        crate::dualscreen::android::push(command);
    }
}

/// 读屏状态变化（触摸浏览或语音反馈服务）。运行在 Java UI 线程，只入队。
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_a11yScreenReaderState(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
    active: jni::sys::jboolean,
) {
    crate::a11y::android::bridge::push(crate::a11y::android::AndroidEvent::ScreenReaderChanged(
        active != 0,
    ));
}

/// 读屏对某个虚拟节点执行了动作。`custom_id` 为 `-1` 表示只有标准动作。
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_a11yNodeAction(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
    node_id: jni::sys::jlong,
    action: jni::sys::jint,
    custom_id: jni::sys::jint,
) {
    use crate::a11y::android::{action_from_code, AndroidEvent, NO_CUSTOM_ACTION};
    let Some(action) = action_from_code(action) else {
        return;
    };
    // Java 侧 `Json.id` 保留完整无符号 64 位位模式：最高位为 1 的节点 id 传过来是负的
    // jlong，必须原样按位重解释，不能当成「非法」丢掉。只有 0 永远不是合法节点 id
    // （`NodeId::root` 至少带 `view::WINDOW` 位段），用它当哨兵。
    if node_id == 0 {
        return;
    }
    crate::a11y::android::bridge::push(AndroidEvent::NodeAction {
        node_id: node_id as u64,
        action,
        custom_id: (custom_id != NO_CUSTOM_ACTION).then_some(custom_id),
    });
}

/// 内置 TTS 的一条播报结束。成功、失败与被打断都必须回调：
/// 漏一条就等于永久泄漏 Rust 侧的 `audio.narrating()` 通道锁。
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_a11ySpeechFinished(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
    generation: jni::sys::jlong,
) {
    if generation < 0 {
        return;
    }
    crate::a11y::android::bridge::push(crate::a11y::android::AndroidEvent::SpeechFinished {
        generation: generation as u64,
    });
}

// Android synchronously waits for lifecycle acknowledgements. Keep polling while
// the 100k-node story and direction indexes are being prepared on a worker.
#[cfg(target_os = "android")]
struct AndroidStartup {
    story: std::sync::mpsc::Receiver<Result<ui::LoadedStory>>,
    saves: std::path::PathBuf,
    surface_ready: bool,
    game: Option<App>,
}

#[cfg(target_os = "android")]
impl ApplicationHandler for AndroidStartup {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        self.surface_ready = true;
        if let Some(game) = &mut self.game {
            game.resumed(events);
        }
    }

    fn suspended(&mut self, events: &ActiveEventLoop) {
        self.surface_ready = false;
        if let Some(game) = &mut self.game {
            game.suspended(events);
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(game) = &mut self.game {
            game.window_event(events, id, event);
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, _: ()) {
        if EXIT_REQUESTED.load(std::sync::atomic::Ordering::Acquire) {
            events.exit();
            return;
        }
        if let Some(game) = &mut self.game {
            if BACK_REQUESTED.swap(false, std::sync::atomic::Ordering::AcqRel) {
                game.android_back(events);
            }
            game.apply_a11y_events(events);
            game.apply_subscreen_commands(events);
            if let Some(renderer) = &game.renderer { renderer.window.request_redraw(); }
            return;
        }
        let result = match self.story.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(error) => Err(error).context("Android story loader stopped"),
        };
        let loaded = result.and_then(|story| Ui::from_story(self.saves.clone(), story));
        match loaded {
            Ok(ui) => {
                let mut game = App::new(ui, false);
                if self.surface_ready {
                    game.resumed(events);
                }
                if BACK_REQUESTED.swap(false, std::sync::atomic::Ordering::AcqRel) {
                    game.android_back(events);
                }
                // 启动期间入队的读屏状态必须在这里消费掉：`AccessibilityHost.attach()`
                // 远早于十万行剧情加载完，冷启动时那一次 `a11yScreenReaderState(true)`
                // 已经躺在队列里。不在这里取，盲人玩家开着 TalkBack 打开游戏会整局休眠。
                game.apply_a11y_events(events);
                game.apply_subscreen_commands(events);
                self.game = Some(game);
            }
            Err(error) => {
                eprintln!("CLANNAD story: {error:#}");
                events.exit();
            }
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if let Some(game) = &mut self.game {
            game.about_to_wait(events);
        } else {
            events.set_control_flow(ControlFlow::Wait);
        }
    }
}

#[cfg(target_os = "android")]
fn finish_android_activity(app: &android_activity::AndroidApp) -> Result<()> {
    use android_activity::{MainEvent, PollEvent};

    // When Android initiated destruction, winit may already have consumed Destroy.
    if EXIT_REQUESTED.load(std::sync::atomic::Ordering::Acquire) {
        return Ok(());
    }
    crate::android_bridge::with_env(|env, activity| {
        env.call_method(activity, "finishGame", "()V", &[])?;
        Ok(())
    })?;

    // NativeActivity synchronously waits for Pause, window teardown and Stop.
    // Returning from android_main first leaves the UI thread waiting forever.
    let mut destroyed = false;
    while !destroyed {
        app.poll_events(None, |event| {
            if matches!(event, PollEvent::Main(MainEvent::Destroy)) {
                destroyed = true;
            }
        });
    }
    Ok(())
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    let launch = || -> Result<()> {
        crate::android_bridge::init(&app)?;
        crate::asset_data::mount(&app)?;
        eprintln!("CLANNAD_AUDIO_POLICY_EXTERNAL_ORIGINAL_V1 CLANNAD_EXTERNAL_CONTENT_V1");
        let _ = crate::persistence::APP_FILES.set(app.internal_data_path().context("Missing application files directory")?);
        for work in [clannad_update::WorkId::Main, clannad_update::WorkId::TomoyoAfter, clannad_update::WorkId::Hikari] {
            if let Err(e) = crate::overlay::init_work(work, None) {eprintln!("初始化内容更新失败：{e}");}
        }
        if let Err(error) = render::hd_art::android::restore() {
            eprintln!("Android HD initialization: {error:#}; using bundled artwork");
        }
        crate::audio::documents::init(&app)?;
        let saves = app
            .internal_data_path()
            .context("Missing application files directory")?
            .join("saves");
        let events = EventLoop::builder().with_android_app(app.clone()).build()?;
        let proxy = events.create_proxy();
        let _ = WAKE_GAME.set(proxy.clone());
        if EXIT_REQUESTED.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }
        let (tx, story) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("story-loader".into())
            .spawn(move || {
                let _ = tx.send(ui::LoadedStory::load());
                let _ = proxy.send_event(());
            })?;
        let mut startup = AndroidStartup {
            story,
            saves,
            surface_ready: false,
            game: None,
        };
        let result = events.run_app(&mut startup);
        // Android can destroy the activity without going through Signal::Quit.
        crate::updates::shutdown();
        result?;
        if let Some(error) = startup.game.and_then(|game| game.error) {
            anyhow::bail!(error);
        }
        Ok(())
    };
    if let Err(error) = launch() {
        eprintln!("CLANNAD startup: {error:#}");
    }
    if let Err(error) = finish_android_activity(&app) {
        eprintln!("CLANNAD shutdown: {error:#}");
    }
}

/// Translate stick motion only after the controller has identified itself by a button.
#[cfg(target_os = "android")]
impl App {
    fn pad_command(&mut self, touch: &winit::event::Touch) -> Option<crate::dualscreen::Cmd> {
        use crate::dualscreen::Cmd;
        static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
        let x = touch.location.x as f32;
        let y = touch.location.y as f32;
        // 菜单类页面（暂停 / 存档 / 设置 / 标题）和选项界面里，方向就是「移动光标」。
        // 这时再用「下 = 推进」会直接把玩家的选择吞掉，所以先按方向键走。
        let navigating = self.ui.view != View::Play
            || !self.ui.director.choice_options().is_empty();
        let command = if navigating {
            if x <= -0.55 {
                Some(Cmd::Left)
            } else if x >= 0.55 {
                Some(Cmd::Right)
            } else if y <= -0.55 {
                Some(Cmd::Up)
            } else if y >= 0.55 {
                Some(Cmd::Down)
            } else {
                None
            }
        } else if y > 0.55 {
            Some(Cmd::Advance)
        } else if y < -0.55 {
            Some(Cmd::History(true))
        } else if x < -0.55 {
            Some(Cmd::Rollback)
        } else if x > 0.55 {
            Some(Cmd::Advance)
        } else {
            None
        };
        match command {
            // 回中：立刻重新上膛。推一次走一格，跟按键一样。
            None => {
                if let Ok(mut last) = LAST.lock() {
                    *last = None;
                }
                None
            }
            // 去抖按时间窗口判，不再依赖「回中」那条事件。
            //
            // 原来靠事件上膛（收到 y=0 才允许下一次），真机实测偶尔会丢回中：
            // 内核/InputReader 把 1→0→1 合批，或者两次间隔太短，于是下一推被
            // 白白吞掉——表现就是「连推五下只走四格」。这里改成「离上次指令
            // 超过 220ms 就放行」，漏一条回中也只是多走一格，不会再吞。
            Some(command) => {
                let Ok(mut last) = LAST.lock() else {
                    return Some(command);
                };
                let ready = last.map_or(true, |at: Instant| {
                    at.elapsed() > Duration::from_millis(220)
                });
                if ready {
                    *last = Some(Instant::now());
                    Some(command)
                } else {
                    None
                }
            }
        }
    }
}
