//! chrome <folder>: the bars and menus as pictures, to compare by eye.
use mindlite_core::{chrome::*, gfx::Gfx, model::{ColorMode, Layout}};
fn main() {
    let dir = std::env::args().nth(1).unwrap();
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    let gfx = Gfx::new().unwrap();
    let base = || State { width: 1280.0, height: 720.0, title: "我的灵感地图".into(), dirty: true, undo: true, zoom: 1.0, flow_zoom: 1.0, selected: true, bold: true, can_delete: true, can_fold: true, node_title: "发现灵感".into(),
        layout: Some(Layout::Auto), color_mode: Some(ColorMode::Branch), color: "#6F90CF".into(), ..State::default() };
    for (name, s) in [
        ("file", State { menu: Menu::File, search: None, ..base() }), ("palette", State { menu: Menu::Palette, color_mode: Some(ColorMode::Single), ..base() }),
        ("layout", State { menu: Menu::Layout, search: Some((1, 12, false)), ..base() }), ("context", State { menu: Menu::Context(500, 200), toast: Some("已粘贴 3 个节点".into()), ..base() }),
        ("small", State { width: 700.0, height: 520.0, ..base() }), ("flow", State { flow: true, flow_selected: 2, ..base() }),
        ("dialog", State { dialog: Some(Dialog { title: "保存当前导图？".into(), message: "当前导图有未保存的修改。".into(), buttons: vec!["取消", "不保存", "保存"] }), ..base() }),
    ] {
        let c = Chrome::build(&gfx, &s);
        std::fs::write(format!("{dir}/ui-{name}.png"), gfx.png(s.width as u32, s.height as u32, &mut |p| c.paint(p, &s, Some(2), false, None)).unwrap()).unwrap();
    }
}