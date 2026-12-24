use crate::model::{Doc, Layout, Node};
use std::collections::{HashMap, HashSet};

pub const SIBLING_GAP: f64 = 20.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Style { pub root: bool, pub bold: bool, pub italic: bool }

/// The advance of every character of a line, in units of the canvas at 100 %.
pub type Measure<'a> = &'a dyn Fn(&str, Style) -> Vec<f64>;

#[derive(Clone, PartialEq, Debug)]
pub struct Size { pub width: f64, pub height: f64, pub lines: Vec<String> }

#[derive(Clone, PartialEq, Debug)]
pub struct Placed {
    pub id: String,
    pub parent: Option<String>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub branch: i32,
    pub side: f64,
    pub lines: Vec<String>,
}
impl Placed {
    pub fn left(&self) -> f64 { self.x - self.width / 2.0 }
    pub fn right(&self) -> f64 { self.x + self.width / 2.0 }
    pub fn top(&self) -> f64 { self.y - self.height / 2.0 }
    pub fn bottom(&self) -> f64 { self.y + self.height / 2.0 }
    pub fn moved(&self, dx: f64, dy: f64) -> Self { Self { x: self.x + dx, y: self.y + dy, ..self.clone() } }
}

pub fn shown_text(n: &Node, root: bool) -> &str {
    if !n.text.is_empty() { &n.text } else if root { "中心主题" } else { "输入文字" }
}

pub fn size(n: &Node, root: bool, measure: Measure) -> Size {
    let font = if root { 19.0 } else { 14.0 };
    let max = if root { 260.0 } else { 230.0 };
    let pad = if root { 52.0 } else { 36.0 } + if !n.done { 0.0 } else if root { 30.0 } else { 26.0 };
    let style = Style { root, bold: n.bold, italic: n.italic };
    let (mut lines, mut widest) = (vec![], if root { 132.0f64 } else { 76.0 });
    for line in shown_text(n, root).split('\n') {
        let (mut row, mut width) = (String::new(), 0.0);
        for (c, advance) in line.chars().zip(measure(line, style)) {
            if width + advance > max - pad && !row.is_empty() {
                widest = widest.max(width + pad);
                lines.push(std::mem::take(&mut row));
                width = 0.0;
            }
            row.push(c);
            width += advance;
        }
        widest = widest.max(width + pad);
        lines.push(row);
    }
    let height = (lines.len() as f64 * font * 1.5 + if root { 34.0 } else { 24.0 }).ceil().max(if root { 59.0 } else { 42.0 });
    Size { width: widest.min(max).ceil(), height, lines }
}

struct Placer<'a> {
    sizes: HashMap<&'a str, Size>,
    spans: HashMap<&'a str, f64>,
    down: bool,
    gap: f64,
    nodes: Vec<Placed>,
}
impl<'a> Placer<'a> {
    fn prepare(&mut self, n: &'a Node, root: bool, measure: &mut dyn FnMut(&Node, bool) -> Size) {
        let s = measure(n, root);
        let mut kids = 0.0;
        if !n.collapsed {
            for c in &n.children { self.prepare(c, false, measure); kids += self.spans[c.id.as_str()]; }
            kids += n.children.len().saturating_sub(1) as f64 * self.gap;
        }
        self.spans.insert(&n.id, if self.down { s.width } else { s.height }.max(kids));
        self.sizes.insert(&n.id, s);
    }
    fn put(&mut self, n: &'a Node, x: f64, y: f64, parent: Option<&str>, branch: i32, side: f64) {
        let s = &self.sizes[n.id.as_str()];
        self.nodes.push(Placed { id: n.id.clone(), parent: parent.map(Into::into), x, y, width: s.width, height: s.height, branch, side, lines: s.lines.clone() });
    }
    fn place(&mut self, n: &'a Node, x: f64, y: f64, parent: &str, branch: i32, side: f64) {
        self.put(n, x, y, Some(parent), branch, side);
        if n.collapsed || n.children.is_empty() { return; }
        let (width, height) = { let s = &self.sizes[n.id.as_str()]; (s.width, s.height) };
        let total: f64 = n.children.iter().map(|c| self.spans[c.id.as_str()]).sum();
        let mut cursor = -(total + (n.children.len() - 1) as f64 * self.gap) / 2.0;
        for c in &n.children {
            let (cw, ch) = { let s = &self.sizes[c.id.as_str()]; (s.width, s.height) };
            let span = self.spans[c.id.as_str()];
            let (cx, cy) = if self.down { (x + cursor + span / 2.0, y + height / 2.0 + 74.0 + ch / 2.0) }
                else { (x + side * (width / 2.0 + 78.0 + cw / 2.0), y + cursor + span / 2.0) };
            self.place(c, cx, cy, &n.id, branch, side);
            cursor += span + self.gap;
        }
    }
}

