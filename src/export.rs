//! The picture of a whole map.
use crate::formats::{colors, ink, CHECK_CIRCLE};
use crate::gfx::{fade, hex, Align, Color, Font, Gfx, Painter, Rect, Stroke};
use crate::layout::{bounds, layout_tree, path, shown_text, size, Placed, Style};
use crate::model::{Doc, Index, Layout, Node};
use std::collections::HashMap;

pub const MAX_SIDE: f64 = 16384.0;
pub const MAX_PIXELS: f64 = 48_000_000.0;

/// How far the picture must shrink to stay within the limits; 1 when it fits.
pub fn safe_scale(width: f64, height: f64) -> f64 {
    if width <= MAX_SIDE && height <= MAX_SIDE && width * height <= MAX_PIXELS { return 1.0; }
    1f64.min(MAX_SIDE / width).min(MAX_SIDE / height).min((MAX_PIXELS / (width * height)).sqrt()) * 0.99
}

/// The text of a node, centred in its box beside the mark of a finished one.
pub fn node_text(p: &Painter, n: &Node, at: &Placed, c: Color) {
    let root = at.parent.is_none();
    let font = Font::node(Style { root, bold: n.bold, italic: n.italic });
    let line = font.px() * 1.5;
    let x = at.x as f32 + if !n.done { 0.0 } else if root { 15.0 } else { 13.0 };
    let top = at.y as f32 - (at.lines.len() as f32 - 1.0) * line / 2.0;
    for (i, row) in at.lines.iter().enumerate() {
        p.styled(row, x, top + i as f32 * line, font, Align::Center, c, n.underline, n.done);
    }
    debug_assert!(!shown_text(n, root).is_empty());
}

pub fn png(gfx: &Gfx, doc: &Doc, scale: f64) -> Result<Vec<u8>, String> {
    let measure = |text: &str, style: Style| gfx.advances(text, style);
    let nodes = layout_tree(&doc.root, doc.layout, &mut |n, root| size(n, root, &measure));
    let (b, colors, index, down) = (bounds(&nodes), colors(doc), Index::new(&doc.root), doc.layout == Layout::Down);
    let (width, height) = (((b.right - b.left).ceil() * scale).ceil(), ((b.bottom - b.top).ceil() * scale).ceil());
    if width > MAX_SIDE || height > MAX_SIDE || width * height > MAX_PIXELS { return Err("图片尺寸过大，请选择较低导出比例。".into()); }
    let by_id: HashMap<&str, &Placed> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    gfx.png(width as u32, height as u32, &mut |p| {
        p.view((-b.left * scale) as f32, (-b.top * scale) as f32, scale as f32);
        for n in &nodes {
            if let Some(parent) = n.parent.as_deref().and_then(|id| by_id.get(id)) { p.path(&path(parent, n, down, doc.curve), 2.6, hex(&colors[&n.id]), Stroke::Solid); }
        }
        for at in &nodes {
            let (n, c, root) = (index.by_id[at.id.as_str()], hex(&colors[&at.id]), at.parent.is_none());
            let alpha = if n.done { 0.78 } else { 1.0 };
            let (r, radius) = (Rect::new(at.left() as f32, at.top() as f32, at.width as f32, at.height as f32), if root { 12.0 } else { 9.0 });
            p.fill(r, radius, fade(if root { c } else { 0xfff2_f4f7 }, alpha));
            p.border(r.grow(1.0), radius + 1.0, 2.0, fade(c, alpha * if root { 1.0 } else { 0.55 }), Stroke::Solid);
            let text = if root { hex(ink(&colors[&at.id])) } else { 0xff37_4151 };
            if n.done {
                let s = if root { 22.0 } else { 18.0 };
                p.icon(CHECK_CIRCLE, r.x + if root { 26.0 } else { 18.0 }, at.y as f32 - s / 2.0, s, fade(if root { text } else { 0xff39_8963 }, alpha));
            }
            node_text(p, n, at, fade(text, alpha));
            if n.collapsed && !n.children.is_empty() {
                let side = if !root { at.side } else if doc.layout == Layout::Left { -1.0 } else { 1.0 };
                let (x, y) = if down { (at.x, at.bottom() + 16.0) } else { (at.x + side * (at.width / 2.0 + 16.0), at.y) };
                let (x, y, c) = (x as f32, y as f32, fade(c, alpha));
                p.circle(x, y, 9.5, Some(0xffff_ffff), Some((c, 2.0)));
                p.line(x - 4.0, y, x + 4.0, y, 2.0, c);
                p.line(x, y - 4.0, x, y + 4.0, 2.0, c);
            }
        }
    }).map_err(|e| format!("图片渲染失败，请尝试 SVG 导出。（{}）", e.message()))
}