//! Canvas painting in logical pixels.
use crate::gfx::{
    fade, hex, mix,
    Align::Center,
    Color, Font, Painter, Rect,
    Stroke::{Dash, Solid},
};
use crate::{
    export, flow, formats,
    layout::{self, Placed, Seg},
    mind,
    model::{Layout, Node},
};
use std::{cell::RefCell, collections::HashMap};

const WHITE: Color = 0xffffffff;
const BLUE: Color = 0xff3268ff;
const INK: Color = 0xff39374a;
const ACCENT: Color = 0xff6256b6;
const BODY: Font = Font::new(140, 400);

fn visible(v: Rect, l: f64, t: f64, r: f64, b: f64) -> bool {
    r >= v.x as f64 && b >= v.y as f64 && l <= (v.x + v.w) as f64 && t <= (v.y + v.h) as f64
}

fn begin(p: &Painter, a: Rect, x: f32, y: f32, z: f32, chart: bool) -> Rect {
    p.view(0., 0., 1.);
    p.clip(a);
    let paper = if chart { 0xfffbfaf8 } else { WHITE };
    // The dots of the map move with it, those of the chart stay.
    let first = |pan: f32| if chart { 0. } else { pan.rem_euclid(24.).round() };
    let dot = |p: &Painter| {
        p.clear(paper);
        if chart {
            p.fill(Rect::new(11., 11., 2., 2.), 0., 0xffe0dcd8);
        } else {
            p.circle(12., 12., 0.65, Some(0xffdfe5ef), None);
        }
    };
    if p.tiles(a, 24., a.x + first(x), a.y + first(y), dot).is_err() {
        p.fill(a, 0., paper);
    }
    p.view(a.x + x, a.y + y, z);
    Rect::new(-x / z, -y / z, a.w / z, a.h / z)
}

fn marquee(p: &Painter, lo: [f64; 2], hi: [f64; 2], z: f32, c: Color) {
    let r = Rect::new(lo[0] as f32, lo[1] as f32, (hi[0] - lo[0]) as f32, (hi[1] - lo[1]) as f32);
    p.fill(r, 0., fade(c, 20. / 255.));
    p.border(r, 0., 1. / z, c, Solid);
}

fn expanded<'a>(n: &'a Node, f: &mut impl FnMut(&'a Node)) {
    f(n);
    if !n.collapsed {
        for child in &n.children {
            expanded(child, f);
        }
    }
}

fn button(p: &Painter, x: f32, y: f32, c: Color, hot: bool, plus: bool, count: usize, side: f32) {
    let label = if count > 0 { count.to_string() } else { String::new() };
    let extra = if count > 0 { 2. + label.len() as f32 * 5.8 } else { 0. };
    let x = x + side * extra / 2.;
    let r = Rect::new(x - 10.5 - extra / 2., y - 10.5, 21. + extra, 21.);
    p.fill(r.grow(4.), 14.5, WHITE);
    p.fill(r, 10.5, if hot { c } else { WHITE });
    p.border(r, 10.5, 2., c, Solid);
    let ink = if hot { WHITE } else { c };
    let x = x - extra / 2.;
    p.line(x - 3.67, y, x + 3.67, y, 1.83, ink);
    if plus {
        p.line(x, y - 3.67, x, y + 3.67, 1.83, ink);
    }
    if count > 0 {
        p.text(&label, x + 6.5 + extra / 2., y, Font::new(100, 600), Center, c);
    }
}

