use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_NODES: usize = 10_000;
pub const MAX_DEPTH: usize = 100;
pub const MAX_TEXT: usize = 20_000;
const HISTORY: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout { Auto, Right, Left, Down, Both }
impl Layout {
    pub fn name(self) -> &'static str {
        match self { Self::Auto => "auto", Self::Right => "right", Self::Left => "left", Self::Down => "down", Self::Both => "both" }
    }
    pub fn parse(name: &str) -> Self {
        match name { "right" => Self::Right, "left" => Self::Left, "down" => Self::Down, "both" => Self::Both, _ => Self::Auto }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorMode { Single, Branch, Random }
impl ColorMode {
    pub fn name(self) -> &'static str {
        match self { Self::Single => "single", Self::Branch => "branch", Self::Random => "random" }
    }
    pub fn parse(name: &str) -> Self {
        match name { "single" => Self::Single, "random" => Self::Random, _ => Self::Branch }
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Node {
    pub id: String,
    pub text: String,
    pub children: Vec<Node>,
    /// -1 left, 1 right, 0 decided by the layout.
    pub side: i8,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub done: bool,
    pub collapsed: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Doc {
    pub root: Node,
    pub layout: Layout,
    pub curve: bool,
    pub color_mode: ColorMode,
    pub color: String,
    pub title: String,
}

/// An identifier no other node has: time, process and a counter, mixed.
pub fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mix = |mut x: u64| {
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        x ^ (x >> 31)
    };
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_nanos() as u64);
    let count = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("n-{:016x}{:016x}", mix(time ^ ((std::process::id() as u64) << 32)), mix(count.wrapping_mul(0x9e3779b97f4a7c15) ^ time))
}

pub fn utf16_len(text: &str) -> usize { text.encode_utf16().count() }

impl Node {
    pub fn new(text: &str) -> Self { Self { id: new_id(), text: text.into(), ..Self::default() } }

    /// Calls `f` with every node, its parent and its depth, parents first.
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a Node, Option<&'a Node>, usize)) {
        fn go<'a>(n: &'a Node, p: Option<&'a Node>, d: usize, f: &mut dyn FnMut(&'a Node, Option<&'a Node>, usize)) {
            f(n, p, d);
            for c in &n.children { go(c, Some(n), d + 1, f); }
        }
        go(self, None, 0, f)
    }
    pub fn walk_mut(&mut self, f: &mut dyn FnMut(&mut Node)) {
        f(self);
        for c in &mut self.children { c.walk_mut(f); }
    }
    pub fn find(&self, id: &str) -> Option<&Node> {
        if self.id == id { return Some(self); }
        self.children.iter().find_map(|c| c.find(id))
    }
    pub fn find_mut(&mut self, id: &str) -> Option<&mut Node> {
        if self.id == id { return Some(self); }
        self.children.iter_mut().find_map(|c| c.find_mut(id))
    }
    pub fn parent_mut(&mut self, id: &str) -> Option<&mut Node> {
        if self.children.iter().any(|c| c.id == id) { return Some(self); }
        self.children.iter_mut().find_map(|c| c.parent_mut(id))
    }
    pub fn count(&self) -> usize { 1 + self.children.iter().map(Node::count).sum::<usize>() }
    pub fn height(&self) -> usize { self.children.iter().map(|c| c.height() + 1).max().unwrap_or(0) }

    fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("id".into(), json!(self.id));
        o.insert("text".into(), json!(self.text));
        o.insert("children".into(), Value::Array(self.children.iter().map(Node::to_json).collect()));
        if self.side != 0 { o.insert("side".into(), json!(if self.side < 0 { "left" } else { "right" })); }
        for (key, on) in [("bold", self.bold), ("italic", self.italic), ("underline", self.underline), ("done", self.done), ("collapsed", self.collapsed)] {
            if on { o.insert(key.into(), json!(true)); }
        }
        Value::Object(o)
    }
}

