//! Everything around the canvas: bars, menus, dialog, toast. A list of widgets is built from the
//! state whenever something changes; the same list is painted and hit-tested.
use crate::formats::{ink, CHECK_CIRCLE, COLORS, COLOR_NAMES};
use crate::gfx::{fade, hex, Align, Color, Font, Gfx, Painter, Rect, Stroke};
use crate::model::{ColorMode, Layout};

pub const BLUE: Color = 0xff32_68ff;
pub const INK: Color = 0xff30_333b;
pub const FLOW: Color = 0xff62_56b6;
const WHITE: Color = 0xffff_ffff;
const BORDER: Color = 0xffe2_e7ef;
pub const TOP: f32 = 64.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    None, FileMenu, PaletteMenu, LayoutMenu, Search, SearchPrev, SearchNext, SearchClose, Help, Title,
    Undo, Redo, Center, ZoomIn, ZoomOut, ZoomReset, Fit, Bold, Italic, Underline, Done, Child, Sibling, Edit, Fold, Delete, Copy, Cut, Paste,
    New, Open, Save, SaveAs, Import, ExportMm, ExportPng, ExportSvg, Demo,
    SetLayout(Layout), SetCurve(bool), SetColorMode(ColorMode), SetColor(usize),
    MindMode, FlowMode, Tool(usize), Arrange(usize), FlowUndo, FlowRedo, FlowZoomIn, FlowZoomOut, FlowReset, Answer(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Menu { #[default] None, File, Layout, Palette, Context(i32, i32) }

pub struct Dialog { pub title: String, pub message: String, pub buttons: Vec<&'static str> }

/// What the bars show. Filled in by the window from the editors.
#[derive(Default)]
pub struct State {
    pub width: f32, pub height: f32, pub flow: bool, pub menu: Menu, pub busy: bool,
    pub title: String, pub title_editing: bool, pub dirty: bool, pub undo: bool, pub redo: bool, pub zoom: f64,
    pub selected: bool, pub bold: bool, pub italic: bool, pub underline: bool, pub done: bool, pub can_delete: bool, pub can_fold: bool, pub folded: bool, pub node_title: String,
    pub layout: Option<Layout>, pub curve: bool, pub color_mode: Option<ColorMode>, pub color: String,
    /// The position among the matches and their number, while the search bar is open.
    pub search: Option<(usize, usize, bool)>,
    pub tool: usize, pub flow_selected: usize, pub flow_undo: bool, pub flow_redo: bool, pub flow_zoom: f64,
    pub dialog: Option<Dialog>, pub toast: Option<String>, pub flow_status: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Look { Button, Row, Swatch(usize), Primary, Plain, Tab }

pub struct Widget {
    pub rect: Rect, pub action: Action, pub enabled: bool, pub tip: &'static str,
    active: bool, look: Look, icon: &'static str, label: String, hint: &'static str, font: Font,
}

pub struct Chrome {
    pub widgets: Vec<Widget>,
    /// Areas that keep the pointer from the canvas, with the corner radius they are drawn with.
    panels: Vec<(Rect, f32, bool)>,
    texts: Vec<(String, f32, f32, Font, Align, Color)>,
    lines: Vec<Rect>,
    pub title: Rect,
    pub search: Rect,
    dialog: Option<(Rect, Vec<String>, String)>,
    toast: Option<(Rect, Vec<String>)>,
    /// Widgets and panels from here on belong to the menu, which covers the others.
    over: (usize, usize, usize, usize),
}

pub mod icons {
    pub const FOLDER: &str = "M3 7V5h6l2 2h10v13H3z";
    pub const CHEVRON: &str = "m8 10 4 4 4-4";
    pub const PALETTE: &str = "M12 3a9 9 0 1 0 0 18h1a2 2 0 0 0 1-4c-1-1 0-3 2-3h2c5 0 4-11-6-11zM7 9h.01M11 6h.01M16 7h.01M6 14h.01";
    pub const SEARCH: &str = "M16 16l5 5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0";
    pub const HELP: &str = "M9 9a3 3 0 1 1 5 2c-2 1-2 2-2 3m0 3h.01M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0";
    pub const UNDO: &str = "M9 5 4 10l5 5M4 10h10a5 5 0 0 1 0 10h-3";
    pub const REDO: &str = "m15 5 5 5-5 5m5-5H10a5 5 0 0 0 0 10h3";
    pub const LAYOUT: &str = "M4 12h6m0 0V5h9m-9 7v7h9m-9-7h9M17 3v4m0 3v4m0 3v4";
    pub const HOME: &str = "m3 11 9-8 9 8M5 10v11h14V10M9 21v-7h6v7";
    pub const MINUS: &str = "M5 12h14";
    pub const PLUS: &str = "M12 5v14M5 12h14";
    pub const FIT: &str = "M8 3H3v5m13-5h5v5M3 16v5h5m13-5v5h-5M8 8h8v8H8z";
    pub const BRANCH: &str = "M5 4v12a4 4 0 0 0 4 4h10M5 8h14m-3-3 3 3-3 3m0 6 3 3-3 3";
    pub const TRASH: &str = "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7";
    pub const UP: &str = "m8 14 4-4 4 4";
    pub const CLOSE: &str = "m6 6 12 12M6 18 18 6";
    pub const EDIT: &str = "m4 15 11-11 5 5L9 20l-6 1zM13 6l5 5";
    pub const FOLD: &str = "M4 7h16M4 17h16m-8-8v6m-3-3h6";
    pub const COPY: &str = "M8 8h13v13H8zM16 8V3H3v13h5";
    pub const CUT: &str = "M9 8l11 12M9 16 20 4M10 6a3 3 0 1 1-6 0 3 3 0 0 1 6 0M10 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0";
    pub const PASTE: &str = "M8 5H4v16h16V5h-4M8 3h8v5H8zM8 12h8m-8 4h6";
    pub const MIND: &str = "M4 12h6m4 0h6M10 12V5h7m-7 7v7h7M3 9v6h3V9zM17 3v4h4V3zM17 17v4h4v-4z";
    pub const CURSOR: &str = "M5 3l14 10-7 1-3 7z";
    pub const HAND: &str = "M8 13V6a2 2 0 0 1 4 0v6-8a2 2 0 0 1 4 0v8-5a2 2 0 0 1 4 0v7a7 7 0 0 1-7 7h-1a6 6 0 0 1-5-3l-3-4a2 2 0 0 1 3-2l1 1";
    pub const SAVE: &str = "M4 3h13l4 4v14H3V3zM7 3v7h10V3M7 21v-7h10v7";
    pub const IMPORT: &str = "M12 3v12m-4-4 4 4 4-4M4 16v5h16v-5";
    pub const EXPORT: &str = "M12 16V3m-4 4 4-4 4 4M4 16v5h16v-5";
    pub const IMAGE: &str = "M3 3h18v18H3zM3 17l6-6 4 4 3-3 5 5M15 7h.01";
    pub const ALIGN: [&str; 8] = ["M4 3v18M8 6h11v4H8zM8 14h7v4H8z", "M12 3v3m0 4v4m0 4v3M6 6h12v4H6zM8 14h8v4H8z", "M20 3v18M5 6h11v4H5zM9 14h7v4H9z",
        "M3 4h18M6 8h4v11H6zM14 8h4v7h-4z", "M3 12h3m4 0h4m4 0h3M6 6h4v12H6zM14 8h4v8h-4z", "M3 20h18M6 5h4v11H6zM14 9h4v7h-4z", "M3 4v16M21 4v16M9 7h6v10H9z", "M4 3h16M4 21h16M7 9h10v6H7z"];
    pub const LAYOUTS: [&str; 5] = ["M2 12h8m4 0h8M10 12V5H4m6 7v7H4m10-7V5h6m-6 7v7h6", "M3 12h8m0 0V4h10m-10 8h10m-10 0v8h10", "M21 12H11m0 0V4H1m10 8H1m10 0v8H1", "M12 2v8m0 0H3v10m9-10h9v10m-9-10v10", "M3 12h18M9 12V4H2m7 8v8H2m13-8V4h7m-7 8v8h7"];
    pub const LINES: [&str; 2] = ["M16 16H39Q46 16 46 9V8Q46 3 53 3H74M46 16V24Q46 29 53 29H74", "M16 16C50 16 40 3 74 3M16 16C50 16 40 29 74 29"];
    pub const TICK: &str = "m5 12 4 4 10-10";
}

const UI: Font = Font::new(130, 400);
const SMALL: Font = Font::new(120, 400);
const TINY: Font = Font::new(100, 400);

struct Builder<'a> { gfx: &'a Gfx, out: Chrome }
impl Builder<'_> {
    fn add(&mut self, rect: Rect, action: Action, icon: &'static str, label: &str, tip: &'static str) -> &mut Widget {
        self.out.widgets.push(Widget { rect, action, enabled: true, tip, active: false, look: Look::Button, icon, label: label.into(), hint: "", font: UI });
        self.out.widgets.last_mut().unwrap()
    }
    fn panel(&mut self, r: Rect) { self.out.panels.push((r, 12.0, false)); }
    fn divider(&mut self, x: f32, middle: f32) { self.out.lines.push(Rect::new(x, middle - 9.5, 1.0, 19.0)); }
    fn text(&mut self, text: &str, x: f32, y: f32, font: Font, align: Align, c: Color) { self.out.texts.push((text.into(), x, y, font, align, c)); }
    fn row(&mut self, x: f32, y: &mut f32, w: f32, h: f32, action: Action, icon: &'static str, label: &str, hint: &'static str) -> &mut Widget {
        let r = Rect::new(x, *y, w, h);
        *y += h;
        let row = self.add(r, action, icon, label, "");
        row.look = Look::Row;
        row.hint = hint;
        row.font = SMALL;
        row
    }
    fn rule(&mut self, x: f32, y: &mut f32, w: f32) { self.out.lines.push(Rect::new(x, *y + 7.0, w, 1.0)); *y += 15.0; }
}

/// Breaks text at `width`, between any characters but preferring spaces.
fn wrap(gfx: &Gfx, text: &str, font: Font, width: f32) -> Vec<String> {
    let mut rows = vec![];
    for line in text.split('\n') {
        let mut rest = line;
        while gfx.width(rest, font) > width {
            let mut end = 0;
            for (i, c) in rest.char_indices() {
                if i > 0 && gfx.width(&rest[..i + c.len_utf8()], font) > width { break; }
                end = i + c.len_utf8();
            }
            if end >= rest.len() { break; }
            if let Some(space) = rest[..end].rfind(' ').filter(|s| *s > end / 2) { end = space + 1; }
            rows.push(rest[..end].trim_end().to_owned());
            rest = &rest[end..];
        }
        rows.push(rest.to_owned());
    }
    rows
}

impl Chrome {
    pub fn build(gfx: &Gfx, s: &State) -> Self {
        let mut b = Builder { gfx, out: Chrome { widgets: vec![], panels: vec![], texts: vec![], lines: vec![], title: Rect::default(), search: Rect::default(), dialog: None, toast: None, over: (0, 0, 0, 0) } };
        b.top(s);
        b.tabs(s);
        if s.flow { b.flow(s); } else { b.mind(s); }
        b.out.over = (b.out.widgets.len(), b.out.panels.len(), b.out.texts.len(), b.out.lines.len());
        if !s.flow {
            match s.menu {
                Menu::None => {}
                Menu::File => b.file_menu(s),
                Menu::Context(x, y) => b.context_menu(s, x as f32, y as f32),
                Menu::Layout => b.layout_menu(s),
                Menu::Palette => b.palette(s),
            }
        }
        if let Some(d) = &s.dialog { b.dialog(s, d); }
        if let Some(t) = &s.toast {
            let font = SMALL;
            let rows = wrap(gfx, t, font, (s.width * 0.8 - 40.0).max(100.0));
            let w = rows.iter().map(|r| gfx.width(r, font)).fold(0.0, f32::max).ceil() + 40.0;
            let h = rows.len() as f32 * 19.2 + 26.0;
            b.out.toast = Some((Rect::new(((s.width - w) / 2.0).round(), s.height - 124.0 - h, w, h), rows));
        }
        b.out
    }

    /// The widget at a point, the topmost first. A dialog hides everything below it.
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let first = if self.dialog.is_some() { self.widgets.len() - self.dialog_buttons() } else { 0 };
        let over_menu = self.panels[self.over.1..].iter().any(|p| p.0.has(x, y));
        (first..self.widgets.len()).rev().find(|&i| self.widgets[i].rect.has(x, y)).filter(|&i| i >= self.over.0 || !over_menu)
    }
    fn dialog_buttons(&self) -> usize { self.widgets.iter().filter(|w| matches!(w.action, Action::Answer(_))).count() }
    /// Whether a point is not on the canvas.
    pub fn covers(&self, x: f32, y: f32) -> bool { self.dialog.is_some() || y < TOP || self.panels.iter().any(|p| p.0.has(x, y)) }
    /// Indexes of the open menu's rows, for the arrow keys.
    pub fn menu_rows(&self) -> Vec<usize> { (self.over.0..self.widgets.len()).filter(|&i| self.widgets[i].enabled && !matches!(self.widgets[i].action, Action::Answer(_))).collect() }

    pub fn paint(&self, p: &Painter, s: &State, hover: Option<usize>, pressed: bool, focus: Option<usize>) {
        let accent = if s.flow { FLOW } else { BLUE };
        p.fill(Rect::new(0.0, 0.0, s.width, TOP), 0.0, WHITE);
        p.fill(Rect::new(0.0, TOP - 1.0, s.width, 1.0), 0.0, 0xffef_f0f3);
        let all = (self.widgets.len() - self.dialog_buttons(), self.panels.len(), self.texts.len(), self.lines.len());
        for (from, to) in [((0, 0, 0, 0), self.over), (self.over, all)] {
            for &(r, radius, menu) in &self.panels[from.1..to.1] {
                if menu { p.shadow(r, radius, 12.0, 34.0, 0x1a1b_3655); } else { p.shadow(r, radius, 4.0, 14.0, 0x1226_3b5f); }
                p.fill(r, radius, WHITE);
                p.border(r, radius, 1.0, BORDER, Stroke::Solid);
            }
            for r in &self.lines[from.3..to.3] { p.fill(*r, 0.0, 0xffe7_e9ee); }
            for (i, w) in self.widgets.iter().enumerate().take(to.0).skip(from.0) { w.paint(p, accent, hover == Some(i), pressed, focus == Some(i), s.busy); }
            for (t, x, y, font, align, c) in &self.texts[from.2..to.2] { p.text(t, *x, *y, *font, *align, *c); }
        }
        if let Some((r, rows)) = &self.toast {
            p.shadow(*r, 9.0, 6.0, 20.0, 0x2026_3b5f);
            p.fill(*r, 9.0, 0xff30_3845);
            for (i, row) in rows.iter().enumerate() { p.text(row, r.x + r.w / 2.0, r.y + 13.0 + 9.6 + i as f32 * 19.2, SMALL, Align::Center, WHITE); }
        }
        if let Some((r, rows, title)) = &self.dialog {
            p.fill(Rect::new(0.0, 0.0, s.width, s.height), 0.0, 0x3218_293b);
            p.shadow(*r, 16.0, 15.0, 44.0, 0x3014_2541);
            p.fill(*r, 16.0, WHITE);
            p.text(title, r.x + 28.0, r.y + 45.0, Font::new(180, 700), Align::Left, INK);
            for (i, row) in rows.iter().enumerate() { p.text(row, r.x + 28.0, r.y + 87.0 + i as f32 * 24.7, UI, Align::Left, INK); }
            for (i, w) in self.widgets.iter().enumerate().skip(all.0) { w.paint(p, BLUE, hover == Some(i), pressed, focus == Some(i), false); }
        }
    }
}

impl Builder<'_> {
    fn top(&mut self, s: &State) {
        let small = s.width <= 740.0;
        let (pad, gap, middle) = if small { (14.0, 0.0, 32.0) } else { (25.0, 7.0, 32.0) };
        let mut x = pad + 28.0;
        if !small {
            self.text("MindLite", x + 11.0, middle, Font::new(160, 600), Align::Left, INK);
            x += 11.0 + self.gfx.width("MindLite", Font::new(160, 600)).ceil() + 24.0;
            self.divider(x, middle);
            x += 1.0;
        }
        if s.flow { return; }
        let button = if small { 8.0 } else { 12.0 };
        let word = self.gfx.width("文件", UI).ceil();
        let square = if small { 30.0 } else { 34.0 };
        let mut right = s.width - pad;
        let mut place = |w: f32| { right -= w; let r = Rect::new(right, 15.0, w, 34.0); right -= gap; r };
        let (help, search, palette, file) = (place(square), place(square), place(button * 2.0 + 26.0 + word), place(button * 2.0 + 52.0 + word));
        let w = self.add(file, Action::FileMenu, icons::FOLDER, "文件", "");
        w.active = s.menu == Menu::File;
        w.hint = "v";
        self.add(palette, Action::PaletteMenu, icons::PALETTE, "配色", "").active = s.menu == Menu::Palette;
        self.add(search, Action::Search, icons::SEARCH, "", "搜索节点 Ctrl+F");
        self.add(help, Action::Help, icons::HELP, "", "快捷键与使用说明");

        let font = Font::new(180, 600);
        let left = x + if small { 10.0 } else { 20.0 } - 6.0;
        let room = (file.x - 20.0 - left - 26.0).max(40.0);
        if s.title_editing { self.out.title = Rect::new(left, 14.0, room.min(560.0), 36.0); return; }
        let title = self.gfx.fitted(&s.title, font, room - 12.0);
        let w = self.gfx.width(&title, font).ceil() + 12.0;
        self.out.title = Rect::new(left, 15.0, w, 35.0);
        let r = self.out.title;
        let widget = self.add(r, Action::Title, "", &title, "双击编辑标题");
        widget.look = Look::Plain;
        widget.font = font;
        if s.busy { self.text("正在处理…", left + w + 24.0, middle, Font::new(110, 400), Align::Left, 0xff8d_99ad); }
    }

    fn tabs(&mut self, s: &State) {
        let r = Rect::new(((s.width - 167.0) / 2.0).round(), s.height - 56.0, 167.0, 44.0);
        self.panel(r);
        for (i, (label, action, on)) in [("脑图", Action::MindMode, !s.flow), ("流程图", Action::FlowMode, s.flow)].into_iter().enumerate() {
            let w = self.add(Rect::new(r.x + 6.0 + i as f32 * 79.0, r.y + 6.0, 76.0, 32.0), action, "", label, "");
            w.active = on;
            w.look = Look::Tab;
        }
    }

    fn mind(&mut self, s: &State) {
        let small = s.width <= 740.0;
        let column = s.width <= 1250.0;
        let left = if small { 12.0 } else { 22.0 };
        let bottom = s.height - 68.0 - 46.0;
        // Undo, redo, structure and centre.
        let y = if column { bottom - if small { 52.0 } else { 55.0 } } else { bottom };
        let r = Rect::new(left, y, 167.0, 46.0);
        self.panel(r);
        self.add(Rect::new(left + 6.0, y + 6.0, 34.0, 34.0), Action::Undo, icons::UNDO, "", "撤销 Ctrl+Z").enabled = s.undo;
        self.add(Rect::new(left + 43.0, y + 6.0, 34.0, 34.0), Action::Redo, icons::REDO, "", "重做 Ctrl+Y").enabled = s.redo;
        self.divider(left + 83.0, y + 23.0);
        self.add(Rect::new(left + 90.0, y + 6.0, 34.0, 34.0), Action::LayoutMenu, icons::LAYOUT, "", "结构与连线").active = s.menu == Menu::Layout;
        self.add(Rect::new(left + 127.0, y + 6.0, 34.0, 34.0), Action::Center, icons::HOME, "", "回到中心 Home");
        // Zoom.
        let x = if column { left } else { r.x + r.w + 9.0 };
        self.panel(Rect::new(x, bottom, 222.0, 46.0));
        self.add(Rect::new(x + 6.0, bottom + 6.0, 34.0, 34.0), Action::ZoomOut, icons::MINUS, "", "缩小 Ctrl+-");
        let value = self.add(Rect::new(x + 43.0, bottom + 6.0, 52.0, 34.0), Action::ZoomReset, "", &percent(s.zoom), "重置缩放 Ctrl+0");
        value.font = SMALL;
        self.add(Rect::new(x + 98.0, bottom + 6.0, 34.0, 34.0), Action::ZoomIn, icons::PLUS, "", "放大 Ctrl++");
        self.divider(x + 138.0, bottom + 23.0);
        self.add(Rect::new(x + 182.0, bottom + 6.0, 34.0, 34.0), Action::Fit, icons::FIT, "", "适应窗口").rect.x = x + 145.0;
        self.out.panels.last_mut().unwrap().0.w = 185.0;

        if s.selected {
            let (label, tool) = (s.width > 1120.0, if small { 30.0 } else { 34.0 });
            let done = if s.done { "取消完成" } else { "标记完成" };
            let done_width = if small { 32.0 } else { 50.0 + self.gfx.width(done, UI).ceil() };
            let (split, head) = (if small { 7.0 } else { 13.0 }, if label { 18.0 + self.gfx.width("节点", Font::new(110, 400)).ceil() } else { 0.0 });
            let step = if small { 0.0 } else { 3.0 };
            let width = 14.0 + head + if label { step } else { 0.0 } + 4.0 * tool + done_width + 2.0 * split + if small { 0.0 } else { tool } + 7.0 * step;
            let r = Rect::new(if small { s.width - 12.0 - width } else { ((s.width - width) / 2.0).round() }, s.height - 68.0 - 48.0, width, 48.0);
            self.panel(r);
            let (mut x, y) = (r.x + 7.0, r.y + 7.0);
            if label { self.text("节点", x + 9.0, r.y + 24.0, Font::new(110, 400), Align::Left, 0xffa5_aab6); x += head + step; }
            for (name, action, on, tip) in [("B", Action::Bold, s.bold, "粗体 Ctrl+B"), ("I", Action::Italic, s.italic, "斜体 Ctrl+I"), ("U", Action::Underline, s.underline, "下划线 Ctrl+U")] {
                let w = self.add(Rect::new(x, y, tool, 34.0), action, "", name, tip);
                w.active = on;
                w.font = Font { tenths: 170, weight: if name == "B" { 700 } else { 400 }, italic: name == "I", serif: true };
                x += tool + step;
            }
            self.divider(x + split / 2.0 - 0.5, r.y + 24.0);
            x += split + step;
            self.add(Rect::new(x, y, done_width, 34.0), Action::Done, CHECK_CIRCLE, if small { "" } else { done }, "").active = s.done;
            x += done_width + step;
            self.divider(x + split / 2.0 - 0.5, r.y + 24.0);
            x += split + step;
            self.add(Rect::new(x, y, tool, 34.0), Action::Child, icons::BRANCH, "", "添加子节点 Tab");
            if !small { self.add(Rect::new(x + tool + step, y, tool, 34.0), Action::Delete, icons::TRASH, "", "删除节点 Delete").enabled = s.can_delete; }
        }

        if let Some((at, count, missing)) = s.search {
            let font = Font::new(110, 400);
            let label = format!("{} / {}", if count == 0 { 0 } else { at + 1 }, count);
            let info = (self.gfx.width(&label, font).ceil() + 14.0).max(51.0);
            let input = if small { (s.width - 24.0 - 18.0 - 15.0 - info - 87.0 - 20.0).max(50.0) } else { 185.0 };
            let width = 18.0 + 15.0 + input + info + 87.0 + 20.0;
            let r = Rect::new(if small { 12.0 } else { s.width - 24.0 - width }, if small { 80.0 } else { 83.0 }, width, 46.0);
            self.panel(r);
            let icon = self.add(Rect::new(r.x + 9.0, r.y + 15.5, 15.0, 15.0), Action::None, icons::SEARCH, "", "");
            icon.look = Look::Plain;
            self.out.search = Rect::new(r.x + 28.0, r.y + 7.0, input, 32.0);
            let mut x = r.x + 28.0 + input + 4.0;
            self.text(&label, x + info / 2.0, r.y + 23.0, font, Align::Center, if missing { 0xffc0_8a30 } else { 0xff89_94a6 });
            x += info + 4.0;
            for (action, icon, tip) in [(Action::SearchPrev, icons::UP, "上一个 Shift+Enter"), (Action::SearchNext, icons::CHEVRON, "下一个 Enter"), (Action::SearchClose, icons::CLOSE, "关闭 Esc")] {
                self.add(Rect::new(x, r.y + 8.5, 29.0, 29.0), action, icon, "", tip).enabled = count > 0 || action == Action::SearchClose;
                x += 33.0;
            }
        }
    }

    fn popup(&mut self, r: Rect) { self.out.panels.push((r, 11.0, true)); }

    fn file_menu(&mut self, s: &State) {
        let r = Rect::new((s.width - if s.width <= 740.0 { 80.0 } else { 174.0 } - 262.0).max(8.0), 59.0, 262.0, 16.0 + 9.0 * 37.0 + 30.0);
        self.popup(r);
        let (x, w, mut y) = (r.x + 8.0, r.w - 16.0, r.y + 8.0);
        let y = &mut y;
        self.row(x, y, w, 37.0, Action::New, icons::PLUS, "新建导图", "Ctrl N");
        self.row(x, y, w, 37.0, Action::Open, icons::FOLDER, "打开…", "Ctrl O");
        self.row(x, y, w, 37.0, Action::Save, icons::SAVE, "保存", "Ctrl S");
        self.row(x, y, w, 37.0, Action::SaveAs, icons::SAVE, "另存为…", "Ctrl Shift S");
        self.rule(x, y, w);
        self.row(x, y, w, 37.0, Action::Import, icons::IMPORT, "导入 FreeMind…", ".mm");
        self.row(x, y, w, 37.0, Action::ExportMm, icons::EXPORT, "导出 FreeMind", ".mm");
        self.row(x, y, w, 37.0, Action::ExportPng, icons::IMAGE, "导出 PNG 图片", ".png");
        self.row(x, y, w, 37.0, Action::ExportSvg, icons::IMAGE, "导出 SVG 图片", ".svg");
        self.rule(x, y, w);
        self.row(x, y, w, 37.0, Action::Demo, icons::MIND, "打开示例导图", "");
    }

    fn context_menu(&mut self, s: &State, x: f32, y: f32) {
        let (w, h) = (220.0, 16.0 + 29.0 + 9.0 * 35.0 + 30.0);
        let r = Rect::new(x.min(s.width - w - 8.0).max(8.0), y.min(s.height - h - 8.0).max(8.0), w, h);
        self.popup(r);
        let (x, w, mut y) = (r.x + 8.0, r.w - 16.0, r.y + 8.0);
        let title = self.gfx.fitted(&s.node_title.replace('\n', " "), TINY, w - 20.0);
        self.text(&title, x + 10.0, y + 12.5, TINY, Align::Left, 0xff9a_a4b5);
        y += 29.0;
        let y = &mut y;
        self.row(x, y, w, 35.0, Action::Edit, icons::EDIT, "编辑文字", "F2");
        self.row(x, y, w, 35.0, Action::Child, icons::BRANCH, "添加子节点", "Tab");
        self.row(x, y, w, 35.0, Action::Sibling, icons::PLUS, "添加同级节点", "Enter");
        self.row(x, y, w, 35.0, Action::Fold, icons::FOLD, if s.folded { "展开分支" } else { "收起分支" }, "Space").enabled = s.can_fold;
        self.rule(x, y, w);
        self.row(x, y, w, 35.0, Action::Copy, icons::COPY, "复制子树", "Ctrl C");
        self.row(x, y, w, 35.0, Action::Cut, icons::CUT, "剪切子树", "Ctrl X").enabled = s.can_delete;
        self.row(x, y, w, 35.0, Action::Paste, icons::PASTE, "粘贴为子节点", "Ctrl V");
        self.rule(x, y, w);
        self.row(x, y, w, 35.0, Action::Done, CHECK_CIRCLE, if s.done { "取消完成" } else { "标记完成" }, "");
        self.row(x, y, w, 35.0, Action::Delete, icons::TRASH, "删除子树", "Delete").enabled = s.can_delete;
    }

    fn layout_menu(&mut self, s: &State) {
        let small = s.width <= 740.0;
        let above = if s.width <= 1250.0 { 169.0 + 8.0 } else { 114.0 + 8.0 };
        let h = 36.0 + 31.0 + 66.0 + 22.0 + 31.0 + 68.0;
        let r = Rect::new(if small { 12.0 } else { 22.0 }, (s.height - above - h).max(8.0), 316.0, h);
        self.popup(r);
        let (x, y) = (r.x + 18.0, r.y + 18.0);
        self.text("结构", x, y + 9.0, Font::new(120, 600), Align::Left, INK);
        for (i, (l, name)) in [(Layout::Auto, "自动"), (Layout::Right, "右"), (Layout::Left, "左"), (Layout::Down, "下"), (Layout::Both, "左右")].into_iter().enumerate() {
            let w = self.add(Rect::new(x + i as f32 * 57.0, y + 31.0, 52.0, 66.0), Action::SetLayout(l), icons::LAYOUTS[i], name, "");
            w.active = s.layout == Some(l);
            w.hint = "above";
            w.font = TINY;
        }
        let y = y + 31.0 + 66.0 + 22.0;
        self.text("分支线", x, y + 9.0, Font::new(120, 600), Align::Left, INK);
        for (i, name) in ["圆角折线", "柔和曲线"].into_iter().enumerate() {
            let w = self.add(Rect::new(x + i as f32 * 145.0, y + 31.0, 135.0, 68.0), Action::SetCurve(i == 1), icons::LINES[i], name, "");
            w.active = s.curve == (i == 1);
            w.hint = "line";
            w.font = TINY;
        }
    }

    fn palette(&mut self, s: &State) {
        let low = s.height <= 560.0;
        let (tile, name, gap) = if low { (22.0, 0.0, 5.0) } else { (34.0, 22.0, 12.0) };
        let w = 360f32.min(s.width - 24.0);
        let h = 36.0 + 31.0 + 38.0 + 23.0 + 31.0 + 6.0 * (tile + name) + 5.0 * gap;
        let r = Rect::new(s.width - w - if s.width <= 740.0 { 12.0 } else { 29.0 }, 59.0, w, h);
        self.popup(r);
        let (x, y, w) = (r.x + 18.0, r.y + 18.0, r.w - 36.0);
        self.text("导图配色", x, y + 9.0, Font::new(120, 600), Align::Left, INK);
        self.text("COLOR PALETTE", x + 58.0, y + 9.5, Font::new(90, 400), Align::Left, 0xffa1_a8b5);
        let part = (w - 6.0) / 3.0;
        for (i, (m, label)) in [(ColorMode::Single, "单一颜色"), (ColorMode::Branch, "分支配色"), (ColorMode::Random, "随机彩色")].into_iter().enumerate() {
            let b = self.add(Rect::new(x + 3.0 + i as f32 * part, y + 34.0, part, 32.0), Action::SetColorMode(m), "", label, "");
            b.active = s.color_mode == Some(m);
            b.font = Font::new(110, 400);
        }
        let y = y + 31.0 + 38.0 + 23.0;
        self.text("主题颜色", x, y + 9.0, Font::new(120, 600), Align::Left, INK);
        let column = (w - 30.0) / 4.0;
        for (i, color) in COLORS.iter().enumerate() {
            let at = Rect::new(x + (i % 4) as f32 * (column + 10.0), y + 31.0 + (i / 4) as f32 * (tile + name + gap), column, tile);
            let b = self.add(at, Action::SetColor(i), "", "", COLOR_NAMES[i]);
            b.look = Look::Swatch(i);
            b.active = s.color_mode == Some(ColorMode::Single) && s.color.eq_ignore_ascii_case(color);
            if !low { self.text(COLOR_NAMES[i], at.x + column / 2.0, at.y + tile + 14.0, TINY, Align::Center, 0xff92_99a6); }
        }
    }

    fn dialog(&mut self, s: &State, d: &Dialog) {
        let w = 520f32.min(s.width - 50.0);
        let rows = wrap(self.gfx, &d.message, UI, w - 56.0);
        // Too tall for the window: the last rows go, the buttons stay.
        let most = (((s.height - 40.0 - 160.0) / 24.7) as usize).max(1);
        let rows: Vec<String> = rows.into_iter().take(most).collect();
        let h = 160.0 + rows.len() as f32 * 24.7;
        let r = Rect::new(((s.width - w) / 2.0).round(), ((s.height - h) / 2.0).round(), w, h);
        let mut x = r.x + w - 28.0;
        let start = self.out.widgets.len();
        for (i, label) in d.buttons.iter().enumerate().rev() {
            let bw = (self.gfx.width(label, UI).ceil() + 32.0).max(65.0);
            x -= bw;
            let b = self.add(Rect::new(x, r.y + h - 28.0 - 36.0, bw, 36.0), Action::Answer(i), "", label, "");
            b.look = if i + 1 == d.buttons.len() { Look::Primary } else { Look::Button };
            b.hint = "answer";
            x -= 8.0;
        }
        self.out.widgets[start..].reverse();
        self.out.dialog = Some((r, rows, d.title.clone()));
    }

    fn flow(&mut self, s: &State) {
        // Tools.
        let labels = ["选择", "平移", "开始 / 结束", "步骤", "判断"];
        let tips = ["选择 (V)", "平移 (H)", "开始 / 结束 (O)", "步骤 (R)", "判断 (D)"];
        let marks = [18.0, 18.0, 14.0, 14.0, 16.0];
        let widths: Vec<f32> = labels.iter().zip(marks).map(|(l, m)| self.gfx.width(l, UI).ceil() + m + 26.0).collect();
        let total = widths.iter().sum::<f32>() + 4.0 * 3.0 + 12.0;
        let r = Rect::new(((s.width - total) / 2.0).round(), 62.0 + 18.0, total, 46.0);
        self.panel(r);
        let mut x = r.x + 6.0;
        for i in 0..5 {
            let w = self.add(Rect::new(x, r.y + 6.0, widths[i], 34.0), Action::Tool(i), ["", icons::HAND, "", "", ""][i], labels[i], tips[i]);
            w.active = s.tool == i;
            if i == 0 { w.icon = icons::CURSOR; }
            if i > 1 { w.hint = ["", "", "pill", "box", "diamond"][i]; }
            x += widths[i] + 3.0;
        }
        if s.flow_selected > 1 {
            let total = 12.0 + 8.0 * 32.0 + 2.0 * 7.0 + 9.0 * 3.0;
            let r = Rect::new(((s.width - total) / 2.0).round(), 62.0 + 68.0, total, 44.0);
            self.panel(r);
            let mut x = r.x + 6.0;
            let tips = ["左对齐 (Alt+A)", "水平居中 (Alt+H)", "右对齐 (Alt+D)", "顶端对齐 (Alt+W)", "垂直居中 (Alt+V)", "底端对齐 (Alt+S)", "水平平均分布 (Alt+Shift+H)", "垂直平均分布 (Alt+Shift+V)"];
            for i in 0..8 {
                if i == 3 || i == 6 { self.divider(x + 3.0, r.y + 22.0); x += 10.0; }
                self.add(Rect::new(x, r.y + 6.0, 32.0, 32.0), Action::Arrange(i), icons::ALIGN[i], "", tips[i]).enabled = i < 6 || s.flow_selected > 2;
                x += 35.0;
            }
        }
        let r = Rect::new(16.0, s.height - 66.0 - 46.0, 12.0 + 36.0 * 2.0 + 27.0 * 2.0 + 50.0 + 12.0, 46.0);
        self.panel(r);
        let mut x = r.x + 6.0;
        for (action, icon, label, tip, w, on) in [
            (Action::FlowUndo, icons::UNDO, "", "撤销 (Ctrl+Z)", 36.0, s.flow_undo), (Action::FlowRedo, icons::REDO, "", "重做 (Ctrl+Y)", 36.0, s.flow_redo),
            (Action::FlowZoomOut, "", "−", "缩小", 27.0, true), (Action::FlowReset, "", "%", "重置视图", 50.0, true), (Action::FlowZoomIn, "", "+", "放大", 27.0, true)] {
            let label = if label == "%" { percent(s.flow_zoom) } else { label.into() };
            self.add(Rect::new(x, r.y + 6.0, w, 34.0), action, icon, &label, tip).enabled = on;
            x += w + 3.0;
        }
        if let Some(t) = &s.flow_status { self.text(t, s.width - 16.0, s.height - 80.0, UI, Align::Right, 0xff9b_3228); }
    }
}