/// Places every visible node around the root at 0,0. Each node but the first has an edge from its parent.
pub fn layout_tree(root: &Node, mode: Layout, size: &mut dyn FnMut(&Node, bool) -> Size) -> Vec<Placed> {
    let down = mode == Layout::Down;
    let mut p = Placer { sizes: HashMap::new(), spans: HashMap::new(), down, gap: if down { 32.0 } else { SIBLING_GAP }, nodes: vec![] };
    p.prepare(root, true, size);
    p.put(root, 0.0, 0.0, None, -1, 1.0);
    if root.collapsed { return p.nodes; }
    let (rw, rh) = { let s = &p.sizes[root.id.as_str()]; (s.width, s.height) };
    let (mut left, mut right, mut left_weight, mut right_weight) = (vec![], vec![], 0.0, 0.0);
    for (i, n) in root.children.iter().enumerate() {
        let to_left = match mode {
            Layout::Left => true,
            Layout::Right | Layout::Down => false,
            _ if n.side != 0 => n.side < 0,
            Layout::Both => i % 2 == 1,
            Layout::Auto => right_weight > left_weight,
        };
        let span = p.spans[n.id.as_str()];
        if to_left { left.push((n, i)); left_weight += span } else { right.push((n, i)); right_weight += span }
    }
    for (items, side) in [(left, -1.0), (right, 1.0)] {
        let total: f64 = items.iter().map(|(n, _)| p.spans[n.id.as_str()]).sum();
        let mut cursor = -(total + items.len().saturating_sub(1) as f64 * p.gap) / 2.0;
        for (n, i) in items {
            let (w, h) = { let s = &p.sizes[n.id.as_str()]; (s.width, s.height) };
            let span = p.spans[n.id.as_str()];
            let (x, y) = if down { (cursor + span / 2.0, rh / 2.0 + 78.0 + h / 2.0) } else { (side * (rw / 2.0 + 90.0 + w / 2.0), cursor + span / 2.0) };
            p.place(n, x, y, &root.id, i as i32, side);
            cursor += span + p.gap;
        }
    }
    p.nodes
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    Horizontal(f64),
    Vertical(f64),
    Quad(f64, f64, f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
}

/// The line from a parent to its child.
pub fn path(a: &Placed, b: &Placed, down: bool, curve: bool) -> Vec<Seg> {
    use Seg::*;
    let side = if b.x >= a.x { 1.0 } else { -1.0 };
    let (x1, y1) = if down { (a.x, a.y + a.height / 2.0) } else { (a.x + side * a.width / 2.0, a.y) };
    let (x2, y2) = if down { (b.x, b.y - b.height / 2.0) } else { (b.x - side * b.width / 2.0, b.y) };
    if curve {
        let (mx, my) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0);
        return vec![Move(x1, y1), if down { Cubic(x1, my, x2, my, x2, y2) } else { Cubic(mx, y1, mx, y2, x2, y2) }];
    }
    if (x2 - x1).abs() < 1.0 || (y2 - y1).abs() < 1.0 { return vec![Move(x1, y1), Line(x2, y2)]; }
    let r = 12f64.min((y2 - y1).abs() / 2.0).min((x2 - x1).abs() / 2.0);
    let (sx, sy) = ((x2 - x1).signum(), (y2 - y1).signum());
    if down {
        let mid = (y1 + y2) / 2.0;
        vec![Move(x1, y1), Vertical(mid - r * sy), Quad(x1, mid, x1 + r * sx, mid), Horizontal(x2 - r * sx), Quad(x2, mid, x2, mid + r * sy), Vertical(y2)]
    } else {
        let mid = (x1 + x2) / 2.0;
        vec![Move(x1, y1), Horizontal(mid - r * sx), Quad(mid, y1, mid, y1 + r * sy), Vertical(y2 - r * sy), Quad(mid, y2, mid + r * sx, y2), Horizontal(x2)]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bounds { pub left: f64, pub top: f64, pub right: f64, pub bottom: f64 }

fn extent<'a>(nodes: impl IntoIterator<Item = &'a Placed>) -> Bounds {
    nodes.into_iter().fold(Bounds { left: f64::INFINITY, top: f64::INFINITY, right: f64::NEG_INFINITY, bottom: f64::NEG_INFINITY }, |b, n| Bounds {
        left: b.left.min(n.left()), top: b.top.min(n.top()), right: b.right.max(n.right()), bottom: b.bottom.max(n.bottom()),
    })
}

/// The extent of the map with the margin exports have.
pub fn bounds(nodes: &[Placed]) -> Bounds {
    let b = extent(nodes);
    Bounds { left: b.left - 45.0, top: b.top - 45.0, right: b.right + 45.0, bottom: b.bottom + 45.0 }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Placement { Child, Before, After }

pub struct Preview { pub incoming: Vec<Placed>, pub displaced: HashMap<String, Placed> }

/// Moves a group clear of `occupied` along the sibling axis. `None` when it already is.
fn reserve(nodes: &[Placed], occupied: &[Bounds], down: bool, direction: f64) -> Option<Vec<Placed>> {
    let b = extent(nodes);
    let mut blocked: Vec<(f64, f64)> = vec![];
    for o in occupied {
        let clear = if down { b.bottom + SIBLING_GAP <= o.top || b.top - SIBLING_GAP >= o.bottom } else { b.right + SIBLING_GAP <= o.left || b.left - SIBLING_GAP >= o.right };
        if clear { continue; }
        let (low, high) = if down { (o.left - SIBLING_GAP - b.right, o.right + SIBLING_GAP - b.left) } else { (o.top - SIBLING_GAP - b.bottom, o.bottom + SIBLING_GAP - b.top) };
        blocked.push(if direction == 1.0 { (low, high) } else { (-high, -low) });
    }
    blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut shift = 0.0;
    for (low, high) in blocked {
        if low >= shift { break; }
        if high > shift { shift = high; }
    }
    if shift == 0.0 { return None; }
    let (dx, dy) = if down { (direction * shift, 0.0) } else { (0.0, direction * shift) };
    Some(nodes.iter().map(|n| n.moved(dx, dy)).collect())
}

/// Where a dragged subtree would go next to `target`, and which branches make way for it.
pub fn insertion_preview(nodes: &[Placed], original: &[Placed], dragged: &HashSet<String>, target_id: &str, down: bool, placement: Placement, anchor: f64) -> Preview {
    let direction = if placement == Placement::Before { -1.0 } else { 1.0 };
    let by_id: HashMap<&str, (usize, &Placed)> = original.iter().enumerate().map(|(i, n)| (n.id.as_str(), (i, n))).collect();
    let mut children: HashMap<&str, Vec<&Placed>> = HashMap::new();
    for n in original { if let Some(p) = &n.parent { children.entry(p).or_default().push(n); } }
    let collect = |id: &str| {
        fn visit(id: &str, by_id: &HashMap<&str, (usize, &Placed)>, children: &HashMap<&str, Vec<&Placed>>, dragged: &HashSet<String>, out: &mut Vec<Placed>) {
            if dragged.contains(id) { return; }
            let Some((_, n)) = by_id.get(id) else { return };
            out.push((*n).clone());
            for c in children.get(id).into_iter().flatten() { visit(&c.id, by_id, children, dragged, out); }
        }
        let mut out = vec![];
        visit(id, &by_id, &children, dragged, &mut out);
        out
    };
    let start = |b: Bounds| if down { b.left } else { b.top };
    let end = |b: Bounds| if down { b.right } else { b.bottom };
    let shifted = |offset: f64| nodes.iter().map(|n| if down { n.moved(offset, 0.0) } else { n.moved(0.0, offset) }).collect::<Vec<_>>();
    let mut displaced = HashMap::new();
    let (Some((_, target)), Some(first)) = (by_id.get(target_id), nodes.first()) else { return Preview { incoming: nodes.to_vec(), displaced } };
    let protected = collect(target_id);
    let own = extent(nodes);
    let local: Vec<&Placed> = protected.iter().filter(|n| placement != Placement::Child || (n.id != target_id && n.side == first.side)).collect();
    let incoming = if !local.is_empty() {
        let b = extent(local);
        shifted(if direction == 1.0 { end(b) + SIBLING_GAP - start(own) } else { start(b) - SIBLING_GAP - end(own) })
    } else if placement == Placement::Child {
        shifted(start(extent([*target])) - start(own))
    } else { nodes.to_vec() };
    let mut occupied = vec![extent(&incoming), extent(&protected)];
    let mut flows = vec![direction];
    if anchor != 0.0 && anchor != direction { flows.push(anchor); }
    for flow in flows {
        let mut groups: Vec<Vec<Placed>> = vec![];
        let mut ancestor = Some(*target);
        while let Some(parent) = ancestor.and_then(|a| a.parent.as_deref()) {
            let at = ancestor.unwrap();
            for peer in children.get(parent).into_iter().flatten() {
                if peer.id == at.id || peer.side != target.side { continue; }
                if flow * (by_id[peer.id.as_str()].0 as f64 - by_id[at.id.as_str()].0 as f64) <= 0.0 { continue; }
                let group = collect(&peer.id);
                if !group.is_empty() { groups.push(group); }
            }
            ancestor = by_id.get(parent).map(|(_, n)| *n);
        }
        groups.sort_by(|a, b| if flow == 1.0 { start(extent(a)).total_cmp(&start(extent(b))) } else { end(extent(b)).total_cmp(&end(extent(a))) });
        for group in groups {
            let Some(moved) = reserve(&group, &occupied, down, flow) else { continue };
            occupied.push(extent(&moved));
            for n in moved { displaced.insert(n.id.clone(), n); }
        }
    }
    Preview { incoming, displaced }
}

/// The side each first-level branch has when everything is unfolded.
pub fn branch_sides(doc: &Doc, size: &mut dyn FnMut(&Node, bool) -> Size) -> HashMap<String, f64> {
    let mut root = doc.root.clone();
    root.collapsed = false;
    layout_tree(&root, doc.layout, size).into_iter().map(|n| (n.id, n.side)).collect()
}