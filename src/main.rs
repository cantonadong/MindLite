//! The window: keyboard, pointer, text fields, files and questions around the two editors.
//! Everything runs on one thread; between messages the process does nothing.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use mindlite_core::{chrome::*, export, files::{self, Document, Export, Files}, flow, formats, gfx::{self, Font, Gfx, Rect}, layout::{self, Placed, Style}, mind::{self, Format, Mind, Response}, model::*, view};
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Direct2D::*, Gdi::*};
use windows::Win32::System::{Com::*, LibraryLoader::GetModuleHandleW};
use windows::Win32::UI::{Controls::*, HiDpi::*, Input::{Ime::*, KeyboardAndMouse::*}, WindowsAndMessaging::*};

const FLOW_TOP: f32 = 62.0;
const TOAST: usize = 1;
const CHECKPOINT: usize = 2;
const SEARCH: usize = 3;
const TIP: usize = 4;
const FLOW_SAVE: usize = 5;
const HELP: &str = "双击节点编辑，或选中后直接输入\nTab：添加子节点　编辑中 Enter：提交并退出\n未编辑时 Enter：添加同级（根节点为子级）\nShift+Enter：文字换行　Ctrl+A：选择视口内节点\nEsc：结束编辑 / 取消拖拽　F2：编辑\n拖拽仅调整结构：节点中心挂接，边缘调整顺序\n右键节点打开操作菜单\n拖拽空白或按住鼠标中键：平移\n方向键：按层级与视觉方向切换节点\nShift+↑ / ↓：调整当前节点及子树的同级顺序\nHome：回到中心\nSpace：折叠/展开分支　Delete：删除子树\nCtrl+C / X / V：复制 / 剪切 / 粘贴子树\n粘贴多行文字时，缩进自动转换为节点层级\nCtrl+F：搜索全部节点，Enter / Shift+Enter 切换结果\nCtrl+Z / Ctrl+Y：撤销 / 重做\nCtrl+B / I / U：粗体 / 斜体 / 下划线\nCtrl+滚轮、Ctrl +/-：缩放　Ctrl+0：重置\n\n文件保存在本地，默认保存为 FreeMind .mm 文件，标题可双击编辑。\nPNG / SVG 导出完整可见导图，不包含工具栏。";

/// What the text field is used for.
enum Edit { None, Node(Placed), Title, Flow(String) }
/// What happens after unsaved changes were dealt with.
#[derive(Clone, Copy)]
enum Next { New, Demo, Open, Import, Close }
/// The question on screen.
enum Ask { Info, LoseFlow, Discard(Next), Copy(Doc, bool), Recover(Document), ExportMm, Shrink(f64) }

struct App {
    hwnd: HWND, note: HWND, title: HWND, find: HWND,
    gfx: Rc<Gfx>, surface: Option<gfx::Surface>, icon: Option<ID2D1Bitmap>, scale: f32, size: (f32, f32),
    chrome: Chrome, state: State, stale: bool,
    mind: Mind, flow: flow::Editor, files: Files, flow_mode: bool, flow_loaded: bool, flow_locked: bool, flow_dirty: bool, own_recovery: bool, flow_status: Option<String>,
    menu: Menu, ask: Option<Ask>, dialog: Option<(String, String, Vec<&'static str>)>, toast: Option<String>, hint: Option<String>, tip: bool,
    edit: Edit, fonts: [Option<(HFONT, i32, bool, bool, i32)>; 2], ui_font: HFONT, primed: String, ime: bool, searching: bool,
    hover: Option<usize>, pressed: Option<usize>, focus: Option<usize>, captured: bool, tracking: bool, space: bool, pointer: (f32, f32), hot_tool: Option<String>,
    revision: u64, caption: String,
}
thread_local! { static APP: RefCell<Option<App>> = const { RefCell::new(None) }; }


fn main() {
    let files = Files::new();
    files.init_log();
    if let Err(e) = run(files) {
        files::log(&format!("STARTUP ERROR: {e:?}"));
        files::show_error(&format!("无法启动 MindLite：\n{}", e.message()));
        std::process::exit(1);
    }
}

fn run(files: Files) -> windows::core::Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_DBLCLKS, lpfnWndProc: Some(window), hInstance: instance, lpszClassName: w!("MindLite.Window"),
            hIcon: icon(instance, GetSystemMetrics(SM_CXICON)), hIconSm: icon(instance, GetSystemMetrics(SM_CXSMICON)), ..Default::default()
        };
        if RegisterClassExW(&class) == 0 { return Err(windows::core::Error::from_thread()); }
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), class.lpszClassName, w!("MindLite"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 800, 600, None, None, Some(instance), None)?;
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        let mut frame = RECT { right: (1240.0 * scale) as i32, bottom: (820.0 * scale) as i32, ..Default::default() };
        AdjustWindowRectExForDpi(&mut frame, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0), GetDpiForWindow(hwnd))?;
        SetWindowPos(hwnd, None, 0, 0, frame.right - frame.left, frame.bottom - frame.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE)?;
        let field = |style: i32| CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, WS_CHILD | WINDOW_STYLE(style as u32), -4000, -4000, 10, 10, Some(hwnd), None, Some(instance), None);
        let note = field(ES_MULTILINE | ES_CENTER | ES_AUTOVSCROLL)?;
        let (title, find) = (field(ES_AUTOHSCROLL)?, field(ES_AUTOHSCROLL)?);
        let _ = ShowWindow(note, SW_SHOWNA);
        SendMessageW(title, EM_SETLIMITTEXT, Some(WPARAM(120)), None);
        SendMessageW(find, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(w!("搜索所有节点…").as_ptr() as isize)));
        let gfx = Rc::new(Gfx::new()?);
        let mut app = App {
            hwnd, note, title, find, surface: None, icon: None, scale, size: (1240.0, 820.0), chrome: Chrome::build(&gfx, &State::default()), state: State::default(), stale: true,
            mind: Mind::new(Doc::blank(), (1240.0, 756.0), measurer(&gfx)), gfx, flow: flow::Editor::default(), files, flow_mode: false, flow_loaded: false, flow_locked: false, flow_dirty: false, own_recovery: false, flow_status: None,
            menu: Menu::None, ask: None, dialog: None, toast: None, hint: None, tip: false, edit: Edit::None, fonts: [None, None], ui_font: HFONT::default(), primed: String::new(), ime: true, searching: false,
            hover: None, pressed: None, focus: None, captured: false, tracking: false, space: false, pointer: (-1.0, -1.0), hot_tool: None, revision: 0, caption: String::new(),
        };
        app.rescaled();
        app.resized();
        app.start();
        APP.set(Some(app));
        let _ = ShowWindow(hwnd, SW_SHOWDEFAULT);
        files::log("window shown");
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if with(|a| a.filter(&msg)).unwrap_or(false) { continue; }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.set(None);
        CoUninitialize();
    }
    Ok(())
}

/// Runs `f` on the app, unless a call into Windows made by the app itself led here.
fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> { APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f)) }

extern "system" fn window(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_DESTROY { unsafe { PostQuitMessage(0) }; return LRESULT(0); }
    match with(|a| a.message(msg, w, l)) {
        // The app is busy, for example in a file dialog: it must be neither closed nor shut down without its unsaved work.
        None if matches!(msg, WM_CLOSE | WM_QUERYENDSESSION) => LRESULT(0),
        done => done.flatten().unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, w, l) }),
    }
}