/// Paint the map, including projected branches and window-relative drag feedback.
pub fn mind(
    p: &Painter,
    m: &mind::Mind,
    area: Rect,
    editing: Option<&str>,
    hot_tool: Option<&str>,
    hint: Option<(&str, f32, f32)>,
) {
    let z = m.zoom as f32;
    let v = begin(p, area, m.pan.0 as f32, m.pan.1 as f32, z, false);
    let doc = &m.store.doc;
    let down = doc.layout == Layout::Down;
    let drag = m.drag.as_ref();
    let target = drag.and_then(|d| d.target.as_ref()).map(|t| t.0.as_str());
    let source = |id: &str| drag.is_some_and(|d| d.ids.contains(id));
    let staged = |id: &str| drag.and_then(|d| d.displaced.get(id)).or_else(|| m.placed(id));
    let color = |id: &str| m.colors.get(id).map(String::as_str).unwrap_or("#3268ff");
    let edge = |a: &Placed, b: &Placed, ghost: bool| {
        if !visible(
            v.grow(2.),
            a.left().min(b.left()),
            a.top().min(b.top()),
            a.right().max(b.right()),
            a.bottom().max(b.bottom()),
        ) {
            return;
        }
        let src = source(&b.id);
        let width = if !ghost && m.selected.contains(&b.id) { 3. } else { 2.6 };
        p.edge(
            &layout::path(a, b, down, doc.curve),
            width,
            fade(
                hex(color(&b.id)),
                if ghost {
                    0.7
                } else if src {
                    0.65
                } else {
                    1.
                },
            ),
            ghost || src,
        );
    };
    for b in &m.nodes {
        let Some(id) = b.parent.as_deref() else { continue };
        if source(&b.id) {
            if let Some(a) = m.placed(id) {
                edge(a, b, false);
            }
        } else if let Some(a) = staged(id) {
            edge(a, drag.and_then(|d| d.displaced.get(&b.id)).unwrap_or(b), false);
        }
    }
    let current = m.search.current.and_then(|i| m.search.matches.get(i));
    let paint = |n: &Node, b: &Placed, ghost: bool| {
        if !visible(v.grow(if ghost { 75. } else { 31. }), b.left(), b.top(), b.right(), b.bottom()) {
            return;
        }
        let id = Some(n.id.as_str());
        let root = b.parent.is_none();
        let edit = !ghost && editing == id;
        let selected = !ghost && m.selected.contains(&n.id);
        let hover = !ghost && m.hovered.as_deref() == id;
        let src = !ghost && source(&n.id);
        let drop = !ghost && target == id;
        let c = hex(color(&n.id));
        let alpha = if ghost {
            0.85
        } else if src {
            0.65
        } else if n.done {
            0.78
        } else {
            1.
        };
        let r = Rect::new(b.left() as f32, b.top() as f32, b.width as f32, b.height as f32);
        let rad = if root { 12. } else { 9. };
        let (border, ring, size) = if drop {
            (BLUE, 0x223268ff, 5.)
        } else if ghost {
            (0xffa9bfff, 0, 0.)
        } else if current == Some(&n.id) {
            (0xffdca825, 0x66f6c65b, 4.)
        } else if m.search.ids.contains(&n.id) {
            (0xffe8ba49, 0x55f6c65b, 3.)
        } else if edit {
            (BLUE, 0x123268ff, 4.)
        } else if selected && root {
            (BLUE, 0x183268ff, 4.)
        } else if selected {
            (BLUE, 0x153268ff, 3.)
        } else if root {
            (c, 0, 0.)
        } else if hover {
            (c, 0x083268ff, 3.)
        } else {
            (mix(c, 0xffdfe5ef, 0.5), 0, 0.)
        };
        if !src {
            if drop {
                p.border(r.grow(1.), rad + 1., 1., BLUE, Solid);
            } else if ghost {
                p.shadow(r, rad, 4., 6., 0x153268ff);
            } else if root && selected {
                p.shadow(r, rad, 5., 8., 0x1424416b);
            } else if root {
                p.shadow(r, rad, 5., 9., fade(c, 0.17 * alpha));
            } else if current == Some(&n.id) {
                p.shadow(r, rad, 3., 5., 0x22e8ba49);
            } else if selected {
                p.shadow(r, rad, 2., 3.5, 0x123268ff);
            } else {
                p.shadow(r, rad, 2., 1.5, 0x03293d5c);
            }
            if size > 0. {
                p.border(r.grow(size), rad + size, size, fade(ring, alpha), Solid);
            }
        }
        let bg = if edit {
            WHITE
        } else if ghost {
            0xffedf3ff
        } else if root {
            c
        } else {
            0xfff2f4f7
        };
        p.fill(r, rad, fade(bg, alpha));
        p.border(r, rad, 2., fade(border, alpha), if src || ghost { Dash } else { Solid });
        if edit {
            return;
        }
        let text = if root {
            hex(formats::ink(color(&n.id)))
        } else if n.text.is_empty() {
            0xffb6bdc8
        } else {
            0xff374151
        };
        if n.done {
            let s = if root { 22. } else { 18. };
            p.icon(
                formats::CHECK_CIRCLE,
                r.x + if root { 26. } else { 18. },
                b.y as f32 - s / 2.,
                s,
                fade(if root { text } else { 0xff398963 }, alpha),
            );
        }
        export::node_text(p, n, b, fade(text, alpha * if n.done || (root && n.text.is_empty()) { 0.7 } else { 1. }));
        let leaf = n.children.is_empty();
        let count = if ghost { drag.and_then(|d| d.counts.get(&n.id)).copied().unwrap_or(0) } else { 0 };
        if !src && (if ghost { count > 0 } else { !leaf || hover || selected || hot_tool == id }) {
            let (x, y) = m.control(b);
            button(
                p,
                x as f32,
                y as f32,
                c,
                !ghost && hot_tool == id,
                ghost || leaf || n.collapsed,
                count,
                if down { 0. } else { b.side as f32 },
            );
        }
    };
    let mut originals = HashMap::new();
    if let Some(d) = drag {
        for b in &d.ghosts {
            if visible(v.grow(75.), b.left(), b.top(), b.right(), b.bottom()) {
                originals.insert(b.id.as_str(), None);
            }
        }
    }
    expanded(&doc.root, &mut |n| {
        if let Some(b) = staged(&n.id) {
            paint(n, b, false);
        }
        if let Some(entry) = originals.get_mut(n.id.as_str()) {
            *entry = Some(n);
        }
    });
    if let Some(d) = drag {
        if target.is_some() {
            for b in &d.ghosts {
                if let Some(a) = b.parent.as_deref().and_then(staged) {
                    edge(a, b, true);
                }
            }
        }
        for b in &d.ghosts {
            if let Some(&Some(n)) = originals.get(b.id.as_str()) {
                if target.is_some() && n.done != d.done.contains(&b.id) {
                    let projected = Node {
                        id: n.id.clone(),
                        text: n.text.clone(),
                        bold: n.bold,
                        italic: n.italic,
                        underline: n.underline,
                        done: !n.done,
                        ..Node::default()
                    };
                    paint(&projected, b, true);
                } else {
                    paint(n, b, true);
                }
            }
        }
    }
    if let Some(b) = m.marquee {
        marquee(p, [b.left, b.top], [b.right, b.bottom], z, BLUE);
    }
    p.view(0., 0., 1.);
    if m.empty_tip {
        let (x, y) = (area.x + area.w / 2., area.y + area.h / 2. + 83.);
        p.text("从一个想法开始", x, y, BODY, Center, 0xff9aa5b6);
        p.text(
            "选中节点直接输入 · Tab 添加分支 · Enter 确认 / 同级",
            x,
            y + 27.,
            Font::new(110, 400),
            Center,
            0xffb0b9c7,
        );
    }
    if let Some((s, x, y)) = hint {
        let font = Font::new(110, 400);
        let s = p.gfx().fitted(s, font, 234.);
        let r = Rect::new(
            (x + 18.).min(area.x + area.w - 300.).max(8.),
            (y + 20.).min(area.y + area.h - 45.).max(8.),
            p.gfx().width(&s, font) + 26.,
            33.,
        );
        p.shadow(r, 8., 4., 8., 0x142c4f83);
        p.fill(r, 8., WHITE);
        p.border(r, 8., 1., 0xffd7e1ff, Solid);
        p.text(&s, r.x + r.w / 2., r.y + 16.5, font, Center, BLUE);
    }
    p.unclip();
}

