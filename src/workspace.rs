//! Routes pointer and keyboard input between the toolbar, the annotation tools
//! and the selection. Free of GTK so it can be tested without a display.

use crate::editor::{Editor, Shape, Tool};
use crate::geometry::Rect;
use crate::magnifier::Magnifier;
use crate::palette::{self, Overrides, Palette};
use crate::selection::Selector;
use crate::settings::{AfterSelect, Settings};
use crate::toolbar::{self, Button, Hover, Mode, Toolbar};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Continue,
    SaveSettings,
    Cancel,
    Finish(Rect),
    Save(Rect),
}

/// What to do with the finished screenshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Copy,
    Save,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    Backspace,
    Char(char),
    Undo,
    Redo,
    Copy,
    Save,
}

pub struct Workspace {
    mode: Mode,
    selector: Selector,
    editor: Editor,
    settings: Settings,
    overrides: Overrides,
    monitors: Vec<Rect>,
    settings_open: bool,
    hover: Option<Hover>,
    drawn_snap: Option<Rect>,
    tooltip: Option<Button>,
    /// Set by a click, so a button's tooltip stays away until it is re-entered.
    tooltip_dismissed: bool,
}

impl Workspace {
    pub fn new(mode: Mode, monitors: Vec<Rect>, windows: Vec<Rect>, bounds: Rect, settings: Settings, overrides: Overrides) -> Self {
        Workspace {
            mode,
            selector: Selector::new(monitors.clone(), windows, bounds),
            editor: Editor::new(),
            settings,
            overrides,
            monitors,
            settings_open: false,
            hover: None,
            drawn_snap: None,
            tooltip: None,
            tooltip_dismissed: false,
        }
    }

    #[cfg(test)]
    fn selection(&self) -> Option<Rect> {
        self.selector.selection()
    }

    /// What to show as selected: the window or monitor a click would take,
    /// or else the actual selection.
    pub fn displayed_selection(&self) -> Option<Rect> {
        self.selector.snap_target().or_else(|| self.selector.selection())
    }

    fn snap_changed(&mut self) -> bool {
        let snap = self.selector.snap_target();
        let changed = snap != self.drawn_snap;
        self.drawn_snap = snap;
        changed
    }