fn icon(instance: HINSTANCE, size: i32) -> HICON { unsafe { LoadImageW(Some(instance), PCWSTR(1 as *const u16), IMAGE_ICON, size, size, LR_DEFAULTCOLOR).map(|h| HICON(h.0)).unwrap_or_default() } }
fn measurer(gfx: &Rc<Gfx>) -> mind::Measurer { let gfx = gfx.clone(); Box::new(move |text, style| gfx.advances(text, style)) }
fn down(key: VIRTUAL_KEY) -> bool { unsafe { GetKeyState(key.0 as i32) < 0 } }
/// Whether an input method is in the middle of a word in `field`: its keys are not ours then.
fn composing(field: HWND) -> bool {
    unsafe {
        let context = ImmGetContext(field);
        if context.is_invalid() { return false; }
        let length = ImmGetCompositionStringW(context, GCS_COMPSTR, None, 0);
        let _ = ImmReleaseContext(field, context);
        length > 0
    }
}
fn text_of(field: HWND) -> String {
    unsafe {
        let mut buffer = vec![0u16; GetWindowTextLengthW(field) as usize + 1];
        let n = GetWindowTextW(field, &mut buffer) as usize;
        String::from_utf16_lossy(&buffer[..n]).replace("\r\n", "\n")
    }
}
fn set_text(field: HWND, text: &str) { unsafe { let _ = SetWindowTextW(field, &HSTRING::from(text.replace("\r\n", "\n").replace('\n', "\r\n"))); } }
fn caret(field: HWND, all: bool) {
    unsafe {
        let end = GetWindowTextLengthW(field) as usize;
        SendMessageW(field, EM_SETSEL, Some(WPARAM(if all { 0 } else { end })), Some(LPARAM(end as isize)));
        SendMessageW(field, EM_SCROLLCARET, None, None);
    }
}
fn short(text: &str) -> String { let mut used = 0; text.chars().take_while(|c| { used += c.len_utf16(); used <= 40 }).collect() }

fn demo() -> Doc {
    fn node(text: &str, children: Vec<Node>) -> Node { Node { children, ..Node::new(text) } }
    let leaf = |text: &str| node(text, vec![]);
    let mut doc = Doc::blank();
    doc.root = node("我的灵感地图", vec![
        node("发现灵感", vec![leaf("捕捉一闪而过的想法"), leaf("连接不同的视角"), leaf("留一点想象的空间")]),
        node("梳理思路", vec![leaf("先有一个好问题"), node("把复杂拆成简单", vec![leaf("找到关键线索"), leaf("整理优先顺序")])]),
        node("开始行动", vec![leaf("从一个小目标开始"), leaf("专注当下的每一步")]),
        node("记录成长", vec![leaf("回顾今天的收获"), leaf("为下一次出发积蓄灵感")]),
    ]);
    doc
}

impl App {
    // ---- State shown around the canvas ----

    fn redraw(&self) { unsafe { let _ = InvalidateRect(Some(self.hwnd), None, false); } }
    /// The bars must be built again before they are painted or hit.
    fn refresh(&mut self) { self.stale = true; self.redraw(); }

    fn update(&mut self) {
        if !std::mem::take(&mut self.stale) { return; }
        let (m, e) = (&self.mind, self.mind.enabled());
        let path = self.path();
        let node = m.primary.as_deref().and_then(|id| m.store.doc.root.find(id));
        let (fe, tool) = (self.flow.enabled(), match self.flow.tool() { flow::Tool::Select => 0, flow::Tool::Pan => 1, flow::Tool::Draw(k) => 2 + k as usize });
        self.state = State {
            width: self.size.0, height: self.size.1, flow: self.flow_mode, menu: self.menu, busy: false,
            title: m.document_name(path.as_deref()).into(), title_editing: matches!(self.edit, Edit::Title), dirty: m.dirty(), undo: e.undo, redo: e.redo, zoom: m.zoom,
            selected: node.is_some(), bold: node.is_some_and(|n| n.bold), italic: node.is_some_and(|n| n.italic), underline: node.is_some_and(|n| n.underline), done: node.is_some_and(|n| n.done),
            can_delete: e.delete, can_fold: e.fold, folded: node.is_some_and(|n| n.collapsed), node_title: node.map(|n| if n.text.is_empty() { "空白节点".into() } else { short(&n.text) }).unwrap_or_default(),
            layout: Some(m.store.doc.layout), curve: m.store.doc.curve, color_mode: Some(m.store.doc.color_mode), color: m.store.doc.color.clone(),
            search: self.searching.then(|| (m.search.current.unwrap_or(0), m.search.matches.len(), !m.search.query.is_empty() && m.search.matches.is_empty())),
            tool, flow_selected: self.flow.nodes().iter().filter(|n| self.flow.selection().contains(&n.id)).count(), flow_undo: fe.undo, flow_redo: fe.redo, flow_zoom: self.flow.view().z,
            dialog: self.dialog.as_ref().map(|(title, message, buttons)| Dialog { title: title.clone(), message: message.clone(), buttons: buttons.clone() }), toast: self.toast.clone(), flow_status: self.flow_status.clone(),
        };
        self.chrome = Chrome::build(&self.gfx, &self.state);
        self.hover = self.chrome.hit(self.pointer.0, self.pointer.1);
        if self.focus.is_some_and(|i| i >= self.chrome.widgets.len()) { self.focus = None; }
        self.place_fields();
    }

    /// Call after anything that may have changed the map or its selection.
    fn changed(&mut self) {
        if self.revision != self.mind.store.revision {
            self.revision = self.mind.store.revision;
            unsafe { SetTimer(Some(self.hwnd), CHECKPOINT, 800, None); }
        }
        let path = self.path();
        let caption = format!("{}{} — MindLite", if self.mind.dirty() { "● " } else { "" }, self.mind.document_name(path.as_deref()));
        if caption != self.caption {
            unsafe { let _ = SetWindowTextW(self.hwnd, &HSTRING::from(caption.as_str())); }
            self.caption = caption;
        }
        self.prime();
        self.refresh();
    }

    /// The waiting text field already holds the text of the selected node, so that an input method can start in it.
    fn prime(&mut self) {
        if !matches!(self.edit, Edit::None) { return; }
        let node = if self.flow_mode || self.ask.is_some() { None } else { self.mind.primary.as_deref().and_then(|id| self.mind.store.doc.root.find(id)) };
        let ime = node.is_some();
        let text = node.map_or("", |n| n.text.as_str());
        if text != self.primed {
            self.primed = text.into();
            set_text(self.note, &self.primed);
            caret(self.note, false);
        }
        if ime != self.ime {
            self.ime = ime;
            unsafe { let _ = ImmAssociateContextEx(self.note, HIMC::default(), if ime { IACE_DEFAULT } else { 0 }); }
        }
    }

    fn path(&self) -> Option<String> { self.files.current().map(|p| p.display().to_string()) }
    fn say(&mut self, text: impl Into<String>) {
        self.toast = Some(text.into());
        unsafe { SetTimer(Some(self.hwnd), TOAST, 3600, None); }
        self.refresh();
    }
    fn ask(&mut self, ask: Ask, title: &str, message: impl Into<String>, buttons: Vec<&'static str>) {
        self.finish(false);
        self.menu = Menu::None;
        self.ask = Some(ask);
        self.dialog = Some((title.into(), message.into(), buttons));
        self.focus = None;
        self.changed();
        self.take_focus();
    }
    fn fail(&mut self, message: impl Into<String>) { self.ask(Ask::Info, "操作未完成", message, vec!["确定"]); }
    fn answer(&mut self, choice: Option<usize>) {
        let (Some(ask), Some((_, _, buttons))) = (self.ask.take(), self.dialog.take()) else { return };
        self.focus = None;
        self.changed();
        let yes = choice == Some(buttons.len() - 1);
        match ask {
            Ask::Info => {}
            Ask::Discard(next) if yes => { if self.save(false) { self.go(next) } }
            Ask::Discard(next) if choice == Some(1) => self.go(next),
            Ask::Copy(doc, toast) if yes => { self.load(doc, None, true); if toast { self.say("已打开导图副本，保存时另存为 .mm"); } }
            Ask::Recover(d) if yes => match d.parse() { Ok(o) => { self.own_recovery = true; self.load(o.doc, d.path, true) } Err(e) => self.fail(e) },
            Ask::Recover(_) => { let _ = self.files.checkpoint(None); }
            Ask::LoseFlow if yes => self.quit(),
            Ask::ExportMm if yes => self.write_export(Export::Mm, 1.0),
            Ask::Shrink(scale) if yes => self.write_export(Export::Png, scale),
            Ask::Shrink(_) if choice == Some(1) => self.write_export(Export::Svg, 1.0),
            _ => {}
        }
    }