thread_local! {
    static LABELS: RefCell<HashMap<u32,HashMap<String,crate::gfx::Wrapped>>> = RefCell::default();
}

fn label(p: &Painter, text: &str, r: Rect, c: Color) {
    if text.is_empty() || r.w <= 0. || r.h <= 0. {
        return;
    }
    let draw = |layout: &crate::gfx::Wrapped| {
        p.clip(r);
        p.wrapped(layout, r.x, r.y + (r.h - layout.1).max(0.) / 2., c);
        p.unclip();
    };
    LABELS.with_borrow_mut(|cache| {
        let key = r.w.to_bits();
        if let Some(layout) = cache.get(&key).and_then(|labels| labels.get(text)) {
            draw(layout);
            return;
        }
        if let Ok(layout) = p.gfx().wrap(text, BODY, r.w) {
            draw(&layout);
            if text.len() <= 4096 {
                if cache.values().map(HashMap::len).sum::<usize>() >= 128 {
                    cache.clear();
                }
                cache.entry(key).or_default().insert(text.into(), layout);
            }
        }
    });
}

fn connector(p: &Painter, v: Rect, q: flow::Curve, selected: bool, preview: bool) {
    let v = v.grow(9.);
    if q.iter().all(|a| a[0] < v.x as f64)
        || q.iter().all(|a| a[1] < v.y as f64)
        || q.iter().all(|a| a[0] > (v.x + v.w) as f64)
        || q.iter().all(|a| a[1] > (v.y + v.h) as f64)
    {
        return;
    }
    let [[a, b], [u, w], [s, t], [x, y]] = q;
    p.edge(
        &[Seg::Move(a, b), Seg::Cubic(u, w, s, t, x, y)],
        if selected { 3. } else { 1.8 },
        if selected || preview { ACCENT } else { INK },
        preview,
    );
    let [i, j] = if [s, t] == [x, y] { [u, w] } else { [s, t] };
    let (dy, dx) = (y - j).atan2(x - i).sin_cos();
    let (l, h) = (x - 7. * dx, y - 7. * dy);
    p.path(
        &[Seg::Move(l + 3. * dy, h - 3. * dx), Seg::Line(x, y), Seg::Line(l - 3. * dy, h + 3. * dx)],
        1.8,
        INK,
        Solid,
    );
}