    /// Returns whether anything visible changed.
    pub fn set_ctrl(&mut self, held: bool) -> bool {
        self.selector.set_ctrl(held);
        self.snap_changed()
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn overrides(&self) -> Overrides {
        self.overrides
    }

    fn palette_of(&self, theme: Option<&str>) -> Palette {
        self.overrides.apply(theme.and_then(palette::theme).unwrap_or_default())
    }

    /// The colors of the chosen theme: what the finished image must use.
    pub fn chosen_palette(&self) -> Palette {
        self.palette_of(self.settings.theme)
    }

    /// The colors to draw with, which is the theme under the pointer while
    /// the settings panel is open.
    pub fn palette(&self) -> Palette {
        match self.hover {
            Some(Hover::Theme(theme)) if self.settings_open => self.palette_of(Some(theme)),
            _ => self.chosen_palette(),
        }
    }

    pub fn settings_open(&self) -> bool {
        self.settings_open
    }

    pub fn hover(&self) -> Option<Hover> {
        self.hover
    }

    pub fn tooltip(&self) -> Option<Button> {
        self.tooltip
    }

    /// The button whose tooltip should appear once the hover delay has passed.
    pub fn pending_tooltip(&self) -> Option<Button> {
        match self.hover {
            Some(Hover::Button(button)) if !self.tooltip_dismissed && self.tooltip != Some(button) => Some(button),
            _ => None,
        }
    }

    /// Shows the tooltip, if the pointer is still waiting on that button.
    pub fn show_tooltip(&mut self, button: Button) {
        if self.pending_tooltip() == Some(button) {
            self.tooltip = Some(button);
        }
    }

    fn is_dragging(&self) -> bool {
        self.selector.is_dragging() || self.editor.is_drawing()
    }

    pub fn magnifier(&self) -> Option<Magnifier> {
        if !self.settings.magnifier || !self.selector.is_placing_edge() {
            return None;
        }
        let monitor = self.selector.monitor_under_pointer()?;
        Some(Magnifier::new(self.selector.pointer(), &monitor))
    }

    pub fn shows_handles(&self) -> bool {
        self.selector.shows_handles() && self.editor.tool() == Tool::Select
    }

    pub fn toolbar(&self) -> Option<Toolbar> {
        if !self.selector.shows_handles() {
            return None;
        }
        toolbar::place(&self.selector.selection()?, &self.monitors, self.mode)
    }

    fn hover_at(&self, p: (i32, i32)) -> Option<Hover> {
        if self.is_dragging() {
            return None;
        }
        let bar = self.toolbar()?;
        if self.settings_open {
            let panel = bar.panel();
            if let Some(option) = panel.option_at(p) {
                return Some(Hover::Option(option));
            }
            if panel.magnifier_toggle.contains(p) {
                return Some(Hover::MagnifierToggle);
            }
            if let Some(theme) = panel.theme_at(p) {
                return Some(Hover::Theme(theme));
            }
        }
        bar.button_at(p).map(Hover::Button)
    }

    fn over_chrome(&self, p: (i32, i32)) -> bool {
        !self.is_dragging()
            && self
                .toolbar()
                .is_some_and(|bar| bar.rect.contains(p) || (self.settings_open && bar.panel().rect.contains(p)))
    }

    /// Returns whether anything visible changed.
    pub fn pointer_moved(&mut self, p: (i32, i32)) -> bool {
        self.selector.set_pointer(p);
        let pointer = self.selector.pointer();
        if self.editor.is_drawing() {
            self.editor.drag(pointer);
            return true;
        }
        let hover = self.hover_at(pointer);
        let hover_changed = hover != self.hover;
        self.hover = hover;
        if hover_changed {
            self.tooltip = None;
            self.tooltip_dismissed = false;
        }
        self.snap_changed() | hover_changed | self.selector.is_dragging()
    }

    fn save(&mut self) -> Outcome {
        self.editor.commit();
        Outcome::Save(self.selector.confirmed())
    }

    fn activate(&mut self, button: Button) -> Outcome {
        match button {
            Button::Tool(tool) => self.editor.set_tool(tool),
            Button::Undo => self.editor.undo(),
            Button::Redo => self.editor.redo(),
            Button::Save => return self.save(),
            Button::Audio => {
                self.settings.record_audio = !self.settings.record_audio;
                return Outcome::SaveSettings;
            }
            Button::Microphone => {
                self.settings.record_microphone = !self.settings.record_microphone;
                return Outcome::SaveSettings;
            }
            Button::Record => {
                self.editor.commit();
                return Outcome::Finish(self.selector.confirmed());
            }
            Button::Settings => self.settings_open = !self.settings_open,
        }
        Outcome::Continue
    }

    pub fn press(&mut self) -> Outcome {
        self.tooltip = None;
        self.tooltip_dismissed = true;
        let p = self.selector.pointer();
        if let Some(bar) = self.toolbar() {
            if self.settings_open {
                let panel = bar.panel();
                if panel.magnifier_toggle.contains(p) {
                    self.settings.magnifier = !self.settings.magnifier;
                    return Outcome::SaveSettings;
                }
                if let Some(theme) = panel.theme_at(p) {
                    if self.settings.theme == Some(theme) {
                        return Outcome::Continue;
                    }
                    self.settings.theme = Some(theme);
                    return Outcome::SaveSettings;
                }
                if panel.rect.contains(p) {
                    return match panel.option_at(p) {
                        Some(option) if option != self.settings.after_select => {
                            self.settings.after_select = option;
                            Outcome::SaveSettings
                        }
                        _ => Outcome::Continue,
                    };
                }
                if bar.button_at(p) != Some(Button::Settings) {
                    self.settings_open = false;
                    if !bar.rect.contains(p) {
                        return Outcome::Continue;
                    }
                }
            }
            if let Some(button) = bar.button_at(p) {
                return self.activate(button);
            }
            if bar.rect.contains(p) {
                return Outcome::Continue;
            }
        }

        if self.editor.tool() == Tool::Select {
            self.selector.press();
        } else if self.selector.selection().is_some_and(|sel| sel.contains(p)) {
            self.editor.press(p);
        } else {
            self.editor.commit();
        }
        Outcome::Continue
    }

    pub fn release(&mut self, shift_held: bool) -> Outcome {
        if self.editor.is_drawing() {
            self.editor.commit();
            return Outcome::Continue;
        }
        let is_new = self.selector.release();
        if is_new && self.settings.after_select == AfterSelect::Instant && !shift_held {
            return Outcome::Finish(self.selector.confirmed());
        }
        Outcome::Continue
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        match key {
            Key::Escape if self.editor.is_typing() => self.editor.discard_in_progress(),
            Key::Escape if self.settings_open => self.settings_open = false,
            Key::Escape => return Outcome::Cancel,
            Key::Enter if self.editor.is_typing() => self.editor.commit(),
            Key::Enter => {
                self.editor.commit();
                return Outcome::Finish(self.selector.confirmed());
            }
            Key::Backspace => self.editor.backspace(),
            Key::Char(c) => self.editor.type_char(c),
            Key::Undo => self.editor.undo(),
            Key::Redo => self.editor.redo(),
            Key::Copy => {
                self.editor.commit();
                return Outcome::Finish(self.selector.confirmed());
            }
            Key::Save => return self.save(),
        }
        Outcome::Continue
    }

    /// The annotations to flatten into the final image.
    pub fn finished_shapes(&self) -> Vec<Shape> {
        self.editor.done().to_vec()
    }

    /// The CSS cursor name for what a press would do here.
    pub fn cursor(&self) -> &'static str {
        let p = self.selector.pointer();
        if self.hover_at(p).is_some() {
            return "pointer";
        }
        if self.over_chrome(p) {
            return "default";
        }
        match self.editor.tool() {
            Tool::Select => self.selector.cursor(),
            tool => match self.selector.selection() {
                Some(sel) if sel.contains(p) && tool == Tool::Text => "text",
                Some(sel) if sel.contains(p) => "crosshair",
                _ => "default",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SELECTION: Rect = Rect { x: 100, y: 200, w: 300, h: 300 };
    const WINDOW: Rect = Rect { x: 3500, y: 100, w: 800, h: 600 };
    const HDMI: Rect = Rect { x: 3440, y: 0, w: 1920, h: 1080 };

    fn empty(settings: Settings) -> Workspace {
        empty_with(settings, Overrides::default())
    }

    fn empty_with(settings: Settings, overrides: Overrides) -> Workspace {
        let monitors = vec![
            Rect { x: -1440, y: 0, w: 1440, h: 2560 },
            Rect { x: 0, y: 0, w: 3440, h: 1440 },
            Rect { x: 3440, y: 0, w: 1920, h: 1080 },
        ];
        let bounds = Rect { x: -1440, y: 0, w: 6800, h: 2560 };
        Workspace::new(Mode::Screenshot, monitors, vec![WINDOW], bounds, settings, overrides)
    }

    fn drag(ws: &mut Workspace, from: (i32, i32), to: (i32, i32), shift: bool) -> Outcome {
        ws.pointer_moved(from);
        ws.press();
        ws.pointer_moved(to);
        ws.release(shift)
    }

    fn selected() -> Workspace {
        selected_with(Overrides::default())
    }

    fn selected_with(overrides: Overrides) -> Workspace {
        let mut ws = empty_with(Settings::default(), overrides);
        drag(&mut ws, (100, 200), (400, 500), false);
        ws
    }

    fn selected_for_recording(settings: Settings) -> Workspace {
        let mut ws = empty(settings);
        ws.mode = Mode::Record;
        drag(&mut ws, (100, 200), (400, 500), false);
        ws
    }

    #[test]
    fn the_sound_button_toggles_and_saves() {
        let mut ws = selected_for_recording(Settings::default());
        assert_eq!(click_button(&mut ws, Button::Audio), Outcome::SaveSettings);
        assert!(ws.settings().record_audio);
        assert_eq!(click_button(&mut ws, Button::Audio), Outcome::SaveSettings);
        assert!(!ws.settings().record_audio);
        assert_eq!(ws.selection(), Some(SELECTION));
    }

    #[test]
    fn the_microphone_button_toggles_only_the_microphone() {
        let mut ws = selected_for_recording(Settings::default());
        assert!(!ws.settings().record_microphone);
        assert_eq!(click_button(&mut ws, Button::Microphone), Outcome::SaveSettings);
        assert!(ws.settings().record_microphone);
        assert!(!ws.settings().record_audio);
        assert_eq!(click_button(&mut ws, Button::Microphone), Outcome::SaveSettings);
        assert!(!ws.settings().record_microphone);
        assert_eq!(ws.selection(), Some(SELECTION));
    }

    #[test]
    fn the_record_button_starts_with_the_selection() {
        let mut ws = selected_for_recording(Settings::default());
        assert_eq!(click_button(&mut ws, Button::Record), Outcome::Finish(SELECTION));
    }

    fn click_button(ws: &mut Workspace, button: Button) -> Outcome {
        let bar = ws.toolbar().unwrap();
        let (_, r) = *bar.buttons.iter().find(|(b, _)| *b == button).unwrap();
        ws.pointer_moved((r.x + 2, r.y + 2));
        let outcome = ws.press();
        ws.release(false);
        outcome
    }

    fn click_at(ws: &mut Workspace, p: (i32, i32)) -> Outcome {
        ws.pointer_moved(p);
        ws.press();
        ws.release(false)
    }

    #[test]
    fn hovering_a_window_shows_it_and_asks_for_a_redraw() {
        let mut ws = empty(Settings::default());
        assert!(ws.pointer_moved((4000, 500)));
        assert_eq!(ws.displayed_selection(), Some(WINDOW));
        assert_eq!(ws.selection(), None);
        assert!(ws.toolbar().is_none());
        assert!(!ws.pointer_moved((4001, 500)));
    }

    #[test]
    fn clicking_a_window_opens_the_editor_on_it() {
        let mut ws = empty(Settings::default());
        assert_eq!(click_at(&mut ws, (4000, 500)), Outcome::Continue);
        assert_eq!(ws.selection(), Some(WINDOW));
        assert!(ws.toolbar().is_some());
    }

    #[test]
    fn instant_mode_copies_a_clicked_window() {
        let mut ws = empty(Settings { after_select: AfterSelect::Instant, ..Settings::default() });
        assert_eq!(click_at(&mut ws, (4000, 500)), Outcome::Finish(WINDOW));
    }

    #[test]
    fn instant_mode_does_nothing_on_empty_desktop() {
        let mut ws = empty(Settings { after_select: AfterSelect::Instant, ..Settings::default() });
        assert_eq!(click_at(&mut ws, (3450, 900)), Outcome::Continue);
        assert_eq!(ws.selection(), None);
    }

    #[test]
    fn pressing_ctrl_switches_the_highlight_to_the_monitor() {
        let mut ws = empty(Settings::default());
        ws.pointer_moved((4000, 500));
        assert!(ws.set_ctrl(true));
        assert_eq!(ws.displayed_selection(), Some(HDMI));
        assert!(ws.set_ctrl(false));
        assert_eq!(ws.displayed_selection(), Some(WINDOW));
    }

    #[test]
    fn ctrl_click_selects_the_whole_monitor() {
        let mut ws = empty(Settings::default());
        ws.set_ctrl(true);
        click_at(&mut ws, (4000, 500));
        assert_eq!(ws.selection(), Some(HDMI));
    }

    #[test]
    fn toolbar_appears_once_a_selection_settles() {
        let mut ws = empty(Settings::default());
        ws.pointer_moved((100, 200));
        ws.press();
        ws.pointer_moved((400, 500));
        assert!(ws.toolbar().is_none());
        ws.release(false);
        assert!(ws.toolbar().is_some());
    }

    #[test]
    fn edit_mode_does_not_finish_on_release() {
        let mut ws = empty(Settings::default());
        assert_eq!(drag(&mut ws, (100, 200), (400, 500), false), Outcome::Continue);
    }

    #[test]
    fn instant_mode_finishes_on_release() {
        let mut ws = empty(Settings { after_select: AfterSelect::Instant, ..Settings::default() });
        assert_eq!(drag(&mut ws, (100, 200), (400, 500), false), Outcome::Finish(SELECTION));
    }

    #[test]
    fn instant_mode_with_shift_opens_the_editor() {
        let mut ws = empty(Settings { after_select: AfterSelect::Instant, ..Settings::default() });
        assert_eq!(drag(&mut ws, (100, 200), (400, 500), true), Outcome::Continue);
        assert!(ws.toolbar().is_some());
    }

    #[test]
    fn instant_mode_does_not_finish_when_adjusting() {
        let mut ws = empty(Settings { after_select: AfterSelect::Instant, ..Settings::default() });
        drag(&mut ws, (100, 200), (400, 500), true);
        assert_eq!(drag(&mut ws, (250, 350), (260, 360), false), Outcome::Continue);
    }

    #[test]
    fn a_tool_draws_inside_the_selection_without_moving_it() {
        let mut ws = selected();
        click_button(&mut ws, Button::Tool(Tool::Rectangle));
        drag(&mut ws, (150, 250), (300, 400), false);
        assert_eq!(ws.finished_shapes(), [Shape::Rectangle { a: (150, 250), b: (300, 400) }]);
        assert_eq!(ws.selection(), Some(SELECTION));
    }

    #[test]
    fn a_redaction_tool_covers_the_dragged_area() {
        let mut ws = selected();
        click_button(&mut ws, Button::Tool(Tool::BlackBar));
        drag(&mut ws, (150, 250), (300, 400), false);
        assert_eq!(ws.finished_shapes(), [Shape::BlackBar { a: (150, 250), b: (300, 400) }]);
    }

    #[test]
    fn a_tool_ignores_presses_outside_the_selection() {
        let mut ws = selected();
        click_button(&mut ws, Button::Tool(Tool::Arrow));
        drag(&mut ws, (1000, 1000), (1100, 1100), false);
        assert!(ws.finished_shapes().is_empty());
        assert_eq!(ws.selection(), Some(SELECTION));
    }

    #[test]
    fn handles_only_show_with_the_select_tool() {
        let mut ws = selected();
        assert!(ws.shows_handles());
        click_button(&mut ws, Button::Tool(Tool::Arrow));
        assert!(!ws.shows_handles());
    }

    #[test]
    fn toolbar_clicks_do_not_touch_the_selection() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        click_button(&mut ws, Button::Tool(Tool::Arrow));
        assert_eq!(ws.selection(), Some(SELECTION));
        assert_eq!(ws.editor().tool(), Tool::Arrow);
    }

    #[test]
    fn undo_and_redo_buttons_work() {
        let mut ws = selected();
        click_button(&mut ws, Button::Tool(Tool::Freehand));
        drag(&mut ws, (150, 250), (300, 400), false);
        click_button(&mut ws, Button::Undo);
        assert!(ws.finished_shapes().is_empty());
        click_button(&mut ws, Button::Redo);
        assert_eq!(ws.finished_shapes().len(), 1);
    }

    fn typing() -> Workspace {
        let mut ws = selected();
        click_button(&mut ws, Button::Tool(Tool::Text));
        ws.pointer_moved((150, 250));
        ws.press();
        ws.release(false);
        ws.key(Key::Char('h'));
        ws.key(Key::Char('i'));
        ws
    }

    #[test]
    fn enter_commits_text_before_it_copies() {
        let mut ws = typing();
        assert_eq!(ws.key(Key::Enter), Outcome::Continue);
        assert_eq!(ws.finished_shapes(), [Shape::Text { at: (150, 250), text: "hi".into() }]);
        assert_eq!(ws.key(Key::Enter), Outcome::Finish(SELECTION));
    }

    #[test]
    fn escape_drops_the_text_but_keeps_the_screenshot_open() {
        let mut ws = typing();
        assert_eq!(ws.key(Key::Escape), Outcome::Continue);
        assert!(ws.finished_shapes().is_empty());
        assert_eq!(ws.key(Key::Escape), Outcome::Cancel);
    }

    #[test]
    fn typing_is_ignored_without_a_text_box() {
        let mut ws = selected();
        ws.key(Key::Char('x'));
        assert!(ws.finished_shapes().is_empty());
    }

    #[test]
    fn ctrl_s_saves_the_selection() {
        assert_eq!(selected().key(Key::Save), Outcome::Save(SELECTION));
    }

    #[test]
    fn the_save_button_saves_the_selection() {
        let mut ws = selected();
        assert_eq!(click_button(&mut ws, Button::Save), Outcome::Save(SELECTION));
    }

    #[test]
    fn saving_includes_text_still_being_typed() {
        let mut ws = typing();
        assert_eq!(ws.key(Key::Save), Outcome::Save(SELECTION));
        assert_eq!(ws.finished_shapes(), [Shape::Text { at: (150, 250), text: "hi".into() }]);
    }

    #[test]
    fn saving_with_nothing_selected_takes_everything() {
        let mut ws = empty(Settings::default());
        assert_eq!(ws.key(Key::Save), Outcome::Save(Rect { x: -1440, y: 0, w: 6800, h: 2560 }));
    }

    #[test]
    fn ctrl_c_copies_the_selection() {
        assert_eq!(selected().key(Key::Copy), Outcome::Finish(SELECTION));
    }

    #[test]
    fn ctrl_c_includes_text_still_being_typed() {
        let mut ws = typing();
        assert_eq!(ws.key(Key::Copy), Outcome::Finish(SELECTION));
        assert_eq!(ws.finished_shapes(), [Shape::Text { at: (150, 250), text: "hi".into() }]);
    }

    #[test]
    fn enter_still_copies() {
        assert_eq!(selected().key(Key::Enter), Outcome::Finish(SELECTION));
    }

    fn hover_button(ws: &mut Workspace, button: Button) {
        let bar = ws.toolbar().unwrap();
        let (_, r) = *bar.buttons.iter().find(|(b, _)| *b == button).unwrap();
        ws.pointer_moved((r.x + 2, r.y + 2));
    }

    #[test]
    fn hovering_waits_for_the_delay_before_showing_a_tooltip() {
        let mut ws = selected();
        hover_button(&mut ws, Button::Undo);
        assert_eq!(ws.pending_tooltip(), Some(Button::Undo));
        assert_eq!(ws.tooltip(), None);
        ws.show_tooltip(Button::Undo);
        assert_eq!(ws.tooltip(), Some(Button::Undo));
        assert_eq!(ws.pending_tooltip(), None);
    }

    #[test]
    fn leaving_hides_the_tooltip() {
        let mut ws = selected();
        hover_button(&mut ws, Button::Undo);
        ws.show_tooltip(Button::Undo);
        ws.pointer_moved((2000, 1000));
        assert_eq!(ws.tooltip(), None);
        assert_eq!(ws.pending_tooltip(), None);
    }

    #[test]
    fn a_late_timer_for_another_button_shows_nothing() {
        let mut ws = selected();
        hover_button(&mut ws, Button::Undo);
        hover_button(&mut ws, Button::Redo);
        ws.show_tooltip(Button::Undo);
        assert_eq!(ws.tooltip(), None);
        assert_eq!(ws.pending_tooltip(), Some(Button::Redo));
    }

    #[test]
    fn clicking_dismisses_the_tooltip_until_the_button_is_reentered() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        assert_eq!(ws.tooltip(), None);
        assert_eq!(ws.pending_tooltip(), None);
        ws.pointer_moved((2000, 1000));
        hover_button(&mut ws, Button::Settings);
        assert_eq!(ws.pending_tooltip(), Some(Button::Settings));
    }

    #[test]
    fn dragging_over_the_toolbar_does_not_hover_it() {
        let mut ws = selected();
        let bar = ws.toolbar().unwrap();
        let (_, r) = bar.buttons[1];
        ws.pointer_moved((250, 350));
        ws.press();
        ws.pointer_moved((r.x + 2, r.y + 2));
        assert_eq!(ws.hover(), None);
        assert_eq!(ws.pending_tooltip(), None);
    }

    #[test]
    fn the_magnifier_shows_while_drawing_after_a_real_drag() {
        let mut ws = empty(Settings::default());
        ws.pointer_moved((100, 200));
        ws.press();
        assert!(ws.magnifier().is_none());
        ws.pointer_moved((400, 500));
        assert_eq!(ws.magnifier().unwrap().center, (400, 500));
        ws.release(false);
        assert!(ws.magnifier().is_none());
    }

    #[test]
    fn the_magnifier_shows_while_resizing_but_not_moving() {
        let mut ws = selected();
        ws.pointer_moved((250, 350));
        ws.press();
        ws.pointer_moved((260, 360));
        assert!(ws.magnifier().is_none());
        ws.release(false);
        ws.pointer_moved((110, 360));
        ws.press();
        ws.pointer_moved((90, 360));
        assert!(ws.magnifier().is_some());
    }

    #[test]
    fn the_magnifier_stays_away_from_a_window_click() {
        let mut ws = empty(Settings::default());
        ws.pointer_moved((4000, 500));
        ws.press();
        assert!(ws.magnifier().is_none());
    }

    #[test]
    fn the_magnifier_can_be_turned_off() {
        let mut ws = empty(Settings { magnifier: false, ..Settings::default() });
        ws.pointer_moved((100, 200));
        ws.press();
        ws.pointer_moved((400, 500));
        assert!(ws.magnifier().is_none());
    }

    #[test]
    fn the_settings_panel_toggles_the_magnifier_and_saves() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        let r = ws.toolbar().unwrap().panel().magnifier_toggle;
        ws.pointer_moved((r.x + 2, r.y + 2));
        assert_eq!(ws.hover(), Some(Hover::MagnifierToggle));
        assert_eq!(ws.press(), Outcome::SaveSettings);
        assert!(!ws.settings().magnifier);
        ws.release(false);
        assert_eq!(ws.press(), Outcome::SaveSettings);
        assert!(ws.settings().magnifier);
    }