fn percent(z: f64) -> String { format!("{}%", (z * 100.0).round()) }

impl Widget {
    fn paint(&self, p: &Painter, accent: Color, hover: bool, pressed: bool, focus: bool, busy: bool) {
        let (r, hover) = (self.rect, hover && self.enabled);
        let alpha = if !self.enabled { 0.3 } else if busy && r.y < TOP { 0.5 } else { 1.0 };
        let danger = self.action == Action::Delete;
        let (mut back, mut ink_color) = (0, INK);
        if self.active { back = if accent == FLOW { 0xffee_ebf9 } else { 0xffea_f0ff }; ink_color = accent; }
        if hover { back = if danger { 0xffff_f0f0 } else if pressed { 0xffe7_ecf7 } else if self.active { back } else { 0xfff1_f4f9 }; if danger { ink_color = 0xffd6_4f4f; } }
        if self.action == Action::LayoutMenu { ink_color = BLUE; }
        match self.look {
            Look::Swatch(i) => {
                p.fill(r, 6.0, hex(COLORS[i]));
                p.border(r, 6.0, 1.0, 0x0800_0000, Stroke::Solid);
                if self.active { p.shape(icons::TICK, 24.0, Rect::new(r.x + r.w / 2.0 - 10.0, r.y + r.h / 2.0 - 10.0, 20.0, 20.0), None, Some((hex(ink(COLORS[i])), 2.7))); }
                if focus || hover { p.border(r.grow(2.0), 8.0, 2.0, fade(BLUE, if focus { 0.6 } else { 0.25 }), Stroke::Solid); }
                return;
            }
            Look::Plain => {
                if self.action == Action::None { p.icon(self.icon, r.x, r.y, r.w, INK); return; }
                if hover { p.fill(r, 5.0, 0xfff0_f4fc); }
                p.text(&self.label, r.x + 6.0, r.y + r.h / 2.0, self.font, Align::Left, fade(INK, alpha));
                return;
            }
            Look::Primary => { back = if hover { 0xff28_5be8 } else { BLUE }; ink_color = WHITE; }
            _ if self.hint == "answer" && !hover => back = 0xfff2_f4f8,
            _ => {}
        }
        if matches!(self.action, Action::SetColorMode(_)) {
            // The three modes share one grey track.
            p.fill(r.grow(3.0), 8.0, 0xfff4_f5f8);
            if self.active { back = WHITE; }
        }
        if back != 0 { p.fill(r, 7.0, back); }
        if focus { p.border(r, 7.0, 2.0, 0xff8d_aaff, Stroke::Solid); }
        let c = fade(ink_color, alpha);
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        match (self.look, self.hint) {
            (Look::Row, hint) => {
                let quiet = if hover && danger { c } else { fade(if self.rect.h > 36.0 { 0xff7b_8495 } else { 0xff92_9db0 }, alpha) };
                p.icon(self.icon, r.x + 10.0, cy - 8.0, 16.0, quiet);
                p.text(&self.label, r.x + 34.0, cy, self.font, Align::Left, c);
                p.text(hint, r.x + r.w - 10.0, cy, TINY, Align::Right, fade(0xff9c_a2af, alpha));
            }
            (_, "above") => {
                if self.active { p.border(r, 7.0, 1.0, 0xffcf_dbff, Stroke::Solid); }
                let c = if self.active { c } else { 0xff92_98a4 };
                p.shape(self.icon, 24.0, Rect::new(cx - 12.5, r.y + 10.0, 25.0, 25.0), None, Some((c, 1.77)));
                p.text(&self.label, cx, r.y + 49.0, self.font, Align::Center, c);
            }
            (_, "line") => {
                p.shape(self.icon, 1.0, Rect::new(cx - 42.0, r.y + 10.0, 0.94, 0.94), None, Some((c, 1.4)));
                p.text(&self.label, cx, r.y + 51.0, self.font, Align::Center, c);
            }
            (_, mark) => {
                let text = p.gfx().width(&self.label, self.font);
                let icon = match mark { "pill" | "box" => 14.0, "diamond" => 16.0, _ if self.icon.is_empty() => 0.0, _ => 18.0 };
                let icon = if r.w == 29.0 { 15.0 } else { icon };
                let gap = if icon > 0.0 && text > 0.0 { 8.0 } else { 0.0 };
                let more = if mark == "v" { 26.0 } else { 0.0 };
                let mut x = cx - (icon + gap + text + more) / 2.0;
                match mark {
                    "pill" | "box" => p.border(Rect::new(x, cy - 5.0, 14.0, 10.0), if mark == "pill" { 5.0 } else { 2.0 }, 1.5, c, Stroke::Solid),
                    "diamond" => p.shape("M8 1 15 8 8 15 1 8z", 16.0, Rect::new(x, cy - 8.0, 16.0, 16.0), None, Some((c, 1.5))),
                    _ if icon > 0.0 => p.icon(self.icon, x, cy - icon / 2.0, icon, c),
                    _ => {}
                }
                x += icon + gap;
                p.styled(&self.label, x, cy, self.font, Align::Left, c, self.action == Action::Underline, false);
                if mark == "v" { p.icon(icons::CHEVRON, x + text + 8.0, cy - 9.0, 18.0, c); }
            }
        }
    }
}