/// Where each node is, valid until the tree changes.
pub struct Index<'a> {
    pub by_id: HashMap<&'a str, &'a Node>,
    pub parents: HashMap<&'a str, &'a Node>,
    pub depths: HashMap<&'a str, usize>,
}
impl<'a> Index<'a> {
    pub fn new(root: &'a Node) -> Self {
        let mut index = Self { by_id: HashMap::new(), parents: HashMap::new(), depths: HashMap::new() };
        root.walk(&mut |n, p, d| {
            index.by_id.insert(&n.id, n);
            if let Some(p) = p { index.parents.insert(&n.id, p); }
            index.depths.insert(&n.id, d);
        });
        index
    }
    /// Keeps only those of `ids` without an ancestor among them, in their order.
    pub fn topmost(&self, ids: &[String]) -> Vec<String> {
        let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        ids.iter().filter(|id| {
            if !self.by_id.contains_key(id.as_str()) { return false; }
            let mut parent = self.parents.get(id.as_str());
            while let Some(p) = parent {
                if set.contains(p.id.as_str()) { return false; }
                parent = self.parents.get(p.id.as_str());
            }
            true
        }).cloned().collect()
    }
}

pub fn clean_title(title: &str) -> String {
    let title = title.replace(['\r', '\n'], " ");
    let mut used = 0;
    title.trim().chars().take_while(|c| { used += c.len_utf16(); used <= 120 }).collect()
}

pub fn valid_color(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl Doc {
    pub fn blank() -> Self {
        Self { root: Node::new(""), layout: Layout::Auto, curve: false, color_mode: ColorMode::Branch, color: "#6F90CF".into(), title: String::new() }
    }

    /// Applies the limits and gives nodes without a usable identifier a new one.
    pub fn check(&mut self) -> Result<(), String> {
        fn go(n: &mut Node, depth: usize, total: &mut usize, ids: &mut HashSet<String>) -> Result<(), String> {
            *total += 1;
            if *total > MAX_NODES || depth > MAX_DEPTH { return Err("导图超过限制：最多 10,000 个节点、100 层。".into()); }
            if utf16_len(&n.text) > MAX_TEXT { return Err("单个节点文字超过 20,000 字符，请拆分后导入。".into()); }
            if n.id.trim().is_empty() || utf16_len(&n.id) >= 150 || ids.contains(&n.id) { n.id = new_id(); }
            ids.insert(n.id.clone());
            n.children.iter_mut().try_for_each(|c| go(c, depth + 1, total, ids))
        }
        if !valid_color(&self.color) { self.color = "#6F90CF".into(); }
        self.title = clean_title(&self.title);
        go(&mut self.root, 0, &mut 0, &mut HashSet::new())
    }

    pub fn to_json(&self) -> String {
        let mut o = Map::new();
        o.insert("version".into(), json!(1));
        o.insert("root".into(), self.root.to_json());
        o.insert("layout".into(), json!(self.layout.name()));
        o.insert("line".into(), json!(if self.curve { "curve" } else { "rounded" }));
        o.insert("colorMode".into(), json!(self.color_mode.name()));
        o.insert("color".into(), json!(self.color));
        if !self.title.is_empty() { o.insert("title".into(), json!(self.title)); }
        Value::Object(o).to_string()
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let value = parse_json(text)?;
        fn read(v: &Value, depth: usize) -> Result<Node, String> {
            if depth > MAX_DEPTH { return Err("导图超过限制：最多 10,000 个节点、100 层。".into()); }
            let o = v.as_object().ok_or("节点数据无效。")?;
            let text = match o.get("text") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(s)) => s.clone(),
                _ => return Err("节点文字必须是字符串。".into()),
            };
            let children = match o.get("children") {
                None | Some(Value::Null) => vec![],
                Some(Value::Array(a)) => a.iter().map(|c| read(c, depth + 1)).collect::<Result<_, _>>()?,
                _ => return Err("子节点列表无效。".into()),
            };
            let on = |key: &str| o.get(key) == Some(&Value::Bool(true));
            Ok(Node {
                id: o.get("id").and_then(Value::as_str).unwrap_or("").into(), text, children,
                side: match o.get("side").and_then(Value::as_str) { Some("left") => -1, Some("right") => 1, _ => 0 },
                bold: on("bold"), italic: on("italic"), underline: on("underline"), done: on("done"), collapsed: on("collapsed"),
            })
        }
        let root = value.get("root").filter(|r| r.is_object()).ok_or("不是有效的 MindLite 文档。")?;
        if !matches!(value.get("version"), None | Some(Value::Null)) && value["version"].as_f64() != Some(1.0) {
            return Err("此文档版本暂不受支持。".into());
        }
        let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or("");
        let mut doc = Self {
            root: read(root, 0)?, layout: Layout::parse(text("layout")), curve: text("line") == "curve",
            color_mode: ColorMode::parse(text("colorMode")), color: text("color").into(), title: text("title").into(),
        };
        doc.check()?;
        Ok(doc)
    }
}