    // ---- Documents ----

    fn start(&mut self) {
        match self.files.startup() {
            Ok(Some(d)) if d.recovery => {
                let message = if d.path.is_some() { "发现上次未保存的修改，恢复后保存将直接覆盖原文件。" } else { "发现上次未保存的导图，可以恢复后保存。" };
                self.ask(Ask::Recover(d), "恢复上次的编辑？", message, vec!["忽略", "恢复"]);
            }
            Ok(Some(d)) => self.accept(d, false, false),
            Ok(None) => self.changed(),
            Err(e) => self.fail(e),
        }
    }
    fn accept(&mut self, d: Document, import: bool, toast: bool) {
        match d.parse() {
            Err(e) => self.fail(e),
            Ok(o) if o.requires_copy => self.ask(Ask::Copy(o.doc, toast), "以副本打开 FreeMind 文件", "这份文件包含当前版本不能完整保留的备注、链接或其他属性。可打开已支持的节点内容，并另存为 .mm；原文件不会被直接覆盖。", vec!["取消", "打开副本"]),
            Ok(o) => {
                self.load(o.doc, if import { None } else { d.path }, import);
                if toast { self.say(if import { "已打开导图副本，保存时另存为 .mm" } else { "已打开导图" }); }
            }
        }
    }
    fn load(&mut self, doc: Doc, path: Option<PathBuf>, unsaved: bool) {
        self.close_search();
        self.files.set_current(path);
        self.mind = Mind::new(doc, self.mind.canvas, measurer(&self.gfx));
        if unsaved { self.mind.store.mark_unsaved(); }
        self.revision = u64::MAX;
        self.changed();
    }
    fn discard_then(&mut self, next: Next) {
        self.finish(false);
        if self.mind.dirty() { self.ask(Ask::Discard(next), "保存当前导图？", "当前导图有未保存的修改。", vec!["取消", "不保存", "保存"]); } else { self.go(next); }
    }
    fn go(&mut self, next: Next) {
        match next {
            Next::New => self.load(Doc::blank(), None, false),
            Next::Demo => self.load(demo(), None, true),
            Next::Open | Next::Import => {
                let import = matches!(next, Next::Import);
                let chosen = self.files.open(self.hwnd, import);
                self.returned();
                match chosen { Ok(Some(d)) => self.accept(d, import, true), Ok(None) => {}, Err(e) => self.fail(e) }
            }
            Next::Close => {
                self.save_flow();
                if self.flow_dirty && !self.flow_locked { return self.ask(Ask::LoseFlow, "流程图未能保存", "无法写入本地流程图。关闭后，最近的修改会丢失。", vec!["取消", "仍然关闭"]); }
                self.quit();
            }
        }
    }
    fn quit(&mut self) {
        self.clear_recovery();
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }
    /// Removes the record of this window. One left by a crash stays until the user has been asked about it.
    fn clear_recovery(&mut self) { if std::mem::take(&mut self.own_recovery) { let _ = self.files.checkpoint(None); } }
    /// Records unsaved work, with the text still being typed; false when that failed.
    fn checkpoint(&mut self) -> bool {
        let typed = if let Edit::Node(at) = &self.edit { Some((at.id.clone(), text_of(self.note))) } else { None };
        let mut draft = None;
        if let Some((id, text)) = typed {
            if let Some(n) = self.mind.store.doc.root.find_mut(&id).filter(|n| n.text != text) {
                let old = std::mem::replace(&mut n.text, text);
                draft = Some(self.mind.store.doc.to_json());
                if let Some(n) = self.mind.store.doc.root.find_mut(&id) { n.text = old; }
            }
        }
        if draft.is_none() && !self.mind.dirty() { self.clear_recovery(); return true; }
        self.own_recovery = true;
        match self.files.checkpoint(Some(draft.as_deref().unwrap_or(self.mind.store.snapshot()))) { Ok(()) => true, Err(e) => { files::log(&e); false } }
    }
    /// A system dialog swallowed the messages of this window.
    fn returned(&mut self) { self.resized(); self.captured = false; self.take_focus(); }
    fn suggested(&self, other: &str) -> String {
        let d = &self.mind.store.doc;
        [d.title.clone(), short(&d.root.text), other.into()].into_iter().find(|s| !s.is_empty()).unwrap_or_default()
    }
    fn mm(&self) -> Result<String, String> {
        let measure = |text: &str, style: Style| self.gfx.advances(text, style);
        formats::to_mm(&self.mind.store.doc, &mut |n, root| layout::size(n, root, &measure))
    }
    fn save(&mut self, save_as: bool) -> bool {
        self.finish(false);
        let name = self.suggested("未命名导图");
        let saved = match self.mm() { Ok(xml) => self.files.save(self.hwnd, &xml, save_as, &name), Err(e) => Err(e) };
        self.returned();
        match saved {
            Ok(Some(path)) => {
                let now = self.mind.store.snapshot().to_owned();
                self.mind.store.mark_saved(now);
                self.clear_recovery();
                self.changed();
                self.say(format!("已保存到 {}", path.display()));
                true
            }
            Ok(None) => false,
            Err(e) => { self.fail(e); false }
        }
    }
    fn write_export(&mut self, kind: Export, scale: f64) {
        let doc = &self.mind.store.doc;
        let measure = |text: &str, style: Style| self.gfx.advances(text, style);
        let bytes = match kind {
            Export::Mm => self.mm().map(String::into_bytes),
            Export::Svg => formats::svg(doc, &mut |n, root| layout::size(n, root, &measure)).map(|s| s.text.into_bytes()),
            Export::Png => export::png(&self.gfx, doc, scale),
        };
        let done = bytes.and_then(|b| self.files.export(self.hwnd, kind, &b, &self.suggested("思维导图")));
        self.returned();
        match done { Ok(Some(p)) => self.say(format!("已导出到 {}", p.display())), Ok(None) => {}, Err(e) => self.fail(e) }
    }
    fn export_png(&mut self) {
        let b = layout::bounds(&self.mind.nodes);
        let (w, h) = ((b.right - b.left).ceil(), (b.bottom - b.top).ceil());
        let scale = export::safe_scale(w, h);
        if scale < 1.0 {
            self.ask(Ask::Shrink(scale), "调整图片尺寸", format!("完整导图为 {w} × {h} 像素。建议按 {}% 导出，或改用无损 SVG。", (scale * 100.0).floor()), vec!["取消", "导出 SVG", "缩小导出"]);
        } else { self.write_export(Export::Png, 1.0); }
    }

    // ---- Text fields ----

    fn take_focus(&self) {
        let field = if matches!(self.edit, Edit::Title) { self.title } else if self.searching && matches!(self.edit, Edit::None) && self.ask.is_none() && self.state.search.is_none() { self.find } else { self.note };
        unsafe { let _ = SetFocus(Some(field)); }
    }
    fn focus_note(&self) { unsafe { let _ = SetFocus(Some(self.note)); } }
    fn place(&self, field: HWND, r: Rect) {
        let px = |v: f32| (v * self.scale).round() as i32;
        unsafe { let _ = SetWindowPos(field, None, px(r.x), px(r.y), px(r.w).max(4), px(r.h).max(4), SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW); }
    }
    fn away(&self, field: HWND) { unsafe { let _ = SetWindowPos(field, None, -4000, -4000, 10, 10, SWP_NOZORDER | SWP_NOACTIVATE); } }
    /// Fields that belong to the bars follow them.
    fn place_fields(&self) {
        let line = 13.0 * 1.45;
        if self.searching && !self.flow_mode && self.dialog.is_none() {
            let r = self.chrome.search;
            self.place(self.find, Rect::new(r.x, r.y + (r.h - line) / 2.0, r.w, line));
        } else { self.away(self.find); }
        if matches!(self.edit, Edit::Title) {
            let r = self.chrome.title;
            self.place(self.title, Rect::new(r.x + 9.0, r.y + 5.0, r.w - 18.0, r.h - 10.0));
        }
    }

