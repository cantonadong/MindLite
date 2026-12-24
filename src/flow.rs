//! Flowchart interaction. Canvas input is in logical pixels, geometry in world units.
use crate::model::utf16_len;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt::Write,
};

fn new_id() -> String {
    windows::core::GUID::new()
        .map(|id| format!("{id:?}").to_ascii_lowercase())
        .unwrap_or_else(|_| crate::model::new_id())
}

pub type Point = [f64; 2];
pub type Curve = [Point; 4];
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Terminal,
    Process,
    Decision,
}
impl Kind {
    fn data(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Terminal => ("terminal", "开始", "M24 3 Q3 3 3 50 Q3 97 25 97 L75 97 Q97 97 97 50 Q97 3 76 3 Z"),
            Self::Process => {
                ("process", "步骤", "M8 3 Q3 3 3 10 L3 90 Q3 97 10 97 L90 97 Q97 97 97 90 L97 10 Q97 3 90 3 Z")
            }
            Self::Decision => ("decision", "判断", "M50 3 L97 50 L50 97 L3 50 Z"),
        }
    }
    /// SVG path in a 100 by 100 box.
    pub fn path(self) -> &'static str {
        self.data().2
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Tool {
    #[default]
    Select,
    Pan,
    Draw(Kind),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}
const SIDES: [Side; 4] = [Side::Top, Side::Right, Side::Bottom, Side::Left];
impl Side {
    fn name(self) -> &'static str {
        ["top", "right", "bottom", "left"][self as usize]
    }
    fn dir(self) -> Point {
        [[0., -1.], [1., 0.], [0., 1.], [-1., 0.]][self as usize]
    }
    pub fn label(self) -> &'static str {
        ["向上连接", "向右连接", "向下连接", "向左连接"][self as usize]
    }
}
#[derive(Debug)]
pub struct Node {
    pub id: String,
    pub kind: Kind,
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
#[derive(Debug)]
pub struct Edge {
    pub id: String,
    pub from: String,
    pub out: Side,
    pub to: String,
    pub incoming: Side,
}
#[derive(Default)]
struct Chart {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    index: HashMap<String, usize>,
}
impl Chart {
    fn push(&mut self, n: Node) {
        self.index.insert(n.id.clone(), self.nodes.len());
        self.nodes.push(n)
    }
    fn load(s: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(s).ok()?;
        let mut c = Self::default();
        let id = |n: &Value| n["id"].as_str().filter(|s| !s.trim().is_empty()).map(String::from);
        for n in v["nodes"].as_array()?.iter().filter_map(|n| {
            let kind = [Kind::Terminal, Kind::Process, Kind::Decision]
                .into_iter()
                .find(|k| Some(k.data().0) == n["kind"].as_str())?;
            Some(Node {
                id: id(n)?,
                kind,
                text: n["text"].as_str()?.into(),
                x: n["x"].as_f64()?,
                y: n["y"].as_f64()?,
                w: n["w"].as_f64()?,
                h: n["h"].as_f64()?,
            })
        }) {
            if n.w > 0. && n.h > 0. && !c.index.contains_key(&n.id) {
                c.push(n)
            }
        }
        let mut ids = HashSet::new();
        let mut links = HashSet::new();
        let side = |v: &Value| SIDES.into_iter().find(|s| Some(s.name()) == v.as_str());
        for e in v["edges"].as_array()?.iter().filter_map(|e| {
            Some(Edge {
                id: id(e)?,
                from: e["from"].as_str()?.into(),
                to: e["to"].as_str()?.into(),
                out: side(&e["out"])?,
                incoming: side(&e["in"])?,
            })
        }) {
            if let (Some(&a), Some(&b)) = (c.index.get(&e.from), c.index.get(&e.to)) {
                if a != b
                    && !c.index.contains_key(&e.id)
                    && !ids.contains(&e.id)
                    && links.insert((a, e.out, b, e.incoming))
                {
                    ids.insert(e.id.clone());
                    c.edges.push(e)
                }
            }
        }
        Some(c)
    }
    fn target(&self, p: Point, except: Option<usize>) -> Option<usize> {
        self.nodes
            .iter()
            .enumerate()
            .rfind(|(i, n)| {
                let x = (p[0] - n.x).abs() / (n.w / 2.);
                let y = (p[1] - n.y).abs() / (n.h / 2.);
                Some(*i) != except && if n.kind == Kind::Decision { x + y <= 1. } else { x.max(y) <= 1. }
            })
            .map(|(i, _)| i)
    }
}
impl Node {
    fn new(kind: Kind, [x, y]: Point) -> Self {
        let (w, h) = if kind == Kind::Decision { (150., 96.) } else { (144., 66.) };
        Self { id: new_id(), kind, text: kind.data().1.into(), x, y, w, h }
    }
    pub fn anchor(&self, s: Side) -> Point {
        let [a, b] = s.dir();
        [self.x + self.w * 0.47 * a, self.y + self.h * 0.47 * b]
    }
    fn nearest(&self, p: Point) -> Side {
        let x = (p[0] - self.x) / self.w;
        let y = (p[1] - self.y) / self.h;
        if x.abs() > y.abs() {
            if x < 0. {
                Side::Left
            } else {
                Side::Right
            }
        } else if y < 0. {
            Side::Top
        } else {
            Side::Bottom
        }
    }
    fn rect(&self) -> Rect {
        Rect { lo: [self.x - self.w / 2., self.y - self.h / 2.], hi: [self.x + self.w / 2., self.y + self.h / 2.] }
    }
    fn hit(&self, p: Point, stroke: f64) -> bool {
        let dx = p[0] - self.x;
        let dy = p[1] - self.y;
        let x = (0.47 * self.w - dx.abs() + stroke) * 100. / self.w;
        let y = (0.47 * self.h - dy.abs() + stroke) * 100. / self.h;
        if x < 0. || y < 0. {
            return false;
        }
        // A quadratic corner with its control at the box corner has sqrt(x/a)+sqrt(y/b)=1.
        let (a, b) = match self.kind {
            Kind::Decision => return x + y >= 47.,
            Kind::Terminal => (if dy < 0. { 21. } else { 22. }, 47.),
            Kind::Process => (if dx < 0. && dy < 0. { 5. } else { 7. }, 7.),
        };
        (x / a).sqrt() + (y / b).sqrt() >= 1.
    }
}
fn dist(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn curve(n: &Node, s: Side, target: Option<&Node>, p: Point, side: Option<Side>) -> Curve {
    let a = n.anchor(s);
    let (b, d) = target.map_or((p, [0., 0.]), |t| {
        let i = side.unwrap_or_else(|| t.nearest(a));
        (t.anchor(i), i.dir())
    });
    let r = (dist(a, b) * 0.4).clamp(24., 100.);
    let control = |p: Point, d: Point| [p[0] + r * d[0], p[1] + r * d[1]];
    [a, control(a, s.dir()), control(b, d), b]
}
fn segment(p: Point, a: Point, b: Point) -> f64 {
    let x = b[0] - a[0];
    let y = b[1] - a[1];
    if x == 0. && y == 0. {
        return dist(p, a);
    }
    let t = (((p[0] - a[0]) * x + (p[1] - a[1]) * y) / (x * x + y * y)).clamp(0., 1.);
    dist(p, [a[0] + x * t, a[1] + y * t])
}
fn near(p: Point, c: Curve, r: f64, depth: u8) -> bool {
    let [a, b, d, e] = c;
    for k in 0..2 {
        if c.iter().all(|q| q[k] < p[k] - r) || c.iter().all(|q| q[k] > p[k] + r) {
            return false;
        }
    }
    if depth == 0 || segment(b, a, e).max(segment(d, a, e)) < r / 20. {
        return segment(p, a, e) <= r;
    }
    let mid = |u: Point, v: Point| [(u[0] + v[0]) / 2., (u[1] + v[1]) / 2.];
    let (l, m, h) = (mid(a, b), mid(b, d), mid(d, e));
    let (u, v) = (mid(l, m), mid(m, h));
    let w = mid(u, v);
    near(p, [a, l, u, w], r, depth - 1) || near(p, [w, v, h, e], r, depth - 1)
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub lo: Point,
    pub hi: Point,
}
impl Rect {
    fn span(a: Point, b: Point) -> Self {
        Self { lo: [a[0].min(b[0]), a[1].min(b[1])], hi: [a[0].max(b[0]), a[1].max(b[1])] }
    }
    fn union(self, b: Self) -> Self {
        Self { lo: Self::span(self.lo, b.lo).lo, hi: Self::span(self.hi, b.hi).hi }
    }
    fn shift(mut self, d: Point) -> Self {
        for k in 0..2 {
            self.lo[k] += d[k];
            self.hi[k] += d[k]
        }
        self
    }
    fn marks(self, k: usize) -> [f64; 3] {
        [self.lo[k], (self.lo[k] + self.hi[k]) / 2., self.hi[k]]
    }
    fn overlaps(self, b: Self, k: usize) -> bool {
        self.lo[k] < b.hi[k] && self.hi[k] > b.lo[k]
    }
}
/// Axis 0 is x, 1 is y. Line spans exclude the painter's 12 pixel padding.
#[derive(Debug)]
pub struct Guide {
    pub axis: usize,
    pub at: f64,
    pub from: f64,
    pub to: f64,
}
#[derive(Debug)]
pub struct Gap {
    pub axis: usize,
    pub lo: f64,
    pub hi: f64,
    pub cross: f64,
    pub equal: bool,
}
fn round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 {
        f + 1.
    } else {
        f
    }
}
type Pairs = Vec<(Rect, Rect)>;
fn pairs(others: &[Rect], k: usize) -> Pairs {
    others
        .iter()
        .filter_map(|&a| {
            others
                .iter()
                .copied()
                .filter(|b| b.lo[k] >= a.hi[k] && a.overlaps(*b, 1 - k))
                .min_by(|b, c| b.lo[k].total_cmp(&c.lo[k]))
                .map(|b| (a, b))
        })
        .collect()
}
fn neighbours(q: Rect, others: &[Rect], k: usize) -> [Option<Rect>; 2] {
    let mid = q.marks(k)[1];
    let mut prev = None;
    let mut next = None;
    for &o in others {
        if !o.overlaps(q, 1 - k) {
            continue;
        }
        if o.hi[k] <= mid && prev.is_none_or(|b: Rect| o.hi[k] > b.hi[k]) {
            prev = Some(o)
        }
        if o.lo[k] >= mid && next.is_none_or(|b: Rect| o.lo[k] < b.lo[k]) {
            next = Some(o)
        }
    }
    [prev, next]
}
fn snap(q: Rect, others: &[Rect], k: usize, gaps: &Pairs, limit: f64) -> f64 {
    let mut best = (0., f64::INFINITY);
    let mut offer = |d: f64, w: f64| {
        if d.abs() <= limit && d.abs() * w < best.1 {
            best = (d, d.abs() * w)
        }
    };
    for o in others {
        for s in q.marks(k) {
            for t in o.marks(k) {
                offer(t - s, 1.)
            }
        }
    }
    let [prev, next] = neighbours(q, others, k);
    for (a, b) in gaps {
        let g = b.lo[k] - a.hi[k];
        if let Some(l) = prev {
            offer(l.hi[k] + g - q.lo[k], 0.6)
        }
        if let Some(r) = next {
            offer(r.lo[k] - g - q.hi[k], 0.6)
        }
    }
    if let [Some(l), Some(r)] = [prev, next] {
        offer((l.hi[k] + r.lo[k]) / 2. - q.marks(k)[1], 0.4)
    }
    best.0
}
#[derive(Default)]
struct Guides {
    lines: Vec<Guide>,
    gaps: Vec<Gap>,
}
impl Guides {
    fn update(&mut self, q: Rect, others: &[Rect], pairs: &[Pairs; 2]) {
        let mut seen = HashSet::new();
        for k in 0..2 {
            let j = 1 - k;
            for o in others {
                for s in q.marks(k) {
                    for t in o.marks(k) {
                        if (s - t).abs() > 0.5 {
                            continue;
                        }
                        let at = round(s * 2.) / 2.;
                        if let Some(g) = self.lines.iter_mut().find(|g| g.axis == k && g.at == at) {
                            g.from = g.from.min(o.lo[j]);
                            g.to = g.to.max(o.hi[j])
                        } else {
                            self.lines.push(Guide { axis: k, at, from: q.lo[j].min(o.lo[j]), to: q.hi[j].max(o.hi[j]) })
                        }
                    }
                }
            }
            let [prev, next] = neighbours(q, others, k);
            let g1 = prev.map_or(0., |a| q.lo[k] - a.hi[k]);
            let g2 = next.map_or(0., |b| b.lo[k] - q.hi[k]);
            let mut mark = |a: Rect, b: Rect, equal| {
                let lo = a.hi[k];
                let hi = b.lo[k];
                let cross = (a.lo[j].max(b.lo[j]) + a.hi[j].min(b.hi[j])) / 2.;
                if seen.insert((k, [lo, hi, cross].map(|v| (round(v) + 0.).to_bits()))) {
                    self.gaps.push(Gap { axis: k, lo, hi, cross, equal })
                }
            };
            for (a, b, g) in [(prev, Some(q), g1), (Some(q), next, g2)] {
                if g < 1. {
                    continue;
                }
                if let (Some(a), Some(b)) = (a, b) {
                    let mut matches = pairs[k].iter().filter(|(l, r)| (r.lo[k] - l.hi[k] - g).abs() <= 0.5).peekable();
                    mark(a, b, matches.peek().is_some() || g1.min(g2) > 0. && (g1 - g2).abs() <= 0.5);
                    for &(l, r) in matches {
                        mark(l, r, true)
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}
impl Default for View {
    fn default() -> Self {
        Self { x: 0., y: 0., z: 1. }
    }
}
impl View {
    pub fn world(self, [x, y]: Point) -> Point {
        [(x - self.x) / self.z, (y - self.y) / self.z]
    }
}
/// Button 0 is primary, 1 middle. Forward a single captured pointer.
#[derive(Default, Clone, Copy)]
pub struct Pointer {
    pub pos: Point,
    pub button: u8,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub space: bool,
    pub ms: u64,
}
#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Right,
    HCenter,
    Top,
    Bottom,
    VCenter,
    DistributeH,
    DistributeV,
}
pub struct Enabled {
    pub undo: bool,
    pub redo: bool,
    pub align: bool,
    pub distribute: bool,
    pub delete: bool,
    pub edit: bool,
}
enum Action {
    Pan(View),
    Draw(Node),
    Connect {
        source: usize,
        side: Side,
        target: Option<usize>,
        point: Point,
    },
    Marquee(HashSet<String>, Option<Rect>),
    Move {
        node: usize,
        additive: bool,
        collapse: bool,
        items: Vec<(usize, Point)>,
        start: Rect,
        others: Vec<Rect>,
        pairs: Option<[Pairs; 2]>,
    },
}
struct Gesture {
    action: Action,
    screen: Point,
    start: Point,
    moved: bool,
    before: Option<String>,
}
#[derive(Default)]
struct History {
    entries: VecDeque<(String, usize)>,
    units: usize,
}
impl History {
    fn push(&mut self, s: String) {
        let len = utf16_len(&s);
        self.units += len;
        self.entries.push_back((s, len));
        while self.entries.len() > 1 && (self.entries.len() > 80 || self.units > 16 * 1024 * 1024) {
            if let Some((_, len)) = self.entries.pop_front() {
                self.units -= len
            }
        }
    }
    fn pop(&mut self) -> Option<String> {
        let (s, len) = self.entries.pop_back()?;
        self.units -= len;
        Some(s)
    }
}
#[derive(Default)]
pub struct Editor {
    chart: Chart,
    selection: HashSet<String>,
    tool: Tool,
    view: View,
    history: History,
    redo: Vec<String>,
    changed: bool,
    gesture: Option<Gesture>,
    guides: Guides,
    hover: Option<usize>,
    port: Option<Side>,
    last: Option<(String, u64)>,
}
impl Editor {
    /// None when `s` is not a flowchart at all, so that the caller does not overwrite it.
    pub fn try_from_json(s: &str) -> Option<Self> {
        Some(Self { chart: Chart::load(s)?, ..Self::default() })
    }
    /// Invalid documents open empty. Invalid entries are skipped.
    pub fn from_json(s: &str) -> Self {
        Self { chart: Chart::load(s).unwrap_or_default(), ..Self::default() }
    }
    /// Preserve field order and avoid a second JSON tree per snapshot.
    pub fn to_json(&self) -> String {
        let quote = |s: &str| Value::String(s.to_owned()).to_string();
        let mut s = String::from("{\"nodes\":[");
        for (i, n) in self.chart.nodes.iter().enumerate() {
            if i > 0 {
                s.push(',')
            }
            let _ = write!(
                s,
                r#"{{"id":{},"kind":"{}","text":{},"x":{},"y":{},"w":{},"h":{}}}"#,
                quote(&n.id),
                n.kind.data().0,
                quote(&n.text),
                n.x,
                n.y,
                n.w,
                n.h
            );
        }
        s.push_str("],\"edges\":[");
        for (i, e) in self.chart.edges.iter().enumerate() {
            if i > 0 {
                s.push(',')
            }
            let _ = write!(
                s,
                r#"{{"id":{},"from":{},"out":"{}","to":{},"in":"{}"}}"#,
                quote(&e.id),
                quote(&e.from),
                e.out.name(),
                quote(&e.to),
                e.incoming.name()
            );
        }
        s.push_str("]}");
        s
    }
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    pub fn nodes(&self) -> &[Node] {
        &self.chart.nodes
    }
    pub fn edges(&self) -> &[Edge] {
        &self.chart.edges
    }
    pub fn selection(&self) -> &HashSet<String> {
        &self.selection
    }
    pub fn tool(&self) -> Tool {
        self.tool
    }
    pub fn view(&self) -> View {
        self.view
    }
    pub fn active(&self) -> bool {
        self.gesture.is_some()
    }
    pub fn hovered(&self) -> Option<&Node> {
        self.hover.and_then(|i| self.nodes().get(i))
    }
    pub fn hovered_port(&self) -> Option<Side> {
        self.port
    }
    pub fn guides(&self) -> (&[Guide], &[Gap]) {
        (&self.guides.lines, &self.guides.gaps)
    }
    pub fn draft(&self) -> Option<&Node> {
        if let Action::Draw(n) = &self.gesture.as_ref()?.action {
            Some(n)
        } else {
            None
        }
    }
    pub fn marquee(&self) -> Option<Rect> {
        if let Action::Marquee(_, r) = self.gesture.as_ref()?.action {
            r
        } else {
            None
        }
    }
    pub fn target(&self) -> Option<&Node> {
        if let Action::Connect { target: Some(i), .. } = self.gesture.as_ref()?.action {
            self.nodes().get(i)
        } else {
            None
        }
    }
    pub fn preview(&self) -> Option<Curve> {
        let g = self.gesture.as_ref()?;
        if let Action::Connect { source, side, point, .. } = g.action {
            return g.moved.then(|| curve(&self.nodes()[source], side, self.target(), point, None));
        }
        None
    }
    pub fn bezier(&self, e: &Edge) -> Option<Curve> {
        let n = |id: &str| self.chart.index.get(id).map(|&i| &self.nodes()[i]);
        Some(curve(n(&e.from)?, e.out, Some(n(&e.to)?), [0.; 2], Some(e.incoming)))
    }
    fn selected(&self) -> impl Iterator<Item = usize> + '_ {
        self.selection.iter().filter_map(|id| self.chart.index.get(id).copied())
    }
    pub fn ports(&self) -> impl Iterator<Item = (&Node, Side, Point)> {
        let mut selected = self.selected();
        let one = selected.next().filter(|_| selected.next().is_none());
        self.hover.into_iter().chain(one.filter(|i| Some(*i) != self.hover)).flat_map(move |i| {
            let n = &self.nodes()[i];
            SIDES.map(|s| (n, s, n.anchor(s)))
        })
    }
    pub fn enabled(&self) -> Enabled {
        let count = self.selected().take(3).count();
        Enabled {
            undo: !self.history.entries.is_empty(),
            redo: !self.redo.is_empty(),
            align: count >= 2,
            distribute: count >= 3,
            delete: !self.selection.is_empty(),
            edit: count == 1,
        }
    }
    fn commit(&mut self, before: String) {
        if self.to_json() != before {
            self.history.push(before);
            self.redo.clear();
            self.changed = true
        }
    }
    fn restore(&mut self, redo: bool) {
        if self.active() {
            return;
        }
        let Some(s) = (if redo { self.redo.pop() } else { self.history.pop() }) else { return };
        if let Some(c) = Chart::load(&s) {
            if redo {
                self.history.push(self.to_json())
            } else {
                self.redo.push(self.to_json())
            }
            self.chart = c;
            self.selection.clear();
            self.clear_hover();
            self.changed = true
        }
    }
    pub fn undo(&mut self) {
        self.restore(false)
    }
    pub fn redo(&mut self) {
        self.restore(true)
    }
    pub fn set_tool(&mut self, t: Tool) {
        if !self.active() {
            self.tool = t
        }
    }
    pub fn select_all(&mut self) {
        if !self.active() {
            self.selection = self.nodes().iter().map(|n| n.id.clone()).collect()
        }
    }
    pub fn delete(&mut self) {
        if self.active() || self.selection.is_empty() {
            return;
        }
        let before = self.to_json();
        let sel = std::mem::take(&mut self.selection);
        self.chart.nodes.retain(|n| !sel.contains(&n.id));
        self.chart.edges.retain(|e| !sel.contains(&e.id) && !sel.contains(&e.from) && !sel.contains(&e.to));
        self.chart.index = self.nodes().iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect();
        self.clear_hover();
        self.commit(before)
    }
    /// World delta, e.g. [10.,0.] for Shift+Right.
    pub fn nudge(&mut self, [dx, dy]: Point) {
        if self.active() || self.selected().next().is_none() || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let before = self.to_json();
        for id in &self.selection {
            if let Some(&i) = self.chart.index.get(id) {
                let n = &mut self.chart.nodes[i];
                n.x += dx;
                n.y += dy;
            }
        }
        self.commit(before)
    }
    pub fn align(&mut self, how: Align) {
        use Align::*;
        if self.active() {
            return;
        }
        let distribute = matches!(how, DistributeH | DistributeV);
        let mut ids: Vec<_> = self.selected().collect();
        if ids.len() < if distribute { 3 } else { 2 } {
            return;
        }
        let before = self.to_json();
        let nodes = &mut self.chart.nodes;
        let k = usize::from(matches!(how, Top | Bottom | VCenter | DistributeV));
        let Some(all) = ids.iter().map(|&i| nodes[i].rect()).reduce(Rect::union) else { return };
        let pos = |i: usize| if k == 0 { nodes[i].x } else { nodes[i].y };
        let mut cursor = all.lo[k];
        let mut gap = 0.;
        let mut first = 0.;
        let mut step = 0.;
        if distribute {
            ids.sort_by(|&a, &b| pos(a).total_cmp(&pos(b)).then(a.cmp(&b)));
            let total: f64 = ids.iter().map(|&i| if k == 0 { nodes[i].w } else { nodes[i].h }).sum();
            let count = (ids.len() - 1) as f64;
            gap = (all.hi[k] - cursor - total) / count;
            first = pos(ids[0]);
            step = (pos(ids[ids.len() - 1]) - first) / count;
        }
        for (j, i) in ids.into_iter().enumerate() {
            let n = &mut nodes[i];
            let size = if k == 0 { n.w } else { n.h };
            let value = match how {
                Left | Top => all.lo[k] + size / 2.,
                Right | Bottom => all.hi[k] - size / 2.,
                HCenter | VCenter => all.marks(k)[1],
                _ if gap < 0. => first + step * j as f64,
                _ => {
                    let v = cursor + size / 2.;
                    cursor += size + gap;
                    v
                }
            };
            if k == 0 {
                n.x = value
            } else {
                n.y = value
            }
        }
        self.commit(before)
    }
    /// F2 requests an external text editor for this id.
    pub fn f2(&self) -> Option<&str> {
        let mut it = self.selected();
        let i = it.next()?;
        (!self.active() && it.next().is_none()).then(|| self.nodes()[i].id.as_str())
    }
    pub fn set_text(&mut self, id: &str, text: &str) {
        if self.active() {
            return;
        }
        let Some(&i) = self.chart.index.get(id) else { return };
        let mut len = 0;
        let end = text
            .char_indices()
            .find(|(_, c)| {
                len += c.len_utf16();
                len > 240
            })
            .map_or(text.len(), |(i, _)| i);
        let s = text[..end].trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}');
        if self.nodes()[i].text != s {
            let before = self.to_json();
            self.chart.nodes[i].text = s.into();
            self.commit(before)
        }
    }
    pub fn reset_view(&mut self) {
        if !self.active() {
            self.view = View::default()
        }
    }
    pub fn zoom(&mut self, factor: f64, [x, y]: Point) {
        if self.active() || factor.is_nan() {
            return;
        }
        let v = self.view;
        let z = (v.z * factor).clamp(0.2, 3.);
        let ratio = z / v.z;
        self.view = View { x: x - (x - v.x) * ratio, y: y - (y - v.y) * ratio, z }
    }
    pub fn wheel(&mut self, pos: Point, [dx, dy]: Point, ctrl: bool) {
        if self.active() {
            return;
        }
        if ctrl {
            self.zoom((-dy * 0.002).exp(), pos)
        } else {
            self.view.x -= dx;
            self.view.y -= dy
        }
        self.hover_at(self.view.world(pos));
    }
    pub fn clear_hover(&mut self) {
        self.hover = None;
        self.port = None
    }
    fn hover_at(&mut self, p: Point) -> bool {
        let old = (self.hover, self.port);
        let port = self.ports().find(|(_, _, a)| dist(*a, p) <= 10.).map(|(n, s, _)| (self.chart.index[&n.id], s));
        if let Some((i, s)) = port {
            self.hover = Some(i);
            self.port = Some(s)
        } else {
            self.hover = self
                .nodes()
                .iter()
                .rposition(|n| n.hit(p, if self.selection.contains(&n.id) { 1.2 } else { 0.9 } / self.view.z));
            self.port = self.hover.and_then(|i| SIDES.into_iter().find(|&s| dist(self.nodes()[i].anchor(s), p) <= 10.))
        }
        old != (self.hover, self.port)
    }
    fn only(&mut self, i: usize) {
        self.selection.clear();
        self.selection.insert(self.chart.nodes[i].id.clone());
    }
    pub fn pointer_down(&mut self, e: Pointer) {
        if self.active() || e.button > 1 {
            return;
        }
        let p = self.view.world(e.pos);
        self.hover_at(p);
        let additive = e.shift || e.ctrl;
        let action = if e.button == 1 || e.space || self.tool == Tool::Pan {
            Action::Pan(self.view)
        } else if let (Some(source), Some(side)) = (self.hover, self.port) {
            Action::Connect { source, side, target: None, point: p }
        } else if let Tool::Draw(k) = self.tool {
            Action::Draw(Node::new(k, p))
        } else if let Some(node) = self.hover {
            let id = &self.chart.nodes[node].id;
            let collapse = self.selection.contains(id);
            if additive {
                if self.selection.remove(id) {
                    return;
                }
                self.selection.insert(id.clone());
            } else if !collapse {
                self.only(node)
            }
            let mut items = vec![];
            let mut others = vec![];
            let mut start = self.nodes()[node].rect();
            for (i, n) in self.nodes().iter().enumerate() {
                if self.selection.contains(&n.id) {
                    items.push((i, [n.x, n.y]));
                    start = start.union(n.rect())
                } else {
                    others.push(n.rect())
                }
            }
            Action::Move { node, additive, collapse, items, start, others, pairs: None }
        } else if let Some(edge) = self
            .chart
            .edges
            .iter()
            .rev()
            .find(|edge| self.bezier(edge).is_some_and(|c| near(p, c, 3. / self.view.z, 16)))
        {
            if !additive {
                self.selection.clear()
            }
            if !self.selection.remove(&edge.id) {
                self.selection.insert(edge.id.clone());
            }
            return;
        } else {
            if !additive {
                self.selection.clear()
            }
            Action::Marquee(self.selection.clone(), None)
        };
        self.gesture = Some(Gesture { action, start: p, screen: e.pos, moved: false, before: None })
    }

    /// True when hover or a captured gesture needs repainting.
    pub fn pointer_move(&mut self, e: Pointer) -> bool {
        let p = self.view.world(e.pos);
        let Some(mut g) = self.gesture.take() else { return self.hover_at(p) };
        g.moved |= dist(e.pos, g.screen) > 4.;
        if !g.moved {
            self.gesture = Some(g);
            return false;
        }
        let mut delta = [p[0] - g.start[0], p[1] - g.start[1]];
        match &mut g.action {
            Action::Pan(v) => {
                self.view.x = v.x + e.pos[0] - g.screen[0];
                self.view.y = v.y + e.pos[1] - g.screen[1]
            }
            Action::Draw(n) => {
                let [dx, dy] = delta;
                n.w = dx.abs().max(72.);
                n.h = dy.abs().max(44.);
                n.x = g.start[0] + if dx < 0. { -n.w } else { n.w } / 2.;
                n.y = g.start[1] + if dy < 0. { -n.h } else { n.h } / 2.;
            }
            Action::Marquee(base, rect) => {
                let r = Rect::span(g.start, p);
                *rect = Some(r);
                self.selection.clone_from(base);
                for n in &self.chart.nodes {
                    let b = n.rect();
                    if r.overlaps(b, 0) && r.overlaps(b, 1) {
                        self.selection.insert(n.id.clone());
                    }
                }
            }
            Action::Connect { point, target, source, .. } => {
                *point = p;
                *target = self.chart.target(p, Some(*source))
            }
            Action::Move { items, start, others, pairs: cache, .. } => {
                g.before.get_or_insert_with(|| self.to_json());
                self.guides.lines.clear();
                self.guides.gaps.clear();
                if !e.alt && !others.is_empty() {
                    let gaps = cache.get_or_insert_with(|| [pairs(others, 0), pairs(others, 1)]);
                    let q = start.shift(delta);
                    for k in 0..2 {
                        delta[k] += snap(q, others, k, &gaps[k], 6. / self.view.z)
                    }
                    self.guides.update(start.shift(delta), others, gaps);
                }
                for &(i, [x, y]) in items.iter() {
                    let n = &mut self.chart.nodes[i];
                    n.x = x + delta[0];
                    n.y = y + delta[1]
                }
            }
        }
        self.gesture = Some(g);
        true
    }
    fn connect(&mut self, source: usize, side: Side, p: Option<Point>, target: Option<usize>) {
        let n = &self.nodes()[source];
        let anchor = n.anchor(side);
        let i = if let Some(i) = target {
            i
        } else {
            let kind = if let Tool::Draw(k) = self.tool { k } else { Kind::Process };
            let mut t = Node::new(kind, p.unwrap_or([n.x, n.y]));
            if p.is_none() {
                let [dx, dy] = side.dir();
                t.x += dx * ((n.w + t.w) / 2. + 76.);
                t.y += dy * ((n.h + t.h) / 2. + 76.);
                while self.chart.target([t.x, t.y], Some(source)).is_some() {
                    let old = [t.x, t.y];
                    t.x += dx * (t.w + 76.);
                    t.y += dy * (t.h + 76.);
                    if old == [t.x, t.y] {
                        return;
                    }
                }
            }
            self.chart.push(t);
            self.nodes().len() - 1
        };
        let from = &self.nodes()[source].id;
        let t = &self.nodes()[i];
        let incoming = if p.is_some() { t.nearest(anchor) } else { SIDES[(side as usize + 2) % 4] };
        if !self.edges().iter().any(|e| e.from == *from && e.to == t.id && e.out == side && e.incoming == incoming) {
            self.chart.edges.push(Edge { id: new_id(), from: from.clone(), out: side, to: t.id.clone(), incoming })
        }
        self.only(i)
    }
    /// Canvas size clips connection drops. Returns the id to edit.
    pub fn pointer_up(&mut self, e: Pointer, size: Point) -> Option<String> {
        self.gesture.as_ref()?;
        self.pointer_move(e);
        let mut g = self.gesture.take()?;
        self.guides = Guides::default();
        let last = self.last.take();
        let mut edit = None;
        match g.action {
            Action::Connect { source, side, point, target } => {
                if (0..2).all(|k| e.pos[k] >= 0. && e.pos[k] < size[k])
                    && (!g.moved || self.chart.target(point, None) != Some(source))
                {
                    g.before = Some(self.to_json());
                    self.connect(source, side, g.moved.then_some(point), target)
                }
            }
            Action::Draw(n) => {
                g.before = Some(self.to_json());
                edit = Some(n.id.clone());
                self.chart.push(n);
                self.only(self.nodes().len() - 1);
                self.tool = Tool::Select
            }
            Action::Move { node, additive: false, collapse, .. } if !g.moved => {
                if collapse {
                    self.only(node)
                }
                let id = self.nodes()[node].id.clone();
                if last.is_some_and(|(key, t)| key == id && e.ms.saturating_sub(t) < 420) {
                    edit = Some(id)
                } else {
                    self.last = Some((id, e.ms))
                }
            }
            _ => {}
        }
        if let Some(before) = g.before {
            self.commit(before)
        }
        self.hover_at(self.view.world(e.pos));
        edit
    }
    pub fn pointer_cancel(&mut self) {
        if let Some(g) = self.gesture.take() {
            if let Action::Move { items, .. } = g.action {
                for (i, [x, y]) in items {
                    let n = &mut self.chart.nodes[i];
                    n.x = x;
                    n.y = y
                }
            }
            self.guides = Guides::default()
        }
    }
    pub fn escape(&mut self) {
        if self.active() {
            self.pointer_cancel()
        } else {
            self.selection.clear();
            self.tool = Tool::Select
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SIZE: Point = [1000., 800.];
    fn at(x: f64, y: f64) -> Pointer {
        Pointer { pos: [x, y], ..Pointer::default() }
    }
    fn chart(xs: &[f64]) -> Editor {
        let mut e = Editor::default();
        for &x in xs {
            e.chart.push(Node::new(Kind::Process, [x, 100.]))
        }
        e
    }
    fn drag(e: &mut Editor, a: Pointer, b: Pointer) -> Option<String> {
        e.pointer_down(a);
        e.pointer_up(b, SIZE)
    }
    #[test]
    fn snap_and_cancel() {
        let mut e = chart(&[100., 300., 600.]);
        let before = e.to_json();
        e.pointer_down(at(600., 100.));
        e.pointer_move(at(504., 105.));
        assert_eq!((e.nodes()[2].x, e.nodes()[2].y), (500., 100.));
        let (lines, gaps) = e.guides();
        assert_eq!(lines.len(), 3);
        assert_eq!(gaps.len(), 2);
        assert!(gaps.iter().all(|g| g.equal && g.hi - g.lo == 56.));
        e.pointer_move(Pointer { alt: true, ..at(504., 105.) });
        assert_eq!(e.nodes()[2].x, 504.);
        assert!(e.guides().1.is_empty());
        e.escape();
        assert_eq!(e.to_json(), before);
        assert!(!e.take_changed());
    }
    #[test]
    fn middle_and_distribution() {
        let mut e = chart(&[100., 500., 700.]);
        drag(&mut e, at(700., 100.), at(295., 100.));
        assert_eq!(e.nodes()[2].x, 300.);
        let mut e = chart(&[190., 100., 110.]);
        e.select_all();
        e.align(Align::DistributeH);
        assert_eq!(e.nodes()[2].x, 145.);
        e.undo();
        assert_eq!(e.nodes()[2].x, 110.);
        e.redo();
        assert_eq!(e.nodes()[2].x, 145.);
    }
    #[test]
    fn connect_rules() {
        let mut e = chart(&[100., 320.]);
        e.only(0);
        let port = at(168., 100.);
        drag(&mut e, port, at(100., 100.));
        drag(&mut e, port, at(1000., 200.));
        assert!(e.edges().is_empty());
        drag(&mut e, port, port);
        assert_eq!(e.nodes()[2].x, 540.);
        assert_eq!(e.edges()[0].incoming, Side::Left);
        for _ in 0..2 {
            e.only(0);
            e.pointer_down(port);
            e.pointer_move(at(320., 100.));
            assert!(e.preview().is_some());
            assert_eq!(e.target().map(|n| n.x), Some(320.));
            e.pointer_up(at(320., 100.), SIZE);
        }
        assert_eq!(e.edges().len(), 2);
        assert_eq!(e.history.entries.len(), 2);
        let s = e.to_json();
        assert_eq!(Editor::from_json(&s).to_json(), s);
        e.only(0);
        e.set_tool(Tool::Draw(Kind::Decision));
        drag(&mut e, port, at(168., 300.));
        assert_eq!(e.nodes()[3].kind, Kind::Decision);
        assert_eq!(e.edges()[2].incoming, Side::Top)
    }
    #[test]
    fn marquee_click_and_edit() {
        let mut e = chart(&[100., 320., 540.]);
        drag(&mut e, at(0., 0.), at(249., 80.));
        assert_eq!(e.selection().len(), 2);
        assert_eq!(e.ports().count(), 0);
        let a = at(100., 100.);
        e.pointer_down(a);
        assert_eq!(e.selection().len(), 2);
        e.pointer_up(a, SIZE);
        assert_eq!(e.selection().len(), 1);
        let b = Pointer { ms: 420, ..a };
        assert!(drag(&mut e, b, b).is_none());
        let c = Pointer { ms: 839, ..a };
        assert_eq!(drag(&mut e, c, c).as_deref(), e.f2());
        e.set_tool(Tool::Draw(Kind::Terminal));
        let id = drag(&mut e, at(500., 500.), at(494., 500.)).expect("draw");
        let n = &e.nodes()[3];
        assert_eq!((n.x, n.y, n.w, n.h), (464., 522., 72., 44.));
        e.set_text(&id, &format!(" {}🌻", "a".repeat(238)));
        assert_eq!(e.nodes()[3].text.len(), 238);
        assert!(e.take_changed());
        assert!(!e.take_changed())
    }
    #[test]
    fn history_limits() {
        let mut h = History::default();
        for _ in 0..81 {
            h.push("中".into())
        }
        assert_eq!(h.entries.len(), 80);
        let limit = 16 * 1024 * 1024;
        h.push("中".repeat(100));
        h.push("a".repeat(limit - 100));
        assert_eq!(h.entries.len(), 2);
        assert_eq!(h.units, limit);
        h.push("b".repeat(limit + 1));
        assert_eq!(h.entries.len(), 1);
    }
    #[test]
    fn hit_order_ports_curve_and_zoom() {
        let mut e = chart(&[100., 100., 400.]);
        e.chart.nodes[1].kind = Kind::Decision;
        assert!(e.pointer_move(at(100., 100.)));
        assert_eq!(e.hover, Some(1));
        assert!(!e.pointer_move(at(101., 100.)));
        e.pointer_move(at(150., 120.));
        assert_eq!(e.hover, Some(0));
        e.select_all();
        assert_eq!(e.ports().count(), 4);
        e.clear_hover();
        assert_eq!(e.ports().count(), 0);
        e.only(1);
        drag(&mut e, at(168., 100.), at(400., 100.));
        drag(&mut e, at(250., 102.), at(250., 102.));
        assert!(e.selection().contains(&e.edges()[0].id));
        e.zoom(5., [100., 100.]);
        assert_eq!(e.view().z, 3.);
        assert_eq!(e.view().world([100., 100.]), [100., 100.]);
        e.zoom(0.01, [100., 100.]);
        assert_eq!(e.view().z, 0.2);
    }
    #[test]
    fn broken_entries() {
        let e = Editor::from_json(
            r#"{"nodes":[null,{},{"id":"a","kind":"process","text":"","x":0,"y":0,"w":10,"h":10},
        {"id":"b","kind":"circle","text":"","x":0,"y":0,"w":10,"h":10},
        {"id":"c","kind":"terminal","text":"","x":0,"y":0,"w":0,"h":10},
        {"id":"d","kind":"decision","text":"","x":0,"y":0,"w":10,"h":10}],
        "edges":[{},{"id":"1","from":"a","out":"top","to":"b","in":"left"},
        {"id":"2","from":"a","out":"bad","to":"d","in":"left"},
        {"id":"3","from":"a","out":"top","to":"d","in":"left"}]}"#,
        );
        assert_eq!(e.nodes().len(), 2);
        assert_eq!(e.edges().len(), 1);
        assert_eq!(e.edges()[0].id, "3");
        assert!(Editor::from_json("{").nodes().is_empty())
    }
}