    fn click_option(ws: &mut Workspace, wanted: AfterSelect) -> Outcome {
        let panel = ws.toolbar().unwrap().panel();
        let (_, _, r) = *panel.options.iter().find(|(o, _, _)| *o == wanted).unwrap();
        ws.pointer_moved((r.x + 2, r.y + 2));
        let outcome = ws.press();
        ws.release(false);
        outcome
    }

    #[test]
    fn choosing_a_setting_asks_to_save_it() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        assert_eq!(click_option(&mut ws, AfterSelect::Instant), Outcome::SaveSettings);
        assert_eq!(ws.settings().after_select, AfterSelect::Instant);
        assert_eq!(click_option(&mut ws, AfterSelect::Instant), Outcome::Continue);
    }

    fn hover_theme(ws: &mut Workspace, wanted: &str) {
        let panel = ws.toolbar().unwrap().panel();
        let (_, _, r) = *panel.themes.iter().find(|(name, _, _)| *name == wanted).unwrap();
        ws.pointer_moved((r.x + 2, r.y + 2));
    }

    fn click_theme(ws: &mut Workspace, wanted: &str) -> Outcome {
        hover_theme(ws, wanted);
        let outcome = ws.press();
        ws.release(false);
        outcome
    }

    fn theme(name: &str) -> Palette {
        palette::theme(name).unwrap()
    }

    #[test]
    fn hovering_a_theme_previews_it_without_choosing_it() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        hover_theme(&mut ws, "ultraviolet");
        assert_eq!(ws.hover(), Some(Hover::Theme("ultraviolet")));
        assert_eq!(ws.palette(), theme("ultraviolet"));
        assert_eq!(ws.chosen_palette(), Palette::default());
        assert_eq!(ws.settings().theme, None);
    }

    #[test]
    fn moving_off_a_theme_ends_the_preview() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        hover_theme(&mut ws, "ultraviolet");
        ws.pointer_moved((5, 5));
        assert_eq!(ws.palette(), Palette::default());
    }

    #[test]
    fn closing_the_panel_ends_the_preview_without_moving() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        hover_theme(&mut ws, "ultraviolet");
        ws.key(Key::Escape);
        assert_eq!(ws.palette(), Palette::default());
    }

    #[test]
    fn clicking_a_theme_chooses_it_and_asks_to_save() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        assert_eq!(click_theme(&mut ws, "graphite-mono"), Outcome::SaveSettings);
        assert_eq!(ws.settings().theme, Some("graphite-mono"));
        assert_eq!(ws.chosen_palette(), theme("graphite-mono"));
        assert!(ws.settings_open());
        assert_eq!(click_theme(&mut ws, "graphite-mono"), Outcome::Continue);
    }

    #[test]
    fn config_colors_stay_on_top_of_a_previewed_theme() {
        let overrides = Overrides { selection: Some(0x112233), ..Overrides::default() };
        let mut ws = selected_with(overrides);
        click_button(&mut ws, Button::Settings);
        hover_theme(&mut ws, "ultraviolet");
        assert_eq!(ws.palette(), Palette { selection: 0x112233, ..theme("ultraviolet") });
    }

    #[test]
    fn escape_closes_settings_before_cancelling() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        assert_eq!(ws.key(Key::Escape), Outcome::Continue);
        assert!(!ws.settings_open());
        assert_eq!(ws.key(Key::Escape), Outcome::Cancel);
    }

    #[test]
    fn clicking_away_closes_settings_without_changing_the_selection() {
        let mut ws = selected();
        click_button(&mut ws, Button::Settings);
        drag(&mut ws, (2000, 1000), (2100, 1100), false);
        assert!(!ws.settings_open());
        assert_eq!(ws.selection(), Some(SELECTION));
    }
}