    fn make_font(&self, tenths: f32, bold: i32, italic: bool) -> (HFONT, i32) {
        let mut f = LOGFONTW { lfHeight: -(tenths / 10.0 * self.scale).round().max(1.0) as i32, lfWeight: bold, lfItalic: italic as u8, lfQuality: CLEARTYPE_QUALITY, ..Default::default() };
        for (to, from) in f.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) { *to = from; }
        unsafe {
            let font = CreateFontIndirectW(&f);
            let dc = GetDC(Some(self.hwnd));
            let old = SelectObject(dc, font.into());
            let mut m = TEXTMETRICW::default();
            let _ = GetTextMetricsW(dc, &mut m);
            SelectObject(dc, old);
            ReleaseDC(Some(self.hwnd), dc);
            (font, m.tmHeight + m.tmExternalLeading)
        }
    }
    /// Gives a field a font, made only when it differs from the last; returns the line height in logical pixels.
    fn dress(&mut self, slot: usize, field: HWND, font: Font, zoom: f32) -> f32 {
        let (size, bold) = ((font.tenths as f32 * zoom).round(), font.weight > 400);
        let key = ((size * self.scale) as i32, bold, font.italic);
        if self.fonts[slot].is_none_or(|f| (f.1, f.2, f.3) != key) {
            let (made, height) = self.make_font(size, font.weight as i32, font.italic);
            unsafe {
                SendMessageW(field, WM_SETFONT, Some(WPARAM(made.0 as usize)), Some(LPARAM(1)));
                if let Some(old) = self.fonts[slot].replace((made, key.0, key.1, key.2, height)) { let _ = DeleteObject(old.0.into()); }
            }
        }
        self.fonts[slot].map_or(20.0, |f| f.4 as f32) / self.scale
    }

    /// Keeps the field on the node being edited; the node grows with its text.
    fn place_edit(&mut self) {
        match &self.edit {
            Edit::Node(before) => {
                let id = before.id.clone();
                let Some(n) = self.mind.store.doc.root.find(&id) else { return };
                let root = before.parent.is_none();
                let now = Node { id: id.clone(), text: text_of(self.note), bold: n.bold, italic: n.italic, done: n.done, ..Node::default() };
                let (gfx, z, (px, py)) = (self.gfx.clone(), self.mind.zoom, self.mind.pan);
                let size = layout::size(&now, root, &|t, s| gfx.advances(t, s));
                let Some(&i) = self.mind.positions.get(&id) else { return };
                let at = &mut self.mind.nodes[i];
                (at.width, at.height) = (size.width, size.height);
                let (x, y) = ((px + at.x * z) as f32, (py + at.y * z) as f32 + TOP);
                let (pad, mark, z) = (if root { 24.0 } else { 16.0 }, if !now.done { 0.0 } else if root { 15.0 } else { 13.0 }, z as f32);
                let (w, h) = ((size.width as f32 - 2.0 * pad - 2.0 * mark + 10.0) * z, size.height as f32 * z);
                let line = self.dress(0, self.note, Font::node(Style { root, bold: now.bold, italic: now.italic }), z);
                // The width decides how many lines there are, so it comes first.
                self.place(self.note, Rect::new(x + mark * z - w / 2.0, y - h / 2.0 + 3.0 * z, w, h - 6.0 * z));
                let tall = (unsafe { SendMessageW(self.note, EM_GETLINECOUNT, None, None).0.max(1) } as f32 * line).min(h - 6.0 * z);
                self.place(self.note, Rect::new(x + mark * z - w / 2.0, y - tall / 2.0, w, tall));
            }
            Edit::Flow(_) => {
                let Some(r) = self.flow_field() else { return };
                let line = self.dress(0, self.note, Font::new(140, 400), self.flow.view().z as f32);
                self.place(self.note, Rect::new(r.x + 5.0, r.y + 5.0, r.w - 10.0, (r.h - 10.0).max(line)));
            }
            _ => {}
        }
    }
    /// The white box over the shape being edited.
    fn flow_field(&self) -> Option<Rect> {
        let Edit::Flow(id) = &self.edit else { return None };
        let (n, v) = (self.flow.nodes().iter().find(|n| n.id == *id)?, self.flow.view());
        let (w, h) = ((n.w * 0.76 * v.z) as f32, (n.h * 0.6 * v.z) as f32);
        Some(Rect::new((v.x + n.x * v.z) as f32 - w / 2.0, (v.y + n.y * v.z) as f32 - h / 2.0 + FLOW_TOP, w, h))
    }

    /// Starts editing. The field may already hold a character or a composition.
    fn edit_node(&mut self, id: &str) {
        self.finish(false);
        self.menu = Menu::None;
        if self.mind.primary.as_deref() != Some(id) || self.mind.selection.len() > 1 { self.mind.select(Some(id.into()), vec![]); }
        self.changed();
        let Some(at) = self.mind.placed(id).cloned() else { return };
        self.edit = Edit::Node(at);
        self.focus_note();
        self.place_edit();
    }
    fn edit_flow(&mut self, id: String) {
        self.finish(false);
        let Some(text) = self.flow.nodes().iter().find(|n| n.id == id).map(|n| n.text.clone()) else { return };
        self.edit = Edit::Flow(id);
        unsafe { SendMessageW(self.note, EM_SETLIMITTEXT, Some(WPARAM(240)), None); let _ = ImmAssociateContextEx(self.note, HIMC::default(), IACE_DEFAULT); }
        self.ime = true;
        set_text(self.note, &text);
        self.focus_note();
        self.place_edit();
        caret(self.note, true);
        self.refresh();
    }
    fn edit_title(&mut self) {
        self.finish(false);
        self.menu = Menu::None;
        let path = self.path();
        let name = self.mind.document_name(path.as_deref()).to_owned();
        let bare = if self.mind.store.doc.title.is_empty() { [".mm", ".mindlite"].iter().find_map(|e| name.len().checked_sub(e.len()).filter(|&i| name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(e)).map(|i| &name[..i])).unwrap_or(&name) } else { &name };
        self.edit = Edit::Title;
        self.dress(1, self.title, Font::new(180, 600), 1.0);
        set_text(self.title, bare);
        self.stale = true;
        self.update();
        unsafe { let _ = SetFocus(Some(self.title)); }
        caret(self.title, true);
        self.redraw();
    }
    /// Takes over what was typed and puts the field away.
    fn finish(&mut self, cancel: bool) {
        match std::mem::replace(&mut self.edit, Edit::None) {
            Edit::None => return,
            Edit::Node(before) => {
                let (id, text) = (before.id.clone(), text_of(self.note));
                if let Some(&i) = self.mind.positions.get(&id) { self.mind.nodes[i] = before; }
                self.away(self.note);
                // Not what the field now holds: it is filled again for the next node.
                self.primed = "\u{0}".into();
                if !cancel { let r = self.mind.set_text(&id, &text); if let Some(t) = r.toast { self.say(t); } }
            }
            Edit::Title => {
                let (text, path) = (text_of(self.title), self.path());
                self.away(self.title);
                self.focus_note();
                if !cancel { self.mind.set_title(&text, path.as_deref()); }
            }
            Edit::Flow(id) => {
                let text = text_of(self.note);
                self.away(self.note);
                self.primed = "\u{0}".into();
                unsafe { SendMessageW(self.note, EM_SETLIMITTEXT, Some(WPARAM(0)), None); }
                if !cancel { self.flow.set_text(&id, &text); self.flow_changed(); }
            }
        }
        self.changed();
    }

    fn open_search(&mut self) {
        self.finish(false);
        self.menu = Menu::None;
        self.searching = true;
        self.stale = true;
        self.update();
        unsafe { let _ = SetFocus(Some(self.find)); }
        caret(self.find, true);
        self.redraw();
    }
    fn close_search(&mut self) {
        if !std::mem::take(&mut self.searching) { return; }
        unsafe { let _ = KillTimer(Some(self.hwnd), SEARCH); }
        set_text(self.find, "");
        self.mind.search("");
        self.focus_note();
        self.refresh();
    }
    fn search_now(&mut self, step: i32) {
        unsafe { let _ = KillTimer(Some(self.hwnd), SEARCH); }
        let query = text_of(self.find);
        if query.trim().to_lowercase() != self.mind.search.query { self.mind.search(&query) } else { self.mind.go(step) }
        self.changed();
    }

    // ---- Commands ----

    fn act(&mut self, action: Action) {
        use Action::*;
        if let Answer(i) = action { return self.answer(Some(i)); }
        self.cancel_gesture();
        if !matches!(action, Title) { self.finish(false); }
        self.focus = Option::None;
        let menu = std::mem::replace(&mut self.menu, Menu::None);
        let toggle = |m: Menu| if menu == m { Menu::None } else { m };
        match action {
            FileMenu => self.menu = toggle(Menu::File),
            PaletteMenu => self.menu = toggle(Menu::Palette),
            LayoutMenu => self.menu = toggle(Menu::Layout),
            Search => return self.open_search(),
            SearchPrev => { self.mind.go(-1) }
            SearchNext => { self.mind.go(1) }
            SearchClose => self.close_search(),
            Help => self.ask(Ask::Info, "让想法，自由生长。", HELP, vec!["确定"]),
            Undo => self.mind.undo(),
            Redo => self.mind.redo(),
            Center => self.mind.home(),
            ZoomIn => self.mind.zoom_step(1),
            ZoomOut => self.mind.zoom_step(-1),
            ZoomReset => self.mind.zoom_step(0),
            Fit => self.mind.fit(),
            Bold => self.mind.toggle(Format::Bold),
            Italic => self.mind.toggle(Format::Italic),
            Underline => self.mind.toggle(Format::Underline),
            Done => self.mind.toggle(Format::Done),
            Child | Sibling => { let r = self.mind.add(action == Sibling); return self.respond(r); }
            Action::Edit => { if let Some(id) = self.mind.primary.clone() { return self.edit_node(&id); } }
            Fold => { if let Some(id) = self.mind.primary.clone() { self.mind.fold(&id); } }
            Delete => self.mind.delete(),
            Copy | Cut => self.copy(action == Cut),
            Paste => self.paste(),
            New => self.discard_then(Next::New),
            Demo => self.discard_then(Next::Demo),
            Open => self.discard_then(Next::Open),
            Import => self.discard_then(Next::Import),
            Save => { self.save(false); }
            SaveAs => { self.save(true); }
            ExportMm => self.ask(Ask::ExportMm, "导出 FreeMind", "文字、层级、折叠、粗体和斜体可映射到 FreeMind；布局、位置、配色、下划线和完成状态使用 MindLite 扩展属性保存，其他软件可能忽略这些属性。", vec!["取消", "导出"]),
            ExportPng => self.export_png(),
            ExportSvg => self.write_export(Export::Svg, 1.0),
            SetLayout(l) => self.mind.set_layout(l),
            SetCurve(v) => { self.menu = menu; self.mind.set_curve(v) }
            SetColorMode(m) => { self.menu = menu; self.mind.set_color_mode(m) }
            SetColor(i) => { self.menu = menu; self.mind.set_color(formats::COLORS[i]) }
            MindMode => self.mode(false),
            FlowMode => self.mode(true),
            Tool(i) => self.flow.set_tool([flow::Tool::Select, flow::Tool::Pan, flow::Tool::Draw(flow::Kind::Terminal), flow::Tool::Draw(flow::Kind::Process), flow::Tool::Draw(flow::Kind::Decision)][i]),
            Arrange(i) => { use flow::Align::*; self.flow.align([Left, HCenter, Right, Top, VCenter, Bottom, DistributeH, DistributeV][i]) }
            FlowUndo => self.flow.undo(),
            FlowRedo => self.flow.redo(),
            FlowZoomIn | FlowZoomOut => { let c = self.flow_size(); self.flow.zoom(if action == FlowZoomIn { 1.15 } else { 1.0 / 1.15 }, [c[0] / 2.0, c[1] / 2.0]) }
            FlowReset => self.flow.reset_view(),
            None | Title | Answer(_) => {}
        }
        if self.flow_mode { self.flow_changed(); }
        self.changed();
    }

    fn respond(&mut self, r: Response) {
        self.hint = if self.mind.drag.is_some() { r.hint } else { None };
        if let Some((x, y)) = r.menu { self.menu = Menu::Context(x as i32, (y + TOP as f64) as i32); }
        if let Some(t) = r.toast { self.say(t); }
        if r.redraw { self.redraw(); }
        if let Some(id) = r.edit { self.edit_node(&id); }
    }
    fn copy(&mut self, cut: bool) {
        match self.mind.capture(cut) {
            Err(e) => { if !e.is_empty() { self.say(e); } }
            Ok((text, done)) => match files::clipboard_write(self.hwnd, &text, self.mind.copied_json().as_deref()) {
                Err(e) => self.fail(e),
                Ok(()) => { if cut { self.mind.delete(); } self.say(done); }
            },
        }
    }
    fn paste(&mut self) {
        match files::clipboard_read(self.hwnd) {
            Err(e) => self.fail(e),
            Ok((text, tree)) => {
                if let Some(json) = tree { self.mind.adopt(&text, &json); }
                let r = self.mind.paste(&text, None);
                self.respond(r);
            }
        }
    }

    fn mode(&mut self, flow: bool) {
        if flow && !std::mem::replace(&mut self.flow_loaded, true) {
            match self.files.load_flowchart() {
                Ok(None) => {}
                Ok(Some(json)) => match flow::Editor::try_from_json(&json) {
                    Some(f) => self.flow = f,
                    None => { self.flow_locked = true; self.flow_status = Some("本地流程图已损坏，本次修改不会保存".into()); }
                },
                // What cannot be read must not be replaced by an empty chart.
                Err(e) => { files::log(&e); self.flow_locked = true; self.flow_status = Some("无法读取本地流程图，本次修改不会保存".into()); }
            }
        }
        self.flow_mode = flow;
        self.space = false;
        self.focus_note();
    }
    fn flow_changed(&mut self) {
        if self.flow.take_changed() { self.flow_dirty = true; unsafe { SetTimer(Some(self.hwnd), FLOW_SAVE, 300, None); } }
        self.refresh();
    }
    fn save_flow(&mut self) {
        if !self.flow_dirty || self.flow_locked { unsafe { let _ = KillTimer(Some(self.hwnd), FLOW_SAVE); } return; }
        // Not while dragging: Escape would take the shape back, but not what was saved. The timer comes again.
        if self.flow.active() { return; }
        unsafe { let _ = KillTimer(Some(self.hwnd), FLOW_SAVE); }
        let status = self.files.save_flowchart(&self.flow.to_json()).err().map(|e| { files::log(&e); "本地保存失败，请保留当前窗口".to_string() });
        self.flow_dirty = status.is_some();
        if status != self.flow_status { self.flow_status = status; self.refresh(); }
    }
    fn flow_size(&self) -> flow::Point { [self.size.0 as f64, (self.size.1 - FLOW_TOP) as f64] }

    // ---- Keyboard ----

    /// Looks at a message before the focused field gets it; true when it must not.
    fn filter(&mut self, m: &MSG) -> bool {
        let key = VIRTUAL_KEY(m.wParam.0 as u16);
        match m.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => self.key(key, m.hwnd, m.lParam.0 >> 30 & 1 == 1),
            WM_KEYUP if key == VK_SPACE => { self.space = false; false }
            WM_CHAR if m.hwnd == self.note && matches!(self.edit, Edit::None) => {
                if m.wParam.0 < 32 || m.wParam.0 == 127 || self.flow_mode || self.ask.is_some() { return true; }
                let Some(id) = self.mind.primary.clone() else { return true };
                self.edit_node(&id);
                caret(self.note, true); // The character replaces the text.
                false
            }
            _ => false,
        }
    }

    fn key(&mut self, key: VIRTUAL_KEY, field: HWND, repeat: bool) -> bool {
        let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
        if key == VK_PROCESSKEY {
            // An input method starts composing: show the field, which already holds the text.
            if field == self.note && matches!(self.edit, Edit::None) && self.ime && !self.gesture() {
                if let Some(id) = self.mind.primary.clone() { self.edit_node(&id); }
            }
            return false;
        }
        if composing(field) { return false; }
        if self.ask.is_some() {
            match key {
                VK_ESCAPE => self.answer(None),
                VK_RETURN if !repeat => {
                    let last = self.dialog.as_ref().map_or(0, |d| d.2.len() - 1);
                    let focused = self.focus.and_then(|i| match self.chrome.widgets[i].action { Action::Answer(n) => Some(n), _ => None });
                    self.answer(Some(focused.unwrap_or(last)));
                }
                VK_TAB | VK_LEFT | VK_RIGHT => {
                    self.update();
                    let all: Vec<usize> = (0..self.chrome.widgets.len()).filter(|&i| matches!(self.chrome.widgets[i].action, Action::Answer(_))).collect();
                    // The last button is the one Enter would press.
                    self.focus = self.focus.or(all.last().copied());
                    self.step_focus(&all, key == VK_LEFT || shift);
                }
                VK_F4 if alt => return false,
                _ => {}
            }
            return true;
        }
        if self.gesture() {
            if key == VK_ESCAPE { self.cancel_gesture(); }
            return key != VK_F4;
        }
        let letter = if (0x41..=0x5a).contains(&key.0) { key.0 as u8 as char } else { ' ' };
        if ctrl && !alt && letter == 'A' && (field != self.note || !matches!(self.edit, Edit::None)) { caret(field, true); return true; }
        if self.flow_mode { return self.flow_key(key, letter, ctrl, shift, alt); }
        if matches!(self.edit, Edit::Title) {
            match key {
                VK_RETURN => self.finish(false),
                VK_ESCAPE => self.finish(true),
                _ if ctrl && letter == 'S' => self.act(if shift { Action::SaveAs } else { Action::Save }),
                _ => return false,
            }
            return true;
        }
        if ctrl && !alt && letter == 'F' { self.open_search(); return true; }
        if field == self.find {
            match key {
                VK_ESCAPE => self.close_search(),
                VK_RETURN => self.search_now(if shift { -1 } else { 1 }),
                VK_TAB => self.focus_note(),
                _ => return false,
            }
            return true;
        }
        if key == VK_ESCAPE && self.searching && matches!(self.edit, Edit::None) && self.menu == Menu::None { self.close_search(); return true; }
        if self.menu != Menu::None && matches!(key, VK_DOWN | VK_UP | VK_HOME | VK_END) {
            self.update();
            let rows = self.chrome.menu_rows();
            match key { VK_HOME => self.focus = rows.first().copied(), VK_END => self.focus = rows.last().copied(), _ => return { self.step_focus(&rows, key == VK_UP); true } }
            self.redraw();
            return true;
        }
        let editing = matches!(self.edit, Edit::Node(_));
        if ctrl && !alt {
            let action = match letter {
                'S' => if shift { Action::SaveAs } else { Action::Save },
                'O' => Action::Open, 'N' => Action::New, 'B' => Action::Bold, 'I' => Action::Italic, 'U' => Action::Underline,
                'Z' if !editing => if shift { Action::Redo } else { Action::Undo },
                'Y' if !editing => Action::Redo,
                'C' if !editing => Action::Copy, 'X' if !editing => Action::Cut, 'V' if !editing => Action::Paste,
                'A' => { self.mind.select_viewport(); self.menu = Menu::None; self.changed(); return true; }
                _ => match key {
                    VK_OEM_PLUS | VK_ADD => { self.zoom_mind(1); return true; }
                    VK_OEM_MINUS | VK_SUBTRACT => { self.zoom_mind(-1); return true; }
                    VK_0 | VK_NUMPAD0 => { self.zoom_mind(0); return true; }
                    _ => return false,
                },
            };
            if !repeat || matches!(action, Action::Undo | Action::Redo) { self.act(action); }
            return true;
        }
        if alt || ctrl { return false; }
        match key {
            VK_ESCAPE => {
                if editing { self.finish(false); } else if self.menu != Menu::None { self.menu = Menu::None } else if self.mind.selection.len() > 1 { let id = self.mind.primary.clone(); self.mind.select(id, vec![]); }
                self.changed();
            }
            VK_RETURN if self.menu != Menu::None && self.focus.is_some() => { let a = self.chrome.widgets[self.focus.unwrap()].action; self.act(a); }
            VK_TAB if self.mind.primary.is_some() => self.act(Action::Child),
            VK_RETURN if editing => { if shift { return false; } if !repeat { self.finish(false); } }
            VK_RETURN if !shift => { if !repeat && self.mind.primary.is_some() { self.act(Action::Sibling); } }
            _ if editing => return false,
            VK_SPACE => { if self.mind.primary.is_none() { self.space = true; } else if !repeat { self.act(Action::Fold); } }
            VK_HOME => self.act(Action::Center),
            VK_DELETE | VK_BACK if self.mind.primary.is_some() => self.act(Action::Delete),
            VK_F2 => self.act(Action::Edit),
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => { if self.mind.primary.is_some() { self.mind.arrow(key, shift); self.changed(); } }
            _ => return false,
        }
        true
    }
    fn zoom_mind(&mut self, step: i32) { self.mind.zoom_step(step); self.place_edit(); self.refresh(); }
    fn step_focus(&mut self, all: &[usize], back: bool) {
        if all.is_empty() { return; }
        let n = all.len();
        let at = self.focus.and_then(|f| all.iter().position(|&i| i == f));
        self.focus = Some(all[match (at, back) { (None, false) => 0, (None, true) => n - 1, (Some(i), false) => (i + 1) % n, (Some(i), true) => (i + n - 1) % n }]);
        self.redraw();
    }

    fn flow_key(&mut self, key: VIRTUAL_KEY, letter: char, ctrl: bool, shift: bool, alt: bool) -> bool {
        if matches!(self.edit, Edit::Flow(_)) {
            if key == VK_ESCAPE || key == VK_RETURN && !shift { self.finish(key == VK_ESCAPE); return true; }
            return false;
        }
        let step = if shift { 10.0 } else { 1.0 };
        match key {
            _ if ctrl && !alt => match (letter, key) {
                ('Z', _) if shift => self.flow.redo(),
                ('Z', _) => self.flow.undo(),
                ('Y', _) => self.flow.redo(),
                ('A', _) => self.flow.select_all(),
                ('S', _) => self.save_flow(),
                (_, VK_OEM_PLUS | VK_ADD) => return { self.act(Action::FlowZoomIn); true },
                (_, VK_OEM_MINUS | VK_SUBTRACT) => return { self.act(Action::FlowZoomOut); true },
                (_, VK_0 | VK_NUMPAD0) => { let (c, z) = (self.flow_size(), self.flow.view().z); self.flow.zoom(1.0 / z, [c[0] / 2.0, c[1] / 2.0]) }
                _ => return false,
            },
            _ if alt && !ctrl => {
                let Some(i) = "AHDWVS".find(letter) else { return false };
                return { self.act(Action::Arrange(if shift && letter == 'H' { 6 } else if shift && letter == 'V' { 7 } else { i })); true };
            }
            _ if ctrl => return false,
            VK_LEFT => self.flow.nudge([-step, 0.0]),
            VK_RIGHT => self.flow.nudge([step, 0.0]),
            VK_UP => self.flow.nudge([0.0, -step]),
            VK_DOWN => self.flow.nudge([0.0, step]),
            VK_DELETE | VK_BACK => self.flow.delete(),
            VK_F2 => { if let Some(id) = self.flow.f2().map(str::to_owned) { self.edit_flow(id); } }
            VK_ESCAPE => self.flow.escape(),
            VK_SPACE => self.space = true,
            _ => { let Some(i) = "VHORD".find(letter) else { return false }; return { self.act(Action::Tool(i)); true }; }
        }
        self.flow_changed();
        true
    }

    // ---- Pointer ----

    fn gesture(&self) -> bool { self.captured && self.pressed.is_none() }
    fn capture(&mut self) { self.captured = true; unsafe { SetCapture(self.hwnd); } }
    fn release(&mut self) { if std::mem::take(&mut self.captured) { unsafe { let _ = ReleaseCapture(); } } }
    fn cancel_gesture(&mut self) {
        self.pressed = None;
        if !self.captured { return; }
        self.release();
        self.hint = None;
        if self.flow_mode { self.flow.pointer_cancel(); self.flow_changed(); } else { self.mind.cancel(); self.changed(); }
    }
    fn at(&self) -> (f64, f64) { (self.pointer.0 as f64, (self.pointer.1 - if self.flow_mode { FLOW_TOP } else { TOP }) as f64) }
    fn mind_pointer(&self, button: mind::Button) -> mind::Pointer { mind::Pointer { at: self.at(), button, ctrl: down(VK_CONTROL), space: self.space } }
    fn flow_pointer(&self, button: u8) -> flow::Pointer {
        let (x, y) = self.at();
        flow::Pointer { pos: [x, y], button, shift: down(VK_SHIFT), ctrl: down(VK_CONTROL), alt: down(VK_MENU), space: self.space, ms: unsafe { GetMessageTime() } as u32 as u64 }
    }

    fn press(&mut self, button: mind::Button) {
        use mind::Button::*;
        if self.captured { return; }
        self.update();
        let (x, y) = self.pointer;
        self.tip = false;
        if let Some(i) = self.chrome.hit(x, y) {
            let w = &self.chrome.widgets[i];
            if w.action == Action::Title { if button == Double { self.edit_title(); } else { self.finish(false); self.menu = Menu::None; self.changed(); } return; }
            if matches!(button, Left | Double) && w.enabled && w.action != Action::None { self.pressed = Some(i); self.capture(); self.redraw(); }
            return;
        }
        if self.ask.is_some() { return; }
        let over_menu = self.menu != Menu::None && self.chrome.covers(x, y) && y >= TOP && !self.chrome.widgets.is_empty() && self.over_menu(x, y);
        if over_menu { return; }
        self.finish(false);
        self.menu = Menu::None;
        self.focus = None;
        self.focus_note();
        if self.chrome.covers(x, y) { self.changed(); return; }
        if self.flow_mode {
            let b = match button { Left | Double => 0, Middle => 1, Right => return };
            self.capture();
            self.flow.pointer_down(self.flow_pointer(b));
            if !self.flow.active() { self.release(); }
            self.flow_changed();
            return;
        }
        let button = if button == Double && !matches!(self.mind.hit(self.at()), Some((_, false))) { Left } else { button };
        if matches!(button, Left | Middle) { self.capture(); }
        let r = self.mind.pointer_down(self.mind_pointer(button));
        self.changed();
        self.respond(r);
    }
    /// Whether a point is on the open menu but on none of its rows.
    fn over_menu(&self, x: f32, y: f32) -> bool {
        let closed = Chrome::build(&self.gfx, &State { menu: Menu::None, width: self.size.0, height: self.size.1, selected: self.state.selected, done: self.state.done, search: self.state.search, ..State::default() });
        !closed.covers(x, y)
    }

    fn moved(&mut self) {
        self.update();
        let (x, y) = self.pointer;
        let hover = self.chrome.hit(x, y);
        if hover != self.hover {
            self.hover = hover;
            self.tip = false;
            unsafe { if hover.is_some_and(|i| !self.chrome.widgets[i].tip.is_empty()) { SetTimer(Some(self.hwnd), TIP, 500, None); } else { let _ = KillTimer(Some(self.hwnd), TIP); } }
            self.redraw();
        }
        if self.pressed.is_some() { return; }
        let free = self.captured || !self.chrome.covers(x, y);
        if self.flow_mode {
            if free { if self.flow.pointer_move(self.flow_pointer(0)) { self.redraw(); } } else if self.flow.hovered().is_some() { self.flow.clear_hover(); self.redraw(); }
            return;
        }
        if free && matches!(self.edit, Edit::None | Edit::Node(_)) {
            let r = self.mind.pointer_move(self.mind_pointer(mind::Button::Left));
            self.respond(r);
        } else if self.mind.hovered.take().is_some() { self.redraw(); }
        let hot = if free && !self.captured { self.mind.hit(self.at()).filter(|h| h.1).map(|h| h.0.to_owned()) } else { None };
        if hot != self.hot_tool { self.hot_tool = hot; self.redraw(); }
    }

    fn lift(&mut self, button: u8) {
        if let Some(i) = self.pressed.take() {
            self.release();
            self.update();
            self.redraw();
            if self.chrome.hit(self.pointer.0, self.pointer.1) == Some(i) { let a = self.chrome.widgets[i].action; self.act(a); }
            return;
        }
        if !self.captured { return; }
        self.release();
        if self.flow_mode {
            let (p, size) = (self.flow_pointer(button), self.flow_size());
            let edit = self.flow.pointer_up(p, size);
            self.flow_changed();
            if let Some(id) = edit { self.edit_flow(id); }
        } else {
            let r = self.mind.pointer_up(self.mind_pointer(if button == 1 { mind::Button::Middle } else { mind::Button::Left }));
            self.changed();
            self.respond(r);
        }
    }

    fn wheel(&mut self, delta: i32, across: bool) {
        self.update();
        let (x, y) = self.pointer;
        if self.ask.is_some() || self.chrome.covers(x, y) { return; }
        let turn = delta as f64 / 1.2;
        let ctrl = down(VK_CONTROL);
        let by = if across { (turn, 0.0) } else if down(VK_SHIFT) && !ctrl { (-turn, 0.0) } else { (0.0, -turn) };
        if self.flow_mode {
            if !matches!(self.edit, Edit::None) { return; }
            let (a, b) = self.at();
            self.flow.wheel([a, b], [by.0, by.1], ctrl);
        } else { let at = self.at(); self.mind.wheel(at, by, ctrl); self.place_edit(); }
        if ctrl { self.refresh(); } else { self.redraw(); }
    }

    fn cursor(&self) -> PCWSTR {
        if self.pressed.is_some() || self.hover.is_some() {
            let w = self.hover.map(|i| &self.chrome.widgets[i]);
            return match w { Some(w) if w.action == Action::Title => IDC_IBEAM, Some(w) if w.enabled && w.action != Action::None => IDC_HAND, _ => IDC_ARROW };
        }
        if self.ask.is_some() || !self.captured && self.chrome.covers(self.pointer.0, self.pointer.1) { return IDC_ARROW; }
        if self.flow_mode {
            return if self.space || self.flow.tool() == flow::Tool::Pan { IDC_SIZEALL } else if self.flow.hovered_port().is_some() || self.flow.tool() != flow::Tool::Select { IDC_CROSS } else if self.flow.hovered().is_some() { IDC_HAND } else { IDC_ARROW };
        }
        if self.captured || self.space { IDC_SIZEALL } else if self.mind.hovered.is_some() { IDC_HAND } else { IDC_ARROW }
    }

    // ---- Window ----

    fn rescaled(&mut self) {
        unsafe {
            self.scale = GetDpiForWindow(self.hwnd) as f32 / 96.0;
            let (font, _) = self.make_font(130.0, 400, false);
            SendMessageW(self.find, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            let _ = DeleteObject(std::mem::replace(&mut self.ui_font, font).into());
        }
        self.surface = None;
        self.icon = None;
    }
    fn resized(&mut self) {
        let mut r = RECT::default();
        unsafe { let _ = GetClientRect(self.hwnd, &mut r); }
        if r.right == 0 || r.bottom == 0 { return; }
        let size = (r.right as f32 / self.scale, r.bottom as f32 / self.scale);
        if size != self.size { self.size = size; self.menu = Menu::None; self.mind.resize((size.0 as f64, ((size.1 - TOP) as f64).max(1.0))); }
        self.stale = true;
        self.update();
        self.place_edit();
        self.redraw();
    }

    fn paint(&mut self, dc: HDC) -> windows::core::Result<()> {
        self.update();
        let mut all = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut all)?; }
        if all.right == 0 || all.bottom == 0 { return Ok(()); }
        if self.surface.as_ref().is_none_or(|s| (s.width, s.height) != (all.right, all.bottom)) {
            self.surface = None;
            self.icon = None;
            self.surface = Some(self.gfx.surface(all.right, all.bottom, 96.0 * self.scale)?);
        }
        let Some(target) = self.surface.as_ref().map(|s| s.target.clone()) else { return Ok(()) };
        if self.icon.is_none() {
            let px = (28.0 * self.scale).round() as i32;
            let handle = icon(unsafe { GetModuleHandleW(None)? }.into(), px);
            self.icon = gfx::bitmap(&target, handle).ok();
            unsafe { let _ = DestroyIcon(handle); }
        }
        let (w, h) = self.size;
        let gfx = self.gfx.clone();
        let p = gfx.painter(&target)?;
        unsafe { target.BeginDraw(); }
        {
            p.clear(0xffff_ffff);
            if self.flow_mode {
                let id = if let Edit::Flow(id) = &self.edit { Some(id.as_str()) } else { None };
                view::flow(&p, &self.flow, Rect::new(0.0, FLOW_TOP, w, h - FLOW_TOP), id);
                if let Some(r) = self.flow_field() { p.fill(r, 5.0, 0xffff_ffff); p.border(r, 5.0, 1.0, FLOW, gfx::Stroke::Solid); }
            } else {
                let id = if let Edit::Node(at) = &self.edit { Some(at.id.as_str()) } else { None };
                view::mind(&p, &self.mind, Rect::new(0.0, TOP, w, h - TOP), id, self.hot_tool.as_deref(), self.hint.as_deref().map(|t| (t, self.pointer.0, self.pointer.1)));
            }
            self.chrome.paint(&p, &self.state, self.hover, self.pressed.is_some() && self.pressed == self.hover, self.focus);
            if matches!(self.edit, Edit::Title) { let r = self.chrome.title; p.fill(r, 6.0, 0xffff_ffff); p.border(r, 6.0, 1.5, BLUE, gfx::Stroke::Solid); }
            if let Some(b) = &self.icon { p.image(b, Rect::new(if w <= 740.0 { 14.0 } else { 25.0 }, 18.0, 28.0, 28.0), if self.ask.is_none() { 1.0 } else { 0.8 }); }
            if let Some(i) = self.hover.filter(|_| self.tip && self.pressed.is_none()) {
                let (r, tip, font) = (self.chrome.widgets[i].rect, self.chrome.widgets[i].tip, Font::new(120, 400));
                let tw = self.gfx.width(tip, font).ceil() + 18.0;
                let y = if r.y > h / 2.0 { r.y - 34.0 } else { r.y + r.h + 8.0 };
                let b = Rect::new((r.x + r.w / 2.0 - tw / 2.0).clamp(6.0, (w - tw - 6.0).max(6.0)).round(), y, tw, 26.0);
                p.fill(b, 6.0, 0xf230_3845);
                p.text(tip, b.x + tw / 2.0, y + 13.0, font, gfx::Align::Center, 0xffff_ffff);
            }
        }
        let ended = unsafe { target.EndDraw(None, None) };
        if ended.is_err() { self.surface = None; self.icon = None; }
        ended?;
        self.surface.as_ref().map_or(Ok(()), |s| s.show(dc))
    }

    fn message(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        use mind::Button::*;
        let point = |a: &Self| ((l.0 as i16) as f32 / a.scale, ((l.0 >> 16) as i16) as f32 / a.scale);
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = unsafe { BeginPaint(self.hwnd, &mut ps) };
                let done = self.paint(dc);
                unsafe { let _ = EndPaint(self.hwnd, &ps); }
                if let Err(e) = done { files::log(&format!("paint: {e:?}")); }
            }
            WM_PRINTCLIENT => if let Err(e) = self.paint(HDC(w.0 as *mut _)) { files::log(&format!("print: {e:?}")); },
            WM_ERASEBKGND => return Some(LRESULT(1)),
            // A minimized window needs no picture.
            WM_SIZE => if w.0 == SIZE_MINIMIZED as usize { self.surface = None; self.icon = None; } else { self.resized() },
            WM_DPICHANGED => {
                let r = unsafe { *(l.0 as *const RECT) };
                self.rescaled();
                unsafe { let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); }
                self.resized();
            }
            WM_GETMINMAXINFO => {
                let info = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = POINT { x: (656.0 * self.scale) as i32, y: (519.0 * self.scale) as i32 };
            }
            WM_SETFOCUS => self.take_focus(),
            WM_ACTIVATE if w.0 & 0xffff == 0 => { self.cancel_gesture(); self.space = false; self.save_flow(); return None; }
            WM_CAPTURECHANGED => { if self.captured { self.captured = false; if self.pressed.take().is_none() { self.captured = true; self.cancel_gesture(); } self.redraw(); } }
            WM_MOUSEMOVE => {
                let at = point(self);
                if at == self.pointer { return Some(LRESULT(0)); }
                self.pointer = at;
                if !std::mem::replace(&mut self.tracking, true) {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    unsafe { let _ = TrackMouseEvent(&mut t); }
                }
                self.moved();
            }
            WM_MOUSELEAVE if self.captured => self.tracking = false,
            WM_MOUSELEAVE => { self.tracking = false; self.pointer = (-1.0, -1.0); self.moved(); }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => {
                self.pointer = point(self);
                self.press(match msg { WM_LBUTTONDOWN => Left, WM_LBUTTONDBLCLK => Double, WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => Middle, _ => Right });
            }
            WM_LBUTTONUP => { self.pointer = point(self); self.lift(0); }
            WM_MBUTTONUP => { self.pointer = point(self); self.lift(1); }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let mut p = POINT { x: (l.0 as i16) as i32, y: ((l.0 >> 16) as i16) as i32 };
                unsafe { let _ = ScreenToClient(self.hwnd, &mut p); }
                self.pointer = (p.x as f32 / self.scale, p.y as f32 / self.scale);
                self.wheel((w.0 >> 16) as i16 as i32, msg == WM_MOUSEHWHEEL);
            }
            WM_SETCURSOR => {
                if l.0 & 0xffff != HTCLIENT as isize || w.0 != self.hwnd.0 as usize { return None; }
                unsafe { SetCursor(LoadCursorW(None, self.cursor()).ok()); }
                return Some(LRESULT(1));
            }
            WM_CTLCOLOREDIT => unsafe {
                let dc = HDC(w.0 as *mut _);
                SetTextColor(dc, COLORREF(0x3b_3330));
                SetBkColor(dc, COLORREF(0xff_ffff));
                return Some(LRESULT(GetStockObject(WHITE_BRUSH).0 as isize));
            },
            WM_COMMAND => {
                let (field, code) = (HWND(l.0 as *mut _), (w.0 >> 16) as u32);
                if code == EN_CHANGE && field == self.note { self.place_edit(); self.redraw(); if matches!(self.edit, Edit::Node(_)) { unsafe { SetTimer(Some(self.hwnd), CHECKPOINT, 800, None); } } }
                if code == EN_CHANGE && field == self.find && self.searching { unsafe { SetTimer(Some(self.hwnd), SEARCH, 180, None); } }
                if code == EN_KILLFOCUS && (field == self.note && matches!(self.edit, Edit::Node(_) | Edit::Flow(_)) || field == self.title && matches!(self.edit, Edit::Title)) { self.finish(false); }
            }
            WM_TIMER => {
                if w.0 == FLOW_SAVE { self.save_flow(); return Some(LRESULT(0)); }
                unsafe { let _ = KillTimer(Some(self.hwnd), w.0); }
                match w.0 {
                    TOAST => { self.toast = None; self.refresh(); }
                    TIP => { self.tip = self.hover.is_some(); self.redraw(); }
                    SEARCH => { self.mind.search(&text_of(self.find)); self.changed(); }
                    CHECKPOINT => { self.checkpoint(); }
                    _ => {}
                }
            }
            WM_CLOSE => if self.ask.is_none() { self.discard_then(Next::Close); },
            WM_QUERYENDSESSION => {
                self.finish(false);
                self.save_flow();
                if self.mind.dirty() && !self.checkpoint() || self.flow_dirty && !self.flow_locked { return Some(LRESULT(0)); }
                return Some(LRESULT(1));
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}
