//! A frame in the theme's selection color around the area being recorded, so it is clear that a
//! recording is running. It sits just outside the area, which keeps it out of
//! the video, and lets every click through.

use gtk::gdk;
use gtk::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::geometry::Rect;
use crate::palette;

const WIDTH: i32 = 3;
/// Space between the frame and the area, so rounding at fractional scales
/// can't pull a line of the frame into the video.
const GAP: i32 = 2;

/// The strips that make up the frame around `area`, clipped to `monitor`.
/// Strips that fall off the monitor are left out, so a frame around a
/// whole monitor has none.
fn strips(area: Rect, monitor: Rect) -> Vec<Rect> {
    let outer = GAP + WIDTH;
    let (left, top) = (area.x - outer, area.y - outer);
    let width = area.w + 2 * outer;
    let side_y = area.y - GAP;
    let side_h = area.h + 2 * GAP;
    [
        Rect { x: left, y: top, w: width, h: WIDTH },
        Rect { x: left, y: area.bottom() + GAP, w: width, h: WIDTH },
        Rect { x: left, y: side_y, w: WIDTH, h: side_h },
        Rect { x: area.right() + GAP, y: side_y, w: WIDTH, h: side_h },
    ]
    .iter()
    .filter_map(|strip| strip.intersect(&monitor))
    .collect()
}

fn geometry(monitor: &gdk::Monitor) -> Rect {
    let g = monitor.geometry();
    Rect { x: g.x(), y: g.y(), w: g.width(), h: g.height() }
}

/// The frame on screen. Dropping it takes it down.
pub struct Border(Vec<gtk::Window>);

impl Border {
    /// Puts up a frame around `area`, which lies on one monitor. GTK must be
    /// initialized, and the default main context run for it to appear.
    pub fn show(area: Rect) -> Result<Border, String> {
        let display = gdk::Display::default().ok_or("no display")?;
        let monitor = display
            .monitors()
            .iter::<gdk::Monitor>()
            .filter_map(Result::ok)
            .find(|m| area.intersect(&geometry(m)) == Some(area))
            .ok_or("the area is on no single monitor")?;
        let bounds = geometry(&monitor);

        let css = gtk::CssProvider::new();
        let color = palette::active().selection;
        css.load_from_data(&format!("window.cot-border {{ background: #{color:06x}; }}"));
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);

        let windows = strips(area, bounds)
            .into_iter()
            .map(|strip| {
                let window = gtk::Window::new();
                window.add_css_class("cot-border");
                window.set_decorated(false);
                window.set_default_size(strip.w, strip.h);
                window.set_size_request(strip.w, strip.h);
                window.init_layer_shell();
                window.set_namespace(Some("cot-border"));
                window.set_layer(Layer::Overlay);
                window.set_monitor(Some(&monitor));
                window.set_keyboard_mode(KeyboardMode::None);
                // Placed against the monitor's edges, not beside a panel.
                window.set_exclusive_zone(-1);
                window.set_anchor(Edge::Top, true);
                window.set_anchor(Edge::Left, true);
                window.set_margin(Edge::Left, strip.x - bounds.x);
                window.set_margin(Edge::Top, strip.y - bounds.y);
                WidgetExt::realize(&window);
                if let Some(surface) = window.surface() {
                    // An empty input region sends clicks to whatever is below.
                    surface.set_input_region(&gtk::cairo::Region::create());
                }
                window.present();
                window
            })
            .collect();
        Ok(Border(windows))
    }
}

impl Drop for Border {
    fn drop(&mut self) {
        for window in self.0.drain(..) {
            window.destroy();
        }
        let context = gtk::glib::MainContext::default();
        while context.iteration(false) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Rect = Rect { x: 0, y: 0, w: 1920, h: 1080 };

    #[test]
    fn surrounds_the_area_without_touching_it() {
        let area = Rect { x: 100, y: 200, w: 300, h: 400 };
        let strips = strips(area, MONITOR);
        assert_eq!(strips.len(), 4);
        for strip in &strips {
            assert_eq!(strip.intersect(&area), None, "{strip:?}");
        }
        let around = strips.iter().fold(strips[0], |all, s| all.union(s));
        assert_eq!(around, Rect { x: 95, y: 195, w: 310, h: 410 });
    }

    #[test]
    fn leaves_out_sides_beyond_the_monitor() {
        let area = Rect { x: 0, y: 0, w: 500, h: 500 };
        let strips = strips(area, MONITOR);
        // The top and left strips are off screen.
        assert_eq!(strips.len(), 2);
        assert!(strips.iter().all(|s| s.x >= 0 && s.y >= 0));
    }

    #[test]
    fn a_whole_monitor_has_no_frame() {
        assert!(strips(MONITOR, MONITOR).is_empty());
    }
}