/// Parses JSON of any depth a valid document can have, refusing what would exhaust the stack.
pub fn parse_json(text: &str) -> Result<Value, String> {
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for b in text.bytes() {
        if quoted {
            if escaped { escaped = false } else if b == b'\\' { escaped = true } else if b == b'"' { quoted = false }
        } else {
            match b {
                b'"' => quoted = true,
                b'{' | b'[' => { depth += 1; if depth > 2 * MAX_DEPTH + 20 { return Err("内容层级过深。".into()); } }
                b'}' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    let mut reader = serde_json::Deserializer::from_str(text);
    reader.disable_recursion_limit();
    let value = serde::Deserialize::deserialize(&mut reader).map_err(|e| e.to_string())?;
    reader.end().map_err(|e| e.to_string())?;
    Ok(value)
}

/// The open document with its undo history.
pub struct Store {
    pub doc: Doc,
    past: Vec<String>,
    future: Vec<String>,
    snapshot: String,
    saved: String,
    /// Goes up with every change, undo and redo.
    pub revision: u64,
}
impl Store {
    pub fn new(doc: Doc) -> Self {
        let snapshot = doc.to_json();
        Self { doc, past: vec![], future: vec![], saved: snapshot.clone(), snapshot, revision: 0 }
    }
    /// Records what the caller changed in `doc` as one step.
    pub fn commit(&mut self) -> bool {
        let now = self.doc.to_json();
        if now == self.snapshot { return false; }
        self.past.push(std::mem::replace(&mut self.snapshot, now));
        self.future.clear();
        self.revision += 1;
        self.trim();
        true
    }
    fn trim(&mut self) {
        let mut size: usize = self.past.iter().chain(&self.future).map(String::len).sum();
        while self.past.len() > 1 && (self.past.len() > 100 || size > HISTORY) { size -= self.past.remove(0).len(); }
    }
    fn step(&mut self, back: bool) -> bool {
        let (from, to) = if back { (&mut self.past, &mut self.future) } else { (&mut self.future, &mut self.past) };
        let Some(snapshot) = from.pop() else { return false };
        let Ok(doc) = Doc::from_json(&snapshot) else { return false };
        to.push(std::mem::replace(&mut self.snapshot, snapshot));
        self.doc = doc;
        self.revision += 1;
        self.trim();
        true
    }
    pub fn undo(&mut self) -> bool { self.step(true) }
    pub fn redo(&mut self) -> bool { self.step(false) }
    pub fn can_undo(&self) -> bool { !self.past.is_empty() }
    pub fn can_redo(&self) -> bool { !self.future.is_empty() }
    pub fn snapshot(&self) -> &str { &self.snapshot }
    pub fn mark_saved(&mut self, snapshot: String) { self.saved = snapshot; }
    /// For a document without a file of its own: it counts as unsaved.
    pub fn mark_unsaved(&mut self) { self.saved.clear(); }
    pub fn dirty(&self) -> bool { self.saved != self.snapshot }
}