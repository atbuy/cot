//! Fullscreen windows, one per monitor, that show the frozen frame and
//! let the user pick a region of it.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gtk::gdk::{self, RGBA};
use gtk::gio::{self, prelude::*};
use gtk::glib::{self, subclass::prelude::*};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{graphene, EventControllerKey, EventControllerLegacy};
#[cfg(windows)]
use gdk4_win32::Win32Surface;
#[cfg(target_os = "linux")]
use gdk4_x11::X11Surface;
#[cfg(target_os = "linux")]
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::backend::Backend;
use crate::geometry::{to_image_pixels, Rect};
use crate::image::{Effect, Image};
use crate::palette::{self, Overrides};
use crate::render::{self, BarState, Capture};
use crate::settings::Settings;
use crate::toolbar::{Button, Mode};
#[cfg(windows)]
use crate::win32;
use crate::windows;
use crate::workspace::{Action, Key, Outcome, Workspace};
#[cfg(target_os = "linux")]
use crate::x11;

/// Physical keys for shortcuts, so they work on non-Latin layouts too. These
/// are evdev codes plus 8, as X11 and Wayland number keys.
#[cfg(target_os = "linux")]
mod keycode {
    pub const Z: u32 = 52;
    pub const Y: u32 = 29;
    pub const S: u32 = 39;
    pub const C: u32 = 54;
}

/// Windows virtual-key codes, which stay on the Latin letters in most layouts.
#[cfg(windows)]
mod keycode {
    pub const Z: u32 = 0x5A;
    pub const Y: u32 = 0x59;
    pub const S: u32 = 0x53;
    pub const C: u32 = 0x43;
}

const TOOLTIP_DELAY: Duration = Duration::from_millis(500);
#[cfg(target_os = "linux")]
const FOCUS_CHECK: Duration = Duration::from_millis(50);

fn rgb(hex: u32) -> RGBA {
    let [_, r, g, b] = hex.to_be_bytes();
    RGBA::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
}

const DIM: RGBA = RGBA::new(0.0, 0.0, 0.0, 0.4);
const BORDER: f32 = 2.0;
const HANDLE: f32 = 10.0;
const HANDLE_CORE: f32 = 6.0;

/// State shared by the windows of all monitors.
pub struct Session {
    app: gtk::Application,
    frame: Rc<Image>,
    bounds: Rect,
    /// Finished blurs and pixelates, so each is only computed once.
    effects: RefCell<HashMap<(Effect, Rect), Option<gdk::Texture>>>,
    views: RefCell<Vec<FrozenView>>,
    workspace: RefCell<Workspace>,
    cursor: Cell<&'static str>,
    tooltip_timer: RefCell<Option<(Button, glib::SourceId)>>,
    result: Cell<Option<(Rect, Action)>>,
}

impl Session {
    fn selection(&self) -> Option<Rect> {
        self.workspace.borrow().displayed_selection()
    }

    fn effect_texture(&self, effect: Effect, rect: Rect) -> Option<gdk::Texture> {
        self.effects
            .borrow_mut()
            .entry((effect, rect))
            .or_insert_with(|| {
                let area = to_image_pixels(&rect, &self.bounds, self.frame.width);
                let scale = f64::from(self.frame.width) / f64::from(self.bounds.w);
                self.frame.redacted(&area, effect, scale).map(texture_of)
            })
            .clone()
    }

    fn redraw(&self) {
        palette::set(self.workspace.borrow().palette());
        for view in self.views.borrow().iter() {
            view.queue_draw();
        }
    }

    fn update_cursor(&self) {
        let name = self.workspace.borrow().cursor();
        if self.cursor.replace(name) != name {
            for view in self.views.borrow().iter() {
                view.set_cursor_from_name(Some(name));
            }
        }
    }

    /// Keeps the delay timer running for the button being waited on, if any.
    fn sync_tooltip_timer(self: &Rc<Self>) {
        let pending = self.workspace.borrow().pending_tooltip();
        let mut timer = self.tooltip_timer.borrow_mut();
        if timer.as_ref().map(|(button, _)| *button) == pending {
            return;
        }
        if let Some((_, source)) = timer.take() {
            source.remove();
        }
        if let Some(button) = pending {
            let session = self.clone();
            let source = glib::timeout_add_local_once(TOOLTIP_DELAY, move || {
                // A timer that has fired must not be removed, only forgotten.
                session.tooltip_timer.borrow_mut().take();
                session.workspace.borrow_mut().show_tooltip(button);
                session.redraw();
            });
            *timer = Some((button, source));
        }
    }

