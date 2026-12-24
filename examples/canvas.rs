//! canvas <folder> writes the canvas gallery without opening a window.
use mindlite_core::{
    flow::{self, Editor},
    gfx::{Gfx, Painter, Rect},
    mind::{self, Mind},
    model::{ColorMode, Doc, Layout, Node},
    view,
};
use std::{fs, path::PathBuf, rc::Rc};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(std::env::args_os().nth(1).ok_or("canvas <folder>")?);
    fs::create_dir_all(&folder)?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let gfx = Rc::new(Gfx::new()?);
    let save = |name: &str, draw: &mut dyn FnMut(&Painter)| -> Result<(), Box<dyn std::error::Error>> {
        let bytes = gfx.png(1240, 820, &mut |p| {
            p.clear(0xffffffff);
            draw(p);
        })?;
        Ok(fs::write(folder.join(format!("{name}.png")), bytes)?)
    };
    let map = |doc| {
        let g = gfx.clone();
        Mind::new(doc, (1240., 756.), Box::new(move |s, f| g.advances(s, f)))
    };
    let shot = |name, m: &Mind, edit: Option<&str>, hint: Option<(&str, f32, f32)>| {
        save(name, &mut |p| view::mind(p, m, Rect::new(0., 64., 1240., 756.), edit, m.hovered.as_deref(), hint))
    };
    shot("empty", &map(Doc::blank()), None, None)?;
    let mut doc = Doc::blank();
    doc.layout = Layout::Both;
    doc.color_mode = ColorMode::Branch;
    doc.curve = false;
    doc.root.text = "产品计划".into();
    for (i, (s, child)) in
        [("调研", "用户访谈"), ("设计", "设计评审"), ("开发", ""), ("发布", "上线计划"), ("反馈", "整理反馈")]
            .into_iter()
            .enumerate()
    {
        let mut n = Node::new(s);
        n.id = format!("n{i}");
        n.children.push(Node {
            id: format!("c{i}"),
            done: i == 0,
            italic: i == 1,
            underline: i == 1,
            ..Node::new(child)
        });
        n.bold = i == 2;
        n.collapsed = i == 4;
        doc.root.children.push(n);
    }
    let mut m = map(doc);
    m.select(Some("n1".into()), vec!["n1".into(), "c2".into()]);
    m.hovered = Some("c0".into());
    shot("mind", &m, Some("c3"), None)?;
    m.set_layout(Layout::Down);
    m.set_curve(true);
    m.fit();
    shot("down", &m, Some("c3"), None)?;
    m.set_layout(Layout::Both);
    m.home();
    m.hovered = None;
    m.select(Some("n1".into()), vec!["n1".into()]);
    let at = |id: &str| {
        let b = m.placed(id).expect("gallery node");
        mind::Pointer {
            at: (m.pan.0 + b.x * m.zoom, m.pan.1 + b.y * m.zoom),
            button: mind::Button::Left,
            ctrl: false,
            space: false,
        }
    };
    let (a, b) = (at("n1"), at("n3"));
    m.pointer_down(a);
    let r = m.pointer_move(b);
    assert!(m.drag.as_ref().is_some_and(|d| d.target.is_some()));
    shot("drag", &m, None, r.hint.as_deref().map(|s| (s, b.at.0 as f32, b.at.1 as f32 + 64.)))?;
    m.cancel();
    m.pointer_down(mind::Pointer { at: (160., 240.), ctrl: true, ..a });
    m.pointer_move(mind::Pointer { at: (490., 460.), ctrl: true, ..a });
    assert!(m.marquee.is_some());
    shot("mind-marquee", &m, None, None)?;
    m.cancel();
    m.search("设计");
    m.go(1);
    m.center();
    shot("search", &m, None, None)?;
    m.search("");
    m.home();
    for (name, z) in [("half", 0.5), ("double", 2.)] {
        m.set_zoom(z, None);
        shot(name, &m, None, None)?;
    }
    let chart = |name, e: &Editor| save(name, &mut |p| view::flow(p, e, Rect::new(0., 62., 1240., 758.), None));
    chart("flow-empty", &Editor::default())?;
    let mut e = Editor::from_json(
        r#"{"nodes":[
        {"id":"a","kind":"terminal","text":"开始","x":300,"y":300,"w":160,"h":76},
        {"id":"b","kind":"process","text":"整理需求并准备评审材料","x":560,"y":300,"w":160,"h":76},
        {"id":"c","kind":"decision","text":"通过评审？","x":940,"y":400,"w":160,"h":116}],
        "edges":[{"id":"ab","from":"a","out":"right","to":"b","in":"left"},
        {"id":"bc","from":"b","out":"right","to":"c","in":"left"}]}"#,
    );
    let pt = |x, y| flow::Pointer { pos: [x, y], ..Default::default() };
    let click = |e: &mut Editor, a| {
        e.pointer_down(a);
        e.pointer_up(a, [1240., 758.]);
    };
    click(&mut e, pt(430., 300.));
    assert!(e.selection().contains("ab"));
    chart("edge", &e)?;
    click(&mut e, pt(560., 300.));
    e.pointer_move(pt(560., 336.));
    chart("flow", &e)?;
    e.pointer_down(pt(560., 336.));
    e.pointer_move(pt(300., 300.));
    assert!(e.preview().is_some() && e.target().is_some());
    chart("connection", &e)?;
    e.pointer_cancel();
    e.pointer_down(pt(940., 400.));
    e.pointer_move(pt(823., 302.));
    assert!(!e.guides().0.is_empty() && e.guides().1.iter().any(|g| g.equal));
    chart("guides", &e)?;
    e.pointer_cancel();
    e.pointer_down(pt(180., 180.));
    e.pointer_move(pt(720., 460.));
    chart("marquee", &e)?;
    e.pointer_cancel();
    e.set_tool(flow::Tool::Draw(flow::Kind::Process));
    e.pointer_down(pt(460., 490.));
    e.pointer_move(pt(660., 580.));
    chart("draft", &e)?;
    Ok(())
}