fn guides(p: &Painter, e: &flow::Editor) {
    let (lines, gaps) = e.guides();
    let z = e.view().z as f32;
    let red = 0xffe5484d;
    let line = |x: f32, y: f32, u: f32, v: f32, c| {
        let snap = |a: f32, offset: f32| (a + offset).floor() + 0.5 - offset;
        let (tx, ty) = (e.view().x as f32, e.view().y as f32);
        if x == u {
            let x = snap(x, tx);
            p.line(x, y, x, v, 1., c);
        } else {
            let y = snap(y, ty);
            p.line(x, y, u, y, 1., c);
        }
    };
    for g in lines {
        let (a, l, h) = (g.at as f32 * z, g.from as f32 * z - 12., g.to as f32 * z + 12.);
        if g.axis == 0 {
            line(a, l, a, h, red);
        } else {
            line(l, a, h, a, red);
        }
    }
    for g in gaps {
        let c = if g.equal { red } else { 0xff9b95b3 };
        let (l, h, a) = (g.lo as f32 * z, g.hi as f32 * z, g.cross as f32 * z);
        let mid = (l + h) / 2.;
        let s = format!("{:.0}", (g.hi - g.lo).round());
        let w = s.len() as f32 * 6.4 + 10.;
        let (x, y) = if g.axis == 0 {
            line(l, a, h, a, c);
            for x in [l, h] {
                line(x, a - 4., x, a + 4., c);
            }
            (mid, a + 14.)
        } else {
            line(a, l, a, h, c);
            for y in [l, h] {
                line(a - 4., y, a + 4., y, c);
            }
            (a + 6. + w / 2., mid)
        };
        p.fill(Rect::new(x - w / 2., y - 8., w, 16.), 3., c);
        p.text(&s, x, y, Font::new(110, 400), Center, WHITE);
    }
}