    fn refresh(self: &Rc<Self>) {
        self.redraw();
        self.update_cursor();
        self.sync_tooltip_timer();
    }

    fn apply(&self, outcome: Outcome) {
        match outcome {
            Outcome::Continue => {}
            Outcome::SaveSettings => {
                if let Err(e) = self.workspace.borrow().settings().save() {
                    eprintln!("cot: could not save settings: {e}");
                }
            }
            Outcome::Cancel => self.finish(None),
            Outcome::Finish(rect) => self.finish(Some((rect, Action::Copy))),
            Outcome::Save(rect) => self.finish(Some((rect, Action::Save))),
        }
    }

    fn finish(&self, result: Option<(Rect, Action)>) {
        self.result.set(result);
        self.app.quit();
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FrozenView {
        pub texture: OnceCell<gdk::Texture>,
        pub monitor: OnceCell<Rect>,
        pub session: OnceCell<Rc<Session>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FrozenView {
        const NAME: &'static str = "CotFrozenView";
        type Type = super::FrozenView;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for FrozenView {}

    impl WidgetImpl for FrozenView {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let (Some(texture), Some(monitor), Some(session)) =
                (self.texture.get(), self.monitor.get(), self.session.get())
            else {
                return;
            };
            let widget = self.obj();
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            let whole = graphene::Rect::new(0.0, 0.0, width, height);
            snapshot.append_texture(texture, &whole);

            let selection = session.selection();
            let Some(clipped) = selection.and_then(|s| s.intersect(monitor)) else {
                snapshot.append_color(&DIM, &whole);
                self.draw_magnifier(snapshot, session, monitor);
                return;
            };

            // Dim the four bands around the part of the selection on this monitor.
            let left = (clipped.x - monitor.x) as f32;
            let top = (clipped.y - monitor.y) as f32;
            let right = left + clipped.w as f32;
            let bottom = top + clipped.h as f32;
            for (x, y, w, h) in [
                (0.0, 0.0, width, top),
                (0.0, bottom, width, height - bottom),
                (0.0, top, left, bottom - top),
                (right, top, width - right, bottom - top),
            ] {
                snapshot.append_color(&DIM, &graphene::Rect::new(x, y, w, h));
            }

            self.draw_annotations(snapshot, session, monitor, &clipped);

            // Unclipped, so no edge is drawn where a selection continues on
            // the next monitor. An edge flush with the screen is drawn inside,
            // as there is nowhere outside it to draw.
            let Some(sel) = selection else { return };
            let x = (sel.x - monitor.x) as f32;
            let y = (sel.y - monitor.y) as f32;
            let (w, h) = (sel.w as f32, sel.h as f32);
            let outer_left = if sel.x == monitor.x { x } else { x - BORDER };
            let outer_right = if sel.right() == monitor.right() { x + w } else { x + w + BORDER };
            let outer_top = if sel.y == monitor.y { y } else { y - BORDER };
            let outer_bottom = if sel.bottom() == monitor.bottom() { y + h } else { y + h + BORDER };
            let (outer_w, outer_h) = (outer_right - outer_left, outer_bottom - outer_top);
            for (bx, by, bw, bh) in [
                (outer_left, outer_top, outer_w, BORDER),
                (outer_left, outer_bottom - BORDER, outer_w, BORDER),
                (outer_left, outer_top, BORDER, outer_h),
                (outer_right - BORDER, outer_top, BORDER, outer_h),
            ] {
                snapshot.append_color(&rgb(palette::active().selection), &graphene::Rect::new(bx, by, bw, bh));
            }

            if session.workspace.borrow().shows_handles() {
                draw_handles(snapshot, (x, y, w, h), (width, height));
            }

            if monitor.contains((sel.x, sel.y)) {
                self.draw_size_label(snapshot, &sel, session, x, y);
            }

            self.draw_toolbar(snapshot, session, monitor);
            self.draw_magnifier(snapshot, session, monitor);
        }
    }

    /// A cairo context for an area of this monitor, in global coordinates.
    fn global_cairo(snapshot: &gtk::Snapshot, area: &Rect, monitor: &Rect) -> gtk::cairo::Context {
        let local = graphene::Rect::new(
            (area.x - monitor.x) as f32,
            (area.y - monitor.y) as f32,
            area.w as f32,
            area.h as f32,
        );
        let cr = snapshot.append_cairo(&local);
        cr.translate(f64::from(-monitor.x), f64::from(-monitor.y));
        cr
    }

    impl FrozenView {
        fn draw_annotations(&self, snapshot: &gtk::Snapshot, session: &Session, monitor: &Rect, clipped: &Rect) {
            let workspace = session.workspace.borrow();
            let editor = workspace.editor();
            if editor.done().is_empty() && editor.in_progress().is_none() {
                return;
            }

            let area = |r: &Rect| {
                graphene::Rect::new((r.x - monitor.x) as f32, (r.y - monitor.y) as f32, r.w as f32, r.h as f32)
            };
            snapshot.push_clip(&area(clipped));
            for (effect, rect) in editor.done().iter().filter_map(|shape| shape.effect()) {
                if rect.intersect(monitor).is_some() {
                    if let Some(texture) = session.effect_texture(effect, rect) {
                        snapshot.append_texture(&texture, &area(&rect));
                    }
                }
            }
            snapshot.pop();

            let cr = global_cairo(snapshot, clipped, monitor);
            let finished = editor.done().iter().map(|shape| (shape, false));
            let current = editor.in_progress().map(|shape| (shape, true));
            for (shape, in_progress) in finished.chain(current) {
                if let Err(e) = render::draw_shape(&cr, shape, in_progress) {
                    eprintln!("cot: could not draw annotation: {e}");
                }
            }
        }

        fn draw_magnifier(&self, snapshot: &gtk::Snapshot, session: &Session, monitor: &Rect) {
            let workspace = session.workspace.borrow();
            let Some(magnifier) = workspace.magnifier() else { return };
            if !monitor.contains(magnifier.center) {
                return;
            }
            let (x, y) = magnifier.center;
            let source = to_image_pixels(&Rect { x, y, w: 1, h: 1 }, &session.bounds, session.frame.width);
            let cr = global_cairo(snapshot, &magnifier.rect, monitor);
            if let Err(e) = render::draw_magnifier(&cr, &magnifier, &session.frame, (source.x, source.y)) {
                eprintln!("cot: could not draw magnifier: {e}");
            }
        }

        fn draw_toolbar(&self, snapshot: &gtk::Snapshot, session: &Session, monitor: &Rect) {
            let workspace = session.workspace.borrow();
            let Some(bar) = workspace.toolbar() else { return };
            if bar.rect.intersect(monitor).is_none() {
                return;
            }
            let editor = workspace.editor();
            let state = BarState {
                tool: editor.tool(),
                can_undo: editor.can_undo(),
                can_redo: editor.can_redo(),
                settings_open: workspace.settings_open(),
                hover: workspace.hover(),
                after_select: workspace.settings().after_select,
                magnifier: workspace.settings().magnifier,
                theme: workspace.settings().theme,
                overrides: workspace.overrides(),
                record_audio: workspace.settings().record_audio,
                record_microphone: workspace.settings().record_microphone,
            };
            let cr = global_cairo(snapshot, &bar.rect, monitor);
            if let Err(e) = render::draw_toolbar(&cr, &bar, &state) {
                eprintln!("cot: could not draw toolbar: {e}");
            }
            if workspace.settings_open() {
                let panel = bar.panel();
                let cr = global_cairo(snapshot, &panel.rect, monitor);
                if let Err(e) = render::draw_settings(&cr, &panel, &state) {
                    eprintln!("cot: could not draw settings: {e}");
                }
            }
            if let Some(button) = workspace.tooltip() {
                let layout = self.obj().create_pango_layout(Some(button.label()));
                layout.set_font_description(Some(&render::label_font()));
                let Some(rect) = bar.tooltip_rect(button, layout.pixel_size(), workspace.settings_open()) else {
                    return;
                };
                let cr = global_cairo(snapshot, &rect, monitor);
                if let Err(e) = render::draw_tooltip(&cr, &rect, button.label()) {
                    eprintln!("cot: could not draw tooltip: {e}");
                }
            }
        }

        /// Shows the size in output pixels, so it matches the saved image.
        fn draw_size_label(&self, snapshot: &gtk::Snapshot, sel: &Rect, session: &Session, x: f32, y: f32) {
            const PAD: f32 = 6.0;
            let image_width = (session.bounds.w as f64 * self.scale()).round() as u32;
            let px = to_image_pixels(sel, &session.bounds, image_width);
            let layout = self.obj().create_pango_layout(Some(&format!("{} × {}", px.w, px.h)));
            let (text_w, text_h) = layout.pixel_size();
            let (box_w, box_h) = (text_w as f32 + 2.0 * PAD, text_h as f32 + PAD);

            let above = y - BORDER - box_h - 4.0;
            let box_y = if above >= 0.0 { above } else { y + 4.0 };
            let box_x = x.max(4.0);

            snapshot.append_color(&rgb(palette::active().surface), &graphene::Rect::new(box_x, box_y, box_w, box_h));
            snapshot.save();
            snapshot.translate(&graphene::Point::new(box_x + PAD, box_y + PAD / 2.0));
            snapshot.append_layout(&layout, &rgb(palette::active().text));
            snapshot.restore();
        }

        fn scale(&self) -> f64 {
            match (self.texture.get(), self.monitor.get()) {
                (Some(texture), Some(monitor)) => texture.width() as f64 / monitor.w as f64,
                _ => 1.0,
            }
        }
    }
}

/// Draws the eight handles, keeping those on a screen edge fully visible.
fn draw_handles(snapshot: &gtk::Snapshot, (x, y, w, h): (f32, f32, f32, f32), (max_x, max_y): (f32, f32)) {
    let inset = |c: f32, max: f32| {
        if c == 0.0 {
            HANDLE / 2.0
        } else if c == max {
            max - HANDLE / 2.0
        } else {
            c
        }
    };
    let square = |cx: f32, cy: f32, size: f32| {
        graphene::Rect::new(cx - size / 2.0, cy - size / 2.0, size, size)
    };
    for hx in [x, x + w / 2.0, x + w] {
        for hy in [y, y + h / 2.0, y + h] {
            if hx == x + w / 2.0 && hy == y + h / 2.0 {
                continue;
            }
            let (cx, cy) = (inset(hx, max_x), inset(hy, max_y));
            snapshot.append_color(&rgb(palette::active().selection), &square(cx, cy, HANDLE));
            snapshot.append_color(&rgb(palette::active().text), &square(cx, cy, HANDLE_CORE));
        }
    }
}

glib::wrapper! {
    pub struct FrozenView(ObjectSubclass<imp::FrozenView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// Shows the frozen frame and blocks until the user has chosen. Returns the
/// region in image pixels, with the settings as the user left them, or
/// `None` if they cancelled.
pub fn select_region(
    frame: Rc<Image>,
    mode: Mode,
    settings: Settings,
    overrides: Overrides,
    backend: Backend,
) -> Result<Option<(Capture, Action, Settings)>, String> {
    gtk::init().map_err(|e| format!("could not initialize GTK: {e}"))?;
    let display = gdk::Display::default().ok_or("no display")?;
    let monitors: Vec<gdk::Monitor> = display
        .monitors()
        .iter::<gdk::Monitor>()
        .collect::<Result<_, _>>()
        .map_err(|e| format!("could not list monitors: {e}"))?;
    let geometry = |m: &gdk::Monitor| {
        let g = m.geometry();
        Rect {
            x: g.x(),
            y: g.y(),
            w: g.width(),
            h: g.height(),
        }
    };
    let rects: Vec<Rect> = monitors.iter().map(geometry).collect();
    let bounds = rects
        .iter()
        .copied()
        .reduce(|a, b| a.union(&b))
        .ok_or("no monitors found")?;

    #[cfg(target_os = "linux")]
    let x11_overlay = match backend {
        Backend::X11 => Some(Rc::new(x11::Overlay::connect()?)),
        Backend::Wayland => None,
    };
    let scale = f64::from(frame.width) / f64::from(bounds.w);

    let app = gtk::Application::new(Some("dev.atbuy.cot"), gio::ApplicationFlags::NON_UNIQUE);
    let session = Rc::new(Session {
        app: app.clone(),
        frame: frame.clone(),
        bounds,
        effects: RefCell::default(),
        views: RefCell::default(),
        workspace: RefCell::new(Workspace::new(mode, rects.clone(), windows::on_screen(backend, scale, &bounds), bounds, settings, overrides)),
        cursor: Cell::new("crosshair"),
        tooltip_timer: RefCell::new(None),
        result: Cell::new(None),
    });

    {
        let session = session.clone();
        let frame = frame.clone();
        app.connect_activate(move |app| {
            let mut needs_focus = true;
            for monitor in &monitors {
                let rect = geometry(monitor);
                let Some(window) = build_window(app, &frame, rect, &session) else {
                    continue;
                };
                #[cfg(target_os = "linux")]
                match &x11_overlay {
                    None => anchor_layer_shell(&window, monitor),
                    Some(overlay) => {
                        // One window is enough: every key handler shares the session.
                        make_unmanaged(&window, overlay, &physical(&rect, monitor.scale_factor()), needs_focus);
                        needs_focus = false;
                    }
                }
                #[cfg(windows)]
                {
                    cover_monitor(&window, monitor, needs_focus);
                    needs_focus = false;
                }
                window.present();
            }
        });
    }
    // Our arguments were already handled by clap; GTK must not see them.
    app.run_with_args::<&str>(&[]);
    close_windows(&session, &display);

    // The window may have closed mid-preview, and the image is drawn next.
    palette::set(session.workspace.borrow().chosen_palette());

    Ok(session.result.get().map(|(rect, action)| {
        let capture = Capture {
            region: to_image_pixels(&rect, &bounds, frame.width),
            selection: rect,
            monitors: rects.clone(),
            shapes: session.workspace.borrow().finished_shapes(),
            bounds,
            scale: f64::from(frame.width) / f64::from(bounds.w),
        };
        (capture, action, *session.workspace.borrow().settings())
    }))
}

/// Takes the overlay off the screen. Quitting the application leaves its
/// windows up, which went unnoticed while cot exited right after; a
/// recording starts next, and must not capture them.
fn close_windows(session: &Session, display: &gdk::Display) {
    for view in session.views.take() {
        if let Some(window) = view.root().and_downcast::<gtk::Window>() {
            window.destroy();
        }
    }
    let context = glib::MainContext::default();
    while context.iteration(false) {}
    // Returns once the compositor has handled the unmapping.
    display.sync();
}

fn texture_of(image: Image) -> gdk::Texture {
    let stride = image.width as usize * 3;
    gdk::MemoryTexture::new(
        image.width as i32,
        image.height as i32,
        gdk::MemoryFormat::R8g8b8,
        &glib::Bytes::from_owned(image.rgb),
        stride,
    )
    .upcast()
}

#[cfg(target_os = "linux")]
fn physical(rect: &Rect, scale: i32) -> Rect {
    Rect { x: rect.x * scale, y: rect.y * scale, w: rect.w * scale, h: rect.h * scale }
}

#[cfg(target_os = "linux")]
fn anchor_layer_shell(window: &gtk::ApplicationWindow, monitor: &gdk::Monitor) {
    window.init_layer_shell();
    window.set_namespace(Some("cot"));
    window.set_layer(Layer::Overlay);
    window.set_monitor(Some(monitor));
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    window.set_exclusive_zone(-1);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
}

/// Without this a tiling window manager would place the overlay like any
/// other window, and only on one monitor.
#[cfg(target_os = "linux")]
fn make_unmanaged(window: &gtk::ApplicationWindow, overlay: &Rc<x11::Overlay>, rect: &Rect, takes_focus: bool) {
    window.set_decorated(false);
    WidgetExt::realize(window);
    let Some(surface) = window.surface().and_downcast::<X11Surface>() else {
        eprintln!("cot: GTK is not using X11, so the overlay may be misplaced");
        return;
    };
    let xid = surface.xid() as u32;
    if let Err(e) = overlay.make_unmanaged(xid, rect) {
        eprintln!("cot: could not place the overlay: {e}");
    }
    if takes_focus {
        let overlay = overlay.clone();
        glib::timeout_add_local(FOCUS_CHECK, move || match overlay.hold_focus(xid) {
            Ok(()) => glib::ControlFlow::Continue,
            Err(e) => {
                eprintln!("cot: could not take keyboard focus: {e}");
                glib::ControlFlow::Break
            }
        });
    }
}

/// Fills one monitor, above the taskbar and out of Alt+Tab. Only the first
/// window takes the keyboard: every key handler shares the session.
#[cfg(windows)]
fn cover_monitor(window: &gtk::ApplicationWindow, monitor: &gdk::Monitor, takes_focus: bool) {
    fn handle(window: &gtk::ApplicationWindow) -> Option<*mut std::ffi::c_void> {
        let surface = window.surface().and_downcast::<Win32Surface>();
        if surface.is_none() {
            eprintln!("cot: GTK is not using Win32, so the overlay may be misplaced");
        }
        Some(surface?.handle().0)
    }
    window.set_decorated(false);
    window.fullscreen_on_monitor(monitor);
    window.connect_realize(|window| {
        if let Some(hwnd) = handle(window) {
            win32::hide_from_taskbar(hwnd);
        }
    });
    window.connect_map(move |window| {
        if let Some(hwnd) = handle(window) {
            win32::raise_overlay(hwnd, takes_focus);
        }
    });
}

fn build_window(
    app: &gtk::Application,
    frame: &Image,
    rect: Rect,
    session: &Rc<Session>,
) -> Option<gtk::ApplicationWindow> {
    let pixels = frame.crop(&to_image_pixels(&rect, &session.bounds, frame.width))?;

    let view: FrozenView = glib::Object::new();
    let _ = view.imp().texture.set(texture_of(pixels));
    let _ = view.imp().monitor.set(rect);
    let _ = view.imp().session.set(session.clone());
    session.views.borrow_mut().push(view.clone());

    let window = gtk::ApplicationWindow::new(app);
    window.set_default_size(rect.w, rect.h);
    window.set_cursor_from_name(Some("crosshair"));
    window.set_child(Some(&view));

    window.add_controller(pointer_controller(rect, session.clone()));
    window.add_controller(key_controller(session.clone()));
    Some(window)
}

/// Uses raw events instead of a drag gesture because the button may be
/// released over a different monitor's window than the one it was pressed on.
fn pointer_controller(monitor: Rect, session: Rc<Session>) -> EventControllerLegacy {
    let controller = EventControllerLegacy::new();
    controller.connect_event(move |_, event| {
        let ctrl = event.modifier_state().contains(gdk::ModifierType::CONTROL_MASK);
        let mut changed = session.workspace.borrow_mut().set_ctrl(ctrl);
        if let Some((x, y)) = event.position() {
            let global = (monitor.x + x.round() as i32, monitor.y + y.round() as i32);
            changed |= session.workspace.borrow_mut().pointer_moved(global);
        }
        let button = event.downcast_ref::<gdk::ButtonEvent>().map(|b| b.button());
        match (event.event_type(), button) {
            (gdk::EventType::ButtonPress, Some(gdk::BUTTON_PRIMARY)) => {
                let outcome = session.workspace.borrow_mut().press();
                session.apply(outcome);
                session.refresh();
            }
            (gdk::EventType::ButtonPress, Some(gdk::BUTTON_SECONDARY)) => session.finish(None),
            (gdk::EventType::ButtonRelease, Some(gdk::BUTTON_PRIMARY)) => {
                let shift = event.modifier_state().contains(gdk::ModifierType::SHIFT_MASK);
                let outcome = session.workspace.borrow_mut().release(shift);
                session.apply(outcome);
                session.refresh();
            }
            (gdk::EventType::MotionNotify, _) => {
                if changed {
                    session.redraw();
                }
                session.update_cursor();
                session.sync_tooltip_timer();
            }
            _ => {}
        }
        glib::Propagation::Stop
    });
    controller
}

fn key_controller(session: Rc<Session>) -> EventControllerKey {
    let controller = EventControllerKey::new();
    {
        // Ctrl changes the highlight, even if the mouse stays still.
        let session = session.clone();
        controller.connect_modifiers(move |_, state| {
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            if session.workspace.borrow_mut().set_ctrl(ctrl) {
                session.redraw();
            }
            glib::Propagation::Proceed
        });
    }
    controller.connect_key_pressed(move |_, key, keycode, state| {
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let alt = state.contains(gdk::ModifierType::ALT_MASK);
        let input = match key {
            gdk::Key::Escape => Key::Escape,
            gdk::Key::Return | gdk::Key::KP_Enter => Key::Enter,
            gdk::Key::BackSpace => Key::Backspace,
            _ if ctrl && keycode == keycode::Z => {
                if shift {
                    Key::Redo
                } else {
                    Key::Undo
                }
            }
            _ if ctrl && keycode == keycode::Y => Key::Redo,
            _ if ctrl && keycode == keycode::S => Key::Save,
            _ if ctrl && keycode == keycode::C => Key::Copy,
            _ if ctrl || alt => return glib::Propagation::Proceed,
            _ => match key.to_unicode() {
                Some(c) if !c.is_control() => Key::Char(c),
                _ => return glib::Propagation::Proceed,
            },
        };
        let outcome = session.workspace.borrow_mut().key(input);
        session.apply(outcome);
        session.refresh();
        glib::Propagation::Stop
    });
    controller
}
