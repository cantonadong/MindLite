//! Canvas-independent mind map interactions.
use crate::{
    formats,
    layout::{self, Bounds, Placed, Placement, Size, Style},
    model::*,
};
use std::collections::{HashMap, HashSet};

pub type Point = (f64, f64);
pub type Measurer = Box<dyn Fn(&str, Style) -> Vec<f64>>;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_DOWN, VK_LEFT, VK_RIGHT, VK_UP};
#[derive(Clone, Copy)]
pub enum Format {
    Bold,
    Italic,
    Underline,
    Done,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Button {
    Left,
    Middle,
    Right,
    Double,
}
#[derive(Clone, Copy)]
pub struct Pointer {
    pub at: Point,
    pub button: Button,
    pub ctrl: bool,
    pub space: bool,
}
#[derive(Default)]
pub struct Response {
    pub redraw: bool,
    pub edit: Option<String>,
    pub menu: Option<Point>,
    pub toast: Option<String>,
    pub hint: Option<String>,
}
fn draw() -> Response {
    Response { redraw: true, ..Response::default() }
}
fn toast(s: &str) -> Response {
    Response { toast: Some(s.into()), ..Response::default() }
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    pub matches: Vec<String>,
    pub ids: HashSet<String>,
    pub current: Option<usize>,
}
#[derive(Default)]
pub struct Drag {
    pub ids: HashSet<String>,
    pub counts: HashMap<String, usize>,
    pub ghosts: Vec<Placed>,
    pub displaced: HashMap<String, Placed>,
    pub target: Option<(String, Placement)>,
    pub done: HashSet<String>,
    roots: Vec<String>,
    delta: Point,
    key: Option<(String, Placement)>,
    hint: String,
}
enum Gesture {
    Pan(Point, Point),
    Box(Point, Option<String>, Vec<String>),
    Node(Point, Point),
    Tool(String),
}
pub struct Enabled {
    pub undo: bool,
    pub redo: bool,
    pub delete: bool,
    pub fold: bool,
    pub edit: bool,
}
/// Painter state is read-only to callers. Coordinates are world units except pan and canvas.
pub struct Mind {
    pub store: Store,
    pub nodes: Vec<Placed>,
    pub positions: HashMap<String, usize>,
    pub colors: HashMap<String, String>,
    pub primary: Option<String>,
    pub selection: Vec<String>,
    pub selected: HashSet<String>,
    pub pan: Point,
    pub zoom: f64,
    pub canvas: Point,
    pub search: Search,
    pub hovered: Option<String>,
    pub marquee: Option<Bounds>,
    pub drag: Option<Drag>,
    pub empty_tip: bool,
    gesture: Option<Gesture>,
    measure: Measurer,
    cache: HashMap<(String, Style, bool), Size>,
    copied: Option<(String, Vec<Node>)>,
    leaves: HashSet<String>,
}
impl Mind {
    /// Start with a validated document and logical canvas dimensions.
    pub fn new(doc: Doc, canvas: Point, measure: Measurer) -> Self {
        let primary = Some(doc.root.id.clone());
        let mut m = Self {
            store: Store::new(doc),
            canvas,
            measure,
            primary,
            pan: (0., 0.),
            zoom: 1.,
            nodes: vec![],
            positions: HashMap::new(),
            colors: HashMap::new(),
            selection: vec![],
            selected: HashSet::new(),
            search: Search::default(),
            hovered: None,
            marquee: None,
            drag: None,
            gesture: None,
            empty_tip: false,
            cache: HashMap::new(),
            copied: None,
            leaves: HashSet::new(),
        };
        m.refresh();
        m.center();
        m
    }
    pub fn document_name<'a>(&'a self, path: Option<&'a str>) -> &'a str {
        let title = &self.store.doc.title;
        if !title.is_empty() {
            title
        } else {
            path.and_then(|p| p.rsplit(['/', '\\']).next()).unwrap_or("未命名导图")
        }
    }
    /// Commit a title after the external editor finishes.
    pub fn set_title(&mut self, title: &str, path: Option<&str>) {
        let title = clean_title(title);
        let name = self.document_name(path);
        let original = if self.store.doc.title.is_empty() {
            name.rsplit_once('.')
                .filter(|(_, ext)| ext.eq_ignore_ascii_case("mm") || ext.eq_ignore_ascii_case("mindlite"))
                .map_or(name, |(stem, _)| stem)
        } else {
            name
        };
        if !title.is_empty() && title != name && title != original {
            self.store.doc.title = title;
            self.store.commit();
        }
    }
    pub fn dirty(&self) -> bool {
        self.store.dirty()
    }
    pub fn enabled(&self) -> Enabled {
        Enabled {
            undo: self.store.can_undo(),
            redo: self.store.can_redo(),
            delete: self.selection.iter().any(|id| id != &self.store.doc.root.id),
            fold: self.primary.as_ref().is_some_and(|id| !self.leaves.contains(id)),
            edit: self.primary.is_some(),
        }
    }
    fn place(doc: &Doc, measure: &Measurer, cache: &mut HashMap<(String, Style, bool), Size>) -> Vec<Placed> {
        layout::layout_tree(&doc.root, doc.layout, &mut |n, root| {
            let key = (n.text.clone(), Style { root, bold: n.bold, italic: n.italic }, n.done);
            let s = cache.entry(key).or_insert_with(|| layout::size(n, root, measure)).clone();
            if cache.len() > 1500 {
                cache.clear()
            }
            s
        })
    }
    fn refresh(&mut self) {
        let d = &self.store.doc;
        self.nodes = Self::place(d, &self.measure, &mut self.cache);
        self.positions = self.nodes.iter().enumerate().map(|(i, p)| (p.id.clone(), i)).collect();
        self.colors = formats::colors(d);
        self.leaves.clear();
        d.root.walk(&mut |n, _, _| {
            if n.children.is_empty() {
                self.leaves.insert(n.id.clone());
            }
        });
        self.hovered.take_if(|id| !self.positions.contains_key(id));
        let ids = std::mem::take(&mut self.selection);
        self.select(self.primary.clone(), ids);
        self.results();
        self.tip(100.);
    }
    fn changed(&mut self) {
        self.store.commit();
        self.refresh();
    }
    pub fn undo(&mut self) {
        self.cancel();
        if self.store.undo() {
            self.refresh()
        }
    }
    pub fn redo(&mut self) {
        self.cancel();
        if self.store.redo() {
            self.refresh()
        }
    }
    pub fn placed(&self, id: &str) -> Option<&Placed> {
        self.nodes.get(*self.positions.get(id)?)
    }
    /// Keep visible ids in insertion order.
    pub fn select(&mut self, primary: Option<String>, mut ids: Vec<String>) {
        self.selected.clear();
        ids.retain(|id| self.positions.contains_key(id) && self.selected.insert(id.clone()));
        self.primary = primary.filter(|id| self.positions.contains_key(id)).or_else(|| ids.first().cloned());
        if let Some(id) = &self.primary {
            if self.selected.insert(id.clone()) {
                ids.push(id.clone())
            }
        }
        self.selection = ids;
    }
    fn one(&mut self, id: &str) {
        self.select(Some(id.into()), vec![])
    }
    pub fn select_viewport(&mut self) {
        let (x, y) = self.pan;
        let z = self.zoom;
        let ids: Vec<_> = self
            .nodes
            .iter()
            .filter(|p| {
                x + p.right() * z > 0.
                    && x + p.left() * z < self.canvas.0
                    && y + p.bottom() * z > 0.
                    && y + p.top() * z < self.canvas.1
            })
            .map(|p| p.id.clone())
            .collect();
        self.select(self.primary.clone().filter(|id| ids.contains(id)), ids);
    }
    fn tip(&mut self, r: f64) {
        let n = &self.store.doc.root;
        self.empty_tip = n.text.is_empty()
            && n.children.is_empty()
            && (self.pan.0 - self.canvas.0 / 2.).abs() <= r
            && (self.pan.1 - self.canvas.1 / 2.).abs() <= r;
    }
    pub fn center(&mut self) {
        if let Some(p) = self.placed(&self.store.doc.root.id) {
            self.pan = (self.canvas.0 / 2. - p.x * self.zoom, self.canvas.1 / 2. - p.y * self.zoom)
        }
        self.tip(80.);
    }
    pub fn home(&mut self) {
        self.one(&self.store.doc.root.id.clone());
        self.center()
    }
    pub fn fit(&mut self) {
        let b = layout::bounds(&self.nodes);
        let (w, h) = self.canvas;
        self.zoom = ((w - 100.) / (b.right - b.left)).min((h - 190.) / (b.bottom - b.top)).clamp(0.25, 1.);
        self.pan = ((w - (b.left + b.right) * self.zoom) / 2., (h - (b.top + b.bottom) * self.zoom) / 2. - 15.);
        self.tip(80.);
    }
    pub fn reveal(&mut self, id: &str, force: bool) {
        let Some(p) = self.placed(id) else { return };
        let (x, y) = self.pan;
        let (w, h) = self.canvas;
        let z = self.zoom;
        if force
            || x + p.left() * z < 50.
            || x + p.right() * z > w - 50.
            || y + p.top() * z < 65.
            || y + p.bottom() * z > h - 145.
        {
            self.pan = (w / 2. - p.x * z, h / 2. - p.y * z - 15.);
            self.tip(80.);
        }
    }
    pub fn resize(&mut self, (w, h): Point) {
        self.pan.0 += (w - self.canvas.0) / 2.;
        self.pan.1 += (h - self.canvas.1) / 2.;
        self.canvas = (w, h);
        self.tip(80.);
    }
    pub fn world(&self, (x, y): Point) -> Point {
        ((x - self.pan.0) / self.zoom, (y - self.pan.1) / self.zoom)
    }
    pub fn set_zoom(&mut self, value: f64, at: Option<Point>) {
        let (x, y) = at.unwrap_or((self.canvas.0 / 2., self.canvas.1 / 2.));
        let z = value.clamp(0.25, 3.);
        self.pan = (x - (x - self.pan.0) * z / self.zoom, y - (y - self.pan.1) * z / self.zoom);
        self.zoom = z;
        self.tip(80.);
    }
    /// Positive for zoom in, negative for zoom out, zero for 100%.
    pub fn zoom_step(&mut self, direction: i32) {
        self.set_zoom(
            if direction > 0 {
                self.zoom * 1.15
            } else if direction < 0 {
                self.zoom / 1.15
            } else {
                1.
            },
            None,
        )
    }
    pub fn wheel(&mut self, at: Point, (dx, dy): Point, ctrl: bool) {
        if ctrl {
            self.set_zoom(self.zoom * (-dy * 0.002).exp(), Some(at))
        } else {
            self.pan.0 -= dx;
            self.pan.1 -= dy;
            self.empty_tip = false
        }
    }
    pub fn set_layout(&mut self, l: Layout) {
        self.store.doc.layout = l;
        self.store.doc.root.walk_mut(&mut |n| n.side = 0);
        self.changed();
        self.zoom = 1.;
        self.center()
    }
    pub fn set_curve(&mut self, v: bool) {
        self.store.doc.curve = v;
        self.store.commit();
    }
    pub fn set_color_mode(&mut self, v: ColorMode) {
        self.store.doc.color_mode = v;
        self.store.commit();
        self.colors = formats::colors(&self.store.doc)
    }
    pub fn set_color(&mut self, v: &str) {
        if valid_color(v) {
            self.store.doc.color = v.into();
            self.set_color_mode(self.store.doc.color_mode)
        }
    }
    pub fn set_text(&mut self, id: &str, text: &str) -> Response {
        let Some(n) = self.store.doc.root.find_mut(id) else { return Response::default() };
        let mut left = MAX_TEXT;
        let end = text
            .char_indices()
            .find(|(_, c)| {
                let k = c.len_utf16();
                if k > left {
                    return true;
                }
                left -= k;
                false
            })
            .map(|(i, _)| i);
        let value = &text[..end.unwrap_or(text.len())];
        if n.text != value {
            n.text = value.into();
            self.changed()
        }
        Response { toast: end.map(|_| "单个节点最多 20,000 字符，超出部分未保留。".into()), ..draw() }
    }
    pub fn add(&mut self, sibling: bool) -> Response {
        let Some(id) = self.primary.as_deref() else { return Response::default() };
        let ix = Index::new(&self.store.doc.root);
        let target = if sibling { ix.parents.get(id).map_or(id, |p| &p.id) } else { id };
        if ix.by_id.len() >= MAX_NODES || ix.depths.get(target).is_none_or(|d| *d >= MAX_DEPTH) {
            return toast("已达到节点数或层级限制。");
        }
        let Some(p) = self.store.doc.root.find_mut(&target.to_owned()) else { return Response::default() };
        let mut n = Node::new("");
        n.done = p.done;
        p.collapsed = false;
        let at = p.children.iter().position(|c| c.id == id).map_or(p.children.len(), |i| i + 1);
        let fresh = n.id.clone();
        p.children.insert(at, n);
        self.primary = Some(fresh.clone());
        self.selection.clear();
        self.changed();
        self.reveal(&fresh, false);
        Response { edit: Some(fresh), ..draw() }
    }
    pub fn fold(&mut self, id: &str) {
        if let Some(n) = self.store.doc.root.find_mut(id) {
            if n.children.is_empty() {
                return;
            }
            n.collapsed = !n.collapsed;
            if n.collapsed && self.primary.as_ref().is_some_and(|p| n.find(p).is_some()) {
                self.primary = Some(id.into())
            }
            self.changed()
        }
    }
    pub fn delete(&mut self) {
        let ix = Index::new(&self.store.doc.root);
        let ids = ix.topmost(&self.non_root());
        let Some(parent) = ids.first().and_then(|id| ix.parents.get(id.as_str())) else { return };
        self.primary = Some(parent.id.clone());
        self.selection.clear();
        let set: HashSet<_> = ids.into_iter().collect();
        self.store.doc.root.walk_mut(&mut |n| n.children.retain(|c| !set.contains(&c.id)));
        self.changed()
    }
    fn non_root(&self) -> Vec<String> {
        self.selection.iter().filter(|id| **id != self.store.doc.root.id).cloned().collect()
    }
    pub fn toggle(&mut self, f: Format) {
        if self.selection.is_empty() {
            return;
        }
        let ix = Index::new(&self.store.doc.root);
        let ids = if matches!(f, Format::Done) { ix.topmost(&self.selection) } else { self.selection.clone() };
        let v = !ids.iter().filter_map(|id| ix.by_id.get(id.as_str())).all(|n| match f {
            Format::Bold => n.bold,
            Format::Italic => n.italic,
            Format::Underline => n.underline,
            Format::Done => n.done,
        });
        let set: HashSet<_> = ids.into_iter().collect();
        self.store.doc.root.walk_mut(&mut |n| {
            if set.contains(&n.id) {
                match f {
                    Format::Bold => n.bold = v,
                    Format::Italic => n.italic = v,
                    Format::Underline => n.underline = v,
                    Format::Done => n.walk_mut(&mut |c| c.done = v),
                }
            }
        });
        self.changed()
    }
    /// Shift+Up/Down swaps visual peers, including in downward layouts.
    pub fn arrow(&mut self, key: VIRTUAL_KEY, shift: bool) {
        if !matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
            return;
        }
        let Some(p) = self.primary.as_ref().and_then(|id| self.placed(id)) else { return };
        let down = self.store.doc.layout == Layout::Down;
        let vertical = matches!(key, VK_UP | VK_DOWN);
        let dir = if matches!(key, VK_UP | VK_LEFT) { -1. } else { 1. };
        let reorder = shift && vertical;
        let cross = |a: &Placed| if down { a.x } else { a.y };
        let peer = vertical != down || reorder;
        let next = if peer && p.parent.is_some() {
            self.nodes
                .iter()
                .filter(|a| a.parent == p.parent && a.side == p.side && (cross(a) - cross(p)) * dir > 0.)
                .min_by(|a, b| ((cross(a) - cross(p)).abs()).total_cmp(&(cross(b) - cross(p)).abs()))
        } else if reorder {
            None
        } else {
            let score = |a: &Placed| {
                let (dx, dy) = (a.x - p.x, a.y - p.y);
                let (along, across) = if vertical { (dy, dx) } else { (dx, dy) };
                (if peer { 0. } else { across.abs() }, along * dir)
            };
            self.nodes
                .iter()
                .filter(|a| (a.parent.as_ref() == Some(&p.id) || p.parent.as_ref() == Some(&a.id)) && score(a).1 > 1.)
                .min_by(|a, b| score(a).0.total_cmp(&score(b).0).then(score(a).1.total_cmp(&score(b).1)))
        };
        let Some(next) = next else { return };
        let id = if reorder {
            let (id, other) = (p.id.clone(), next.id.clone());
            if p.parent.as_ref() == Some(&self.store.doc.root.id) {
                for c in &mut self.store.doc.root.children {
                    if let Some(i) = self.positions.get(&c.id) {
                        c.side = self.nodes[*i].side as i8
                    }
                }
            }
            let Some(parent) = self.store.doc.root.parent_mut(&id) else { return };
            let find = |s: &str| parent.children.iter().position(|c| c.id == s);
            if let (Some(i), Some(j)) = (find(&id), find(&other)) {
                parent.children.swap(i, j)
            }
            self.changed();
            id
        } else {
            next.id.clone()
        };
        self.one(&id);
        self.reveal(&id, false);
    }
    /// Validate the entire move before detaching any branch.
    fn moved(&self, ids: &[String], target: &str, how: Placement) -> Option<Doc> {
        let mut doc = self.store.doc.clone();
        let ix = Index::new(&doc.root);
        let dest = if how == Placement::Child { *ix.by_id.get(target)? } else { *ix.parents.get(target)? };
        let dest_id = dest.id.clone();
        let set: HashSet<_> = ids.iter().cloned().collect();
        if ids.is_empty() || set.len() != ids.len() || set.contains(target) || ix.topmost(ids).len() != ids.len() {
            return None;
        }
        for id in ids {
            let n = ix.by_id.get(id.as_str())?;
            if n.find(&dest_id).is_some() || ix.depths[dest_id.as_str()] + 1 + n.height() > MAX_DEPTH {
                return None;
            }
        }
        let side = |id: &str| if self.placed(id).is_some_and(|p| p.side < 0.) { -1 } else { 1 };
        for c in &mut doc.root.children {
            if self.positions.contains_key(&c.id) {
                c.side = side(&c.id)
            }
        }
        let mut detached = HashMap::new();
        doc.root.walk_mut(&mut |n| {
            for child in n.children.extract_if(.., |c| set.contains(&c.id)) {
                detached.insert(child.id.clone(), child);
            }
        });
        let root = dest_id == doc.root.id;
        let parent = doc.root.find_mut(&dest_id)?;
        parent.collapsed = false;
        let at = if how == Placement::Child {
            parent.children.len()
        } else {
            parent.children.iter().position(|c| c.id == target)? + usize::from(how == Placement::After)
        };
        let mut incoming = Vec::with_capacity(ids.len());
        for id in ids {
            let mut n = detached.remove(id)?;
            n.side = if !root {
                0
            } else if how == Placement::Child {
                side(id)
            } else {
                side(target)
            };
            if parent.done {
                n.walk_mut(&mut |c| c.done = true)
            }
            incoming.push(n);
        }
        parent.children.splice(at..at, incoming);
        Some(doc)
    }
    pub fn reparent(&mut self, id: &str, target: &str, how: Placement) -> bool {
        self.reparent_selection(&[id.into()], target, how)
    }
    /// Move disjoint roots in selection order, atomically.
    pub fn reparent_selection(&mut self, ids: &[String], target: &str, how: Placement) -> bool {
        let Some(d) = self.moved(ids, target, how) else { return false };
        self.store.doc = d;
        self.changed();
        true
    }
    fn results(&mut self) {
        let s = &mut self.search;
        let old = s.current.and_then(|i| s.matches.get(i)).cloned();
        s.matches.clear();
        s.ids.clear();
        s.current = None;
        if s.query.is_empty() {
            return;
        }
        self.store.doc.root.walk(&mut |n, _, _| {
            if n.text.to_lowercase().contains(&s.query) {
                if old.as_ref() == Some(&n.id) || s.current.is_none() {
                    s.current = Some(s.matches.len())
                }
                s.matches.push(n.id.clone());
                s.ids.insert(n.id.clone());
            }
        });
    }
    /// Pass an empty query to close search.
    pub fn search(&mut self, q: &str) {
        self.search.query = q.trim().to_lowercase();
        self.search.current = None;
        self.results();
        self.go(0)
    }
    pub fn go(&mut self, step: i32) {
        let s = &mut self.search;
        let Some(i) = s.current else { return };
        let i = (i as i64 + step as i64).rem_euclid(s.matches.len() as i64) as usize;
        s.current = Some(i);
        let id = s.matches[i].clone();
        if !self.positions.contains_key(&id) {
            let ix = Index::new(&self.store.doc.root);
            let mut ancestors = HashSet::new();
            let mut key = id.as_str();
            while let Some(p) = ix.parents.get(key) {
                ancestors.insert(p.id.clone());
                key = &p.id
            }
            self.store.doc.root.walk_mut(&mut |n| {
                if ancestors.contains(&n.id) {
                    n.collapsed = false
                }
            });
            self.changed()
        }
        self.one(&id);
        self.reveal(&id, true)
    }
    /// Returns clipboard text and success toast. Call delete only after a successful cut write.
    pub fn capture(&mut self, cut: bool) -> Result<(String, &'static str), &'static str> {
        fn collect(n: &Node, selected: &HashSet<String>, out: &mut Vec<Node>) {
            if selected.contains(&n.id) {
                let mut copy = Node {
                    id: n.id.clone(),
                    text: n.text.clone(),
                    side: n.side,
                    bold: n.bold,
                    italic: n.italic,
                    underline: n.underline,
                    done: n.done,
                    collapsed: n.collapsed,
                    children: vec![],
                };
                for c in &n.children {
                    collect(c, selected, &mut copy.children)
                }
                out.push(copy)
            } else {
                for c in &n.children {
                    collect(c, selected, out)
                }
            }
        }
        let multi = !cut && self.selection.len() > 1;
        let mut roots = vec![];
        if multi {
            collect(&self.store.doc.root, &self.selected, &mut roots)
        } else {
            let ix = Index::new(&self.store.doc.root);
            let ids = if cut { ix.topmost(&self.non_root()) } else { self.selection.clone() };
            for id in ids {
                if let Some(n) = ix.by_id.get(id.as_str()) {
                    roots.push((*n).clone())
                }
            }
        }
        if roots.is_empty() {
            return Err(if cut { "中心节点可以复制，不能剪切。" } else { "" });
        }
        let mut text = String::new();
        for root in &roots {
            root.walk(&mut |n, _, depth| {
                text.push_str(&"\t".repeat(depth));
                text.push_str(&n.text.replace("\r\n", " ").replace('\n', " "));
                text.push('\n');
            })
        }
        text.truncate(text.trim_end().len());
        self.copied = Some((text.clone(), roots));
        Ok((
            text,
            if cut {
                "已剪切子树"
            } else if multi {
                "已复制选中的可见节点"
            } else {
                "已复制节点及全部子节点"
            },
        ))
    }
    /// The last copied branches as JSON, for another window of this program.
    pub fn copied_json(&self) -> Option<String> {
        let (_, roots) = self.copied.as_ref()?;
        Some(Doc { root: Node { children: roots.clone(), ..Node::default() }, ..Doc::blank() }.to_json())
    }
    /// Treat `json` from the clipboard as copied here, if it is valid and belongs to `text`.
    pub fn adopt(&mut self, text: &str, json: &str) {
        if let Ok(d) = Doc::from_json(json) {
            self.copied = Some((text.replace("\r\n", "\n").trim_end().into(), d.root.children))
        }
    }
    /// Restore the last own outline with formatting, otherwise parse indentation.
    pub fn paste(&mut self, text: &str, destination: Option<&str>) -> Response {
        let mut forest = if let Some((_, roots)) = self.copied.as_ref().filter(|(t, _)| t == text.trim_end()) {
            let mut roots = roots.clone();
            for r in &mut roots {
                r.walk_mut(&mut |n| {
                    n.id = new_id();
                    n.side = 0
                })
            }
            roots
        } else {
            match forest(text) {
                Ok(v) => v,
                Err(e) => return toast(e),
            }
        };
        let Some(first) = forest.first() else { return toast("剪贴板中没有可粘贴的文字。") };
        let id = first.id.clone();
        let root = &mut self.store.doc.root;
        let target = destination.or(self.primary.as_deref()).unwrap_or(&root.id).to_owned();
        let ix = Index::new(root);
        let Some(depth) = ix.depths.get(target.as_str()) else {
            return toast("粘贴目标已变化，请重新选择节点。");
        };
        let count: usize = forest.iter().map(Node::count).sum();
        if ix.by_id.len() + count > MAX_NODES || forest.iter().any(|r| depth + 1 + r.height() > MAX_DEPTH) {
            return toast("粘贴后将超出 10,000 个节点或 100 层限制。");
        }
        let Some(p) = root.find_mut(&target) else { return toast("粘贴目标已变化，请重新选择节点。") };
        if p.done {
            for r in &mut forest {
                r.walk_mut(&mut |n| n.done = true)
            }
        }
        p.collapsed = false;
        p.children.extend(forest);
        self.primary = Some(id.clone());
        self.selection.clear();
        self.changed();
        self.reveal(&id, false);
        Response { redraw: true, ..toast(&format!("已粘贴 {count} 个节点")) }
    }
    pub fn control(&self, p: &Placed) -> Point {
        let l = self.store.doc.layout;
        let side = if p.parent.is_some() {
            p.side
        } else if l == Layout::Left {
            -1.
        } else {
            1.
        };
        if l == Layout::Down {
            (p.x, p.bottom() + 16.)
        } else {
            (p.x + side * (p.width / 2. + 16.), p.y)
        }
    }
    /// Canvas hit, returning id and whether the tool was hit.
    pub fn hit(&self, at: Point) -> Option<(&str, bool)> {
        let (x, y) = self.world(at);
        for p in self.nodes.iter().rev() {
            let (a, b) = self.control(p);
            if (x - a).abs() <= 23.
                && (y - b).abs() <= 23.
                && (!self.leaves.contains(&p.id)
                    || self.selected.contains(&p.id)
                    || self.hovered.as_ref() == Some(&p.id))
            {
                return Some((&p.id, true));
            }
            if x >= p.left() && x <= p.right() && y >= p.top() && y <= p.bottom() {
                return Some((&p.id, false));
            }
        }
        None
    }
    pub fn pointer_down(&mut self, e: Pointer) -> Response {
        let hit = self.hit(e.at).map(|(id, t)| (id.to_owned(), t));
        let start = self.world(e.at);
        if let Some((id, true)) = hit {
            if e.button == Button::Left {
                self.gesture = Some(Gesture::Tool(id))
            }
            return Response::default();
        }
        if e.button == Button::Middle || e.space && e.button == Button::Left {
            self.gesture = Some(Gesture::Pan(e.at, self.pan))
        } else if let Some((id, _)) = hit {
            if !self.selected.contains(&id) || e.button == Button::Double {
                self.one(&id)
            } else {
                self.primary = Some(id.clone())
            }
            match e.button {
                Button::Right => return Response { menu: Some(e.at), ..draw() },
                Button::Double => return Response { edit: Some(id), ..draw() },
                _ => {
                    if !self.selected.contains(&self.store.doc.root.id) {
                        self.gesture = Some(Gesture::Node(e.at, start))
                    }
                }
            }
        } else if e.button == Button::Left {
            if e.ctrl {
                self.gesture = Some(Gesture::Box(start, self.primary.clone(), self.selection.clone()));
                return self.pointer_move(e);
            }
            self.select(None, vec![]);
            self.gesture = Some(Gesture::Pan(e.at, self.pan))
        }
        draw()
    }
    pub fn pointer_move(&mut self, e: Pointer) -> Response {
        let (x, y) = self.world(e.at);
        match &self.gesture {
            Some(Gesture::Pan((a, b), (u, v))) => {
                self.pan = (u + e.at.0 - a, v + e.at.1 - b);
                self.tip(80.)
            }
            Some(Gesture::Box((a, b), _, _)) => {
                let r = Bounds { left: x.min(*a), right: x.max(*a), top: y.min(*b), bottom: y.max(*b) };
                self.marquee = Some(r);
                self.select(
                    None,
                    self.nodes
                        .iter()
                        .filter(|p| {
                            p.left() <= r.right && p.right() >= r.left && p.bottom() >= r.top && p.top() <= r.bottom
                        })
                        .map(|p| p.id.clone())
                        .collect(),
                )
            }
            Some(Gesture::Node((a, b), start)) => {
                if self.drag.is_none() && (e.at.0 - a).hypot(e.at.1 - b) < 6. {
                    return Response::default();
                }
                return self.drag_to((x, y), *start);
            }
            _ => {
                let id = self.hit(e.at).map(|h| h.0);
                if id == self.hovered.as_deref() {
                    return Response::default();
                }
                self.hovered = id.map(str::to_owned);
            }
        }
        draw()
    }
    pub fn pointer_up(&mut self, e: Pointer) -> Response {
        if self.gesture.is_none() {
            return Response::default();
        }
        self.pointer_move(e);
        match self.gesture.take() {
            Some(Gesture::Tool(id)) if self.hit(e.at) == Some((&id, true)) => {
                if self.leaves.contains(&id) {
                    self.one(&id);
                    return self.add(false);
                }
                self.fold(&id)
            }
            Some(Gesture::Box(..)) => {
                self.marquee = None;
                self.select(None, Index::new(&self.store.doc.root).topmost(&self.selection))
            }
            _ => {
                if let Some(d) = self.drag.take() {
                    if let Some((target, how)) = d.target {
                        if self.reparent_selection(&d.roots, &target, how) {
                            self.pan.0 += d.delta.0 * self.zoom;
                            self.pan.1 += d.delta.1 * self.zoom;
                            self.tip(100.)
                        }
                    }
                }
            }
        }
        draw()
    }
    pub fn cancel(&mut self) -> Response {
        if let Some(Gesture::Box(_, id, ids)) = self.gesture.take() {
            self.select(id, ids)
        }
        self.marquee = None;
        self.drag = None;
        draw()
    }
    fn drag_to(&mut self, (x, y): Point, start: Point) -> Response {
        let mut d = self.drag.take().unwrap_or_else(|| {
            let ix = Index::new(&self.store.doc.root);
            let mut d = Drag { roots: ix.topmost(&self.selection), ..Drag::default() };
            for id in &d.roots {
                let n = ix.by_id[id.as_str()];
                d.counts.insert(id.clone(), n.count() - 1);
                n.walk(&mut |c, _, _| {
                    d.ids.insert(c.id.clone());
                });
            }
            d
        });
        let down = self.store.doc.layout == Layout::Down;
        let mut best = 28. / self.zoom;
        let mut hit = None;
        for original in &self.nodes {
            if d.ids.contains(&original.id) {
                continue;
            }
            let p = d.displaced.get(&original.id).unwrap_or(original);
            let (a, b) = self.control(p);
            let dist = ((x - p.x).abs() - p.width / 2.)
                .max(0.)
                .hypot(((y - p.y).abs() - p.height / 2.).max(0.))
                .min(((x - a).hypot(y - b) - 13.).max(0.));
            if dist < best {
                best = dist;
                hit = Some(p)
            }
        }
        let key = hit.map(|p| {
            let (offset, half) = if down { (x - p.x, p.width / 2.) } else { (y - p.y, p.height / 2.) };
            let how = if p.parent.is_none() || offset.abs() <= half + 6. / self.zoom {
                Placement::Child
            } else if offset < 0. {
                Placement::Before
            } else {
                Placement::After
            };
            (p.id.clone(), how)
        });
        if d.key != key {
            let hover = hit.cloned();
            d.key = key.clone();
            d.target = None;
            d.displaced.clear();
            d.done.clear();
            if let (Some((id, how)), Some(p)) = (key, hover) {
                if self.project(&mut d, &p, how) {
                    let name = self
                        .store
                        .doc
                        .root
                        .find(&id)
                        .map(|n| n.text.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("空白节点");
                    let (prefix, suffix) = match how {
                        Placement::Child => ("移入", ""),
                        Placement::Before => ("放到", "之前"),
                        Placement::After => ("放到", "之后"),
                    };
                    d.hint = format!("{prefix}「{name}」{suffix} · 插入预览 · 松手确认 · Esc 取消");
                    d.target = Some((id, how))
                }
            }
        }
        if d.target.is_none() {
            d.ghosts =
                d.roots.iter().filter_map(|id| self.placed(id)).map(|p| p.moved(x - start.0, y - start.1)).collect();
            d.hint = "拖到节点框内移入，框外边缘调整顺序 · 空白松手取消".into();
        }
        let hint = Some(d.hint.clone());
        self.drag = Some(d);
        Response { hint, ..draw() }
    }
    fn project(&mut self, d: &mut Drag, p: &Placed, how: Placement) -> bool {
        let Some(mut doc) = self.moved(&d.roots, &p.id, how) else { return false };
        doc.root.walk_mut(&mut |n| {
            if d.counts.contains_key(&n.id) {
                n.collapsed = true;
                if n.done {
                    d.done.insert(n.id.clone());
                }
            }
        });
        let nodes = Self::place(&doc, &self.measure, &mut self.cache);
        let Some(target) = nodes.iter().find(|a| a.id == p.id) else { return false };
        d.delta = (p.x - target.x, p.y - target.y);
        let incoming: Vec<_> =
            nodes.iter().filter(|a| d.ids.contains(&a.id)).map(|a| a.moved(d.delta.0, d.delta.1)).collect();
        let Some(original) = self.placed(&p.id) else { return false };
        let (dx, dy) = (p.x - original.x, p.y - original.y);
        let mut shifted;
        let base = if dx != 0. || dy != 0. {
            shifted = self.nodes.clone();
            if let Some(n) = self.store.doc.root.find(&p.id) {
                n.walk(&mut |c, _, _| {
                    if let Some(i) = self.positions.get(&c.id) {
                        shifted[*i] = shifted[*i].moved(dx, dy);
                        d.displaced.insert(c.id.clone(), shifted[*i].clone());
                    }
                })
            }
            &shifted
        } else {
            &self.nodes
        };
        let down = doc.layout == Layout::Down;
        let offset = if down { dx } else { dy };
        let preview = layout::insertion_preview(
            &incoming,
            base,
            &d.ids,
            &p.id,
            down,
            how,
            if offset == 0. { 0. } else { offset.signum() },
        );
        d.ghosts = preview.incoming;
        d.displaced.extend(preview.displaced);
        true
    }
}

fn forest(text: &str) -> Result<Vec<Node>, &'static str> {
    if text.trim().is_empty() {
        return Ok(vec![]);
    }
    if utf16_len(text) > 2 * 1024 * 1024 {
        return Err("粘贴内容过大，请拆分后操作。");
    }
    let lines = || text.split(['\r', '\n']).filter(|l| !l.trim().is_empty());
    if lines().count() > MAX_NODES {
        return Err("粘贴内容超过节点数量限制。");
    }
    let mut roots = vec![];
    let mut stack: Vec<(usize, Node)> = vec![];
    fn close(stack: &mut Vec<(usize, Node)>, roots: &mut Vec<Node>) {
        if let Some((_, n)) = stack.pop() {
            if let Some((_, p)) = stack.last_mut() {
                p.children.push(n)
            } else {
                roots.push(n)
            }
        }
    }
    for line in lines() {
        let indent: usize =
            line.bytes().take_while(|b| matches!(b, b' ' | b'\t')).map(|b| if b == b' ' { 1 } else { 4 }).sum();
        if utf16_len(line.trim()) > MAX_TEXT {
            return Err("单行文字超过 20,000 字符，请拆分后粘贴。");
        }
        while stack.last().is_some_and(|(i, _)| *i >= indent) {
            close(&mut stack, &mut roots)
        }
        if stack.len() >= MAX_DEPTH {
            return Err("粘贴内容层级过深。");
        }
        stack.push((indent, Node::new(line.trim())))
    }
    while !stack.is_empty() {
        close(&mut stack, &mut roots)
    }
    Ok(roots)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn editor() -> Mind {
        let mut doc = Doc::blank();
        doc.layout = Layout::Right;
        doc.root.children = ["a", "b", "c"].map(|s| Node { id: s.into(), text: s.into(), ..Node::default() }).into();
        doc.root.children[0].children.push(Node { id: "x".into(), text: "Ax".into(), ..Node::default() });
        Mind::new(doc, (900., 600.), Box::new(|s, _| vec![8.; s.chars().count()]))
    }
    fn order(m: &Mind) -> String {
        m.store.doc.root.children.iter().map(|n| n.id.as_str()).collect()
    }
    fn at(m: &Mind, id: &str) -> Pointer {
        let p = m.placed(id).unwrap();
        Pointer {
            at: (m.pan.0 + p.x * m.zoom, m.pan.1 + p.y * m.zoom),
            button: Button::Left,
            ctrl: false,
            space: false,
        }
    }
    #[test]
    fn navigation_and_reorder() {
        let mut m = editor();
        m.arrow(VK_RIGHT, false);
        assert_eq!(m.primary.as_deref(), Some("b"));
        m.arrow(VK_UP, false);
        m.arrow(VK_RIGHT, false);
        assert_eq!(m.primary.as_deref(), Some("x"));
        m.arrow(VK_LEFT, false);
        m.arrow(VK_DOWN, true);
        assert_eq!(order(&m), "bac");
        m.undo();
        assert_eq!(order(&m), "abc");
        m.redo();
        assert_eq!(order(&m), "bac");
    }
    #[test]
    fn atomic_moves() {
        let mut m = editor();
        assert!(!m.reparent("a", "x", Placement::Child));
        assert!(m.reparent("c", "a", Placement::Before));
        assert_eq!(order(&m), "cab");
        assert!(m.reparent_selection(&["c".into(), "a".into()], "b", Placement::After));
        assert_eq!(order(&m), "bca");
        m.one("b");
        m.toggle(Format::Done);
        assert!(m.reparent("a", "b", Placement::Child));
        assert!(m.store.doc.root.find("x").unwrap().done);
    }
    #[test]
    fn drag_cancel_and_bands() {
        let mut m = editor();
        let a = at(&m, "a");
        let mut c = at(&m, "c");
        m.pointer_down(a);
        let mut near = a;
        near.at.0 += 5.;
        m.pointer_move(near);
        assert!(m.drag.is_none());
        m.pointer_move(c);
        let d = m.drag.as_ref().unwrap();
        assert_eq!(d.counts["a"], 1);
        assert_eq!(d.ghosts.len(), 1);
        m.cancel();
        assert!(!m.dirty());
        c.at.1 += m.placed("c").unwrap().height / 2. + 7.;
        m.pointer_down(a);
        m.pointer_move(c);
        assert_eq!(m.drag.as_ref().unwrap().target, Some(("c".into(), Placement::After)));
        m.pointer_up(c);
        assert_eq!(order(&m), "bca");
        assert!(m.placed("x").is_some());
        m.undo();
        let mut b = at(&m, "b");
        b.at.1 -= m.placed("b").unwrap().height / 2. + 7.;
        m.pointer_down(at(&m, "c"));
        m.pointer_up(b);
        assert_eq!(order(&m), "acb");
    }
    #[test]
    fn marquee_and_copy() {
        let mut m = editor();
        m.one("c");
        let mut e = at(&m, "a");
        e.ctrl = true;
        e.at.0 -= 70.;
        e.at.1 -= 30.;
        m.pointer_down(e);
        m.pointer_move(at(&m, "x"));
        assert_eq!(m.selection, ["a", "x"]);
        m.cancel();
        assert_eq!(m.selection, ["c"]);
        m.pointer_down(e);
        m.pointer_up(at(&m, "x"));
        assert_eq!(m.selection, ["a"]);
        m.select(None, vec!["b".into(), "a".into()]);
        m.toggle(Format::Bold);
        let (s, _) = m.capture(false).unwrap();
        assert_eq!(s, "a\nb");
        m.paste(&s, None);
        let b = m.store.doc.root.find("b").unwrap();
        assert!(b.children[0].bold && b.children[0].children.is_empty());
        assert_ne!(b.children[0].id, "a");
        m.undo();
        assert!(m.store.doc.root.find("b").unwrap().children.is_empty());
    }
    #[test]
    fn paste_limits() {
        assert!(forest(&"a".repeat(2097153)).is_err());
        assert!(forest(&"a\n".repeat(10001)).is_err());
        assert!(forest(&"😀".repeat(10001)).is_err());
        let deep = (0..101).map(|i| format!("{}a\n", " ".repeat(i))).collect::<String>();
        assert!(forest(&deep).is_err());
        let mut m = editor();
        assert!(!m.paste(&"a\n".repeat(10000), None).redraw);
        assert!(!m.dirty());
        assert_eq!(forest("a\r\n\tb\n  c").unwrap()[0].children.len(), 2);
        m.set_text("a", &("a".repeat(19999) + "😀"));
        assert_eq!(m.store.doc.root.find("a").unwrap().text.len(), 19999);
    }
    #[test]
    fn projection_anchor_and_reuse() {
        let mut m = editor();
        let target = at(&m, "c");
        m.pointer_down(at(&m, "a"));
        m.pointer_move(target);
        let d = m.drag.as_ref().unwrap();
        let delta = d.delta;
        let pan = m.pan;
        assert_ne!(delta, (0., 0.));
        m.cache.clear();
        m.pointer_move(target);
        assert!(m.cache.is_empty());
        m.pointer_up(target);
        assert_eq!(m.pan, (pan.0 + delta.0, pan.1 + delta.1));
        assert!(m.placed("x").is_some());
        assert_eq!(m.placed("a").unwrap().parent.as_deref(), Some("c"));
    }
    #[test]
    fn view_and_tools() {
        let mut m = editor();
        let b = at(&m, "b");
        let mut tool = b;
        tool.at.0 += m.placed("b").unwrap().width / 2. + 16. + 22.;
        assert_eq!(m.hit(tool.at), None);
        m.pointer_move(b);
        assert_eq!(m.hit(tool.at), Some(("b", true)));
        m.pointer_down(tool);
        assert!(m.pointer_up(tool).edit.is_some());
        let world = m.world(b.at);
        m.set_zoom(4., Some(b.at));
        assert_eq!(m.zoom, 3.);
        assert_eq!(m.world(b.at), world);
        m.resize((1000., 700.));
        assert_eq!(m.world((b.at.0 + 50., b.at.1 + 50.)), world);
    }
    #[test]
    fn search_unfold_and_undo() {
        let mut m = editor();
        m.fold("a");
        m.search(" A ");
        assert_eq!(m.search.matches, ["a", "x"]);
        m.go(-1);
        assert_eq!(m.primary.as_deref(), Some("x"));
        assert!(m.placed("x").is_some());
        m.go(1);
        assert_eq!(m.search.current, Some(0));
        m.undo();
        assert!(m.placed("x").is_none());
    }
}