/// Paint the flowchart and the active gesture.
pub fn flow(p: &Painter, e: &flow::Editor, area: Rect, editing: Option<&str>) {
    use flow::Kind::*;
    let view = e.view();
    let (tx, ty, z) = (view.x as f32, view.y as f32, view.z as f32);
    let v = begin(p, area, tx, ty, z, true);
    for edge in e.edges() {
        if let Some(q) = e.bezier(edge) {
            connector(p, v, q, e.selection().contains(&edge.id), false);
        }
    }
    if let Some(q) = e.preview() {
        connector(p, v, q, false, true);
    }
    let target = e.target();
    for n in e.nodes().iter().chain(e.draft()) {
        if !visible(v.grow(2. / z), n.x - n.w / 2., n.y - n.h / 2., n.x + n.w / 2., n.y + n.h / 2.) {
            continue;
        }
        let (x, y, w, h) = (n.x as f32, n.y as f32, n.w as f32, n.h as f32);
        let alpha = if e.draft().is_some_and(|d| std::ptr::eq(d, n)) { 0.55 } else { 1. };
        let active = e.selection().contains(&n.id) || target.is_some_and(|t| std::ptr::eq(t, n));
        let bg = match n.kind {
            Terminal => 0xffe6f2eb,
            Decision => 0xfffff0d8,
            Process => 0xfffffdf9,
        };
        let line = if active { (fade(ACCENT, alpha), 2.4 / z) } else { (fade(INK, alpha), 1.8 / z) };
        p.shape(n.kind.path(), 100., Rect::new(x - w / 2., y - h / 2., w, h), Some(fade(bg, alpha)), Some(line));
        if editing != Some(&n.id) {
            let (w, h) = if n.kind == Decision { (w * 0.57, h * 0.48) } else { (w * 0.8, h * 0.8) };
            label(p, &n.text, Rect::new(x - w / 2., y - h / 2., w, h), fade(INK, alpha));
        }
    }
    for (n, side, [x, y]) in e.ports() {
        let hot = e.hovered().is_some_and(|h| std::ptr::eq(h, n)) && e.hovered_port() == Some(side);
        p.circle(x as f32, y as f32, 4.75, Some(if hot { ACCENT } else { WHITE }), Some((ACCENT, 1.5)));
    }
    p.view(area.x + tx, area.y + ty, 1.);
    guides(p, e);
    p.view(area.x + tx, area.y + ty, z);
    if let Some(r) = e.marquee() {
        marquee(p, r.lo, r.hi, z, ACCENT);
    }
    p.view(0., 0., 1.);
    if e.nodes().is_empty() && e.draft().is_none() {
        p.text(
            "选择图形，在画布上单击或拖动",
            area.x + area.w / 2.,
            area.y + area.h * 0.48 + 22.,
            Font::new(130, 400),
            Center,
            0xff746f7c,
        );
    }
    p.unclip();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn culling() {
        let v = Rect::new(-10., 20., 100., 50.);
        assert!(visible(v, -100., 35., 100., 35.));
        assert!(visible(v, 90., 70., 105., 80.));
        assert!(!visible(v, -100., 21., -11., 30.));
        assert!(!visible(v, 30., 71., 40., 90.));
    }
    #[test]
    fn wrapping() -> windows::core::Result<()> {
        let g = crate::gfx::Gfx::new()?;
        let height = |s, w| g.wrap(s, BODY, w).map(|l| l.1);
        let one = height("中文", 100.)?;
        assert!(height("中文", 16.)? > one);
        assert!(height("hello\nworld", 100.)? > one);
        assert!(height("abcdefghijk", 20.)? > one);
        Ok(())
    }
}
