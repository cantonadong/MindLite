use crate::layout::{bounds, branch_sides, layout_tree, path, Placed, Seg, Size};
use crate::model::{ColorMode, Doc, Index, Layout, Node, MAX_DEPTH, MAX_NODES};
use std::collections::HashMap;
use std::fmt::Write;

pub const COLORS: [&str; 24] = ["#E45B4A", "#F58B36", "#F6C65B", "#9BCF9B", "#398963", "#5DBCB2", "#67B9D7", "#6F90CF", "#A99AD8", "#D992B3", "#FFF2D4", "#30333B", "#C94F64", "#E9A38B", "#D7A744", "#B7C77A", "#77A88D", "#368C8D", "#4A97B8", "#536CA8", "#8A79B5", "#B884A5", "#D8C5A7", "#81909D"];
pub const COLOR_NAMES: [&str; 24] = ["珊瑚红", "活力橙", "暖黄色", "浅绿色", "森林绿", "青绿色", "湖蓝色", "柔和蓝", "薰衣草紫", "玫瑰粉", "奶油白", "深炭灰", "蔷薇红", "蜜桃粉", "琥珀金", "橄榄绿", "鼠尾草", "孔雀青", "海湾蓝", "靛青蓝", "鸢尾紫", "烟玫紫", "燕麦棕", "雾石灰"];
pub const CHECK_CIRCLE: &str = "m8 12 3 3 5-6M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0";
const MAX_FILE: usize = 20 * 1024 * 1024;

pub struct Opened {
    pub doc: Doc,
    /// The file holds something that saving would lose, so only a copy may be edited.
    pub requires_copy: bool,
}

pub fn parse(content: &str, extension: &str) -> Result<Opened, String> {
    if content.len() > MAX_FILE { return Err("文件过大，最大支持 20 MB。".into()); }
    let content = content.trim_start_matches('\u{feff}');
    if extension.eq_ignore_ascii_case("mm") || content.trim_start().starts_with('<') { return from_mm(content); }
    Ok(Opened { doc: Doc::from_json(content).map_err(|e| format!("打开失败：{e}"))?, requires_copy: false })
}

fn all_text(n: roxmltree::Node) -> String { n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect() }

pub fn from_mm(xml: &str) -> Result<Opened, String> {
    let upper = xml.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") { return Err("为保护本地文件，暂不接受包含 DTD 或实体声明的 XML。".into()); }
    let dom = roxmltree::Document::parse(xml).map_err(|_| "FreeMind XML 格式不正确。")?;
    let map = dom.root_element();
    if map.tag_name().name() != "map" { return Err("不是有效的 FreeMind 文件。".into()); }
    let root = map.children().find(|c| c.has_tag_name("node")).ok_or("文件没有中心节点。")?;
    let own_layout = map.attribute("ML_LAYOUT");

    fn read(el: roxmltree::Node, depth: usize, foreign: bool, total: &mut usize) -> Result<Node, String> {
        *total += 1;
        if *total > MAX_NODES || depth > MAX_DEPTH { return Err("导图超过限制：最多 10,000 个节点、100 层。".into()); }
        let kids = || el.children().filter(|c| c.is_element());
        let yes = |key: &str| el.attribute(key) == Some("true");
        let font = kids().find(|c| c.has_tag_name("font"));
        let text = match el.attribute("TEXT") {
            Some(text) => text.to_owned(),
            None => match kids().find(|c| c.has_tag_name("richcontent") && c.attribute("TYPE") == Some("NODE")) {
                None => String::new(),
                Some(rich) => match rich.descendants().skip(1).find(|d| d.tag_name().name() == "body") {
                    None => all_text(rich),
                    Some(body) => {
                        let rows: Vec<String> = body.descendants().skip(1).filter(|d| d.tag_name().name() == "p").map(all_text).collect();
                        let text = rows.join("\n");
                        if text.is_empty() { all_text(body) } else { text }
                    }
                },
            },
        };
        let mut n = Node::new(&text);
        if let Some(id) = el.attribute("ID").filter(|id| !id.is_empty()) { n.id = id.into(); }
        if depth == 1 {
            let side = el.attribute("ML_SIDE").filter(|s| !s.is_empty()).or(if foreign { el.attribute("POSITION") } else { None });
            n.side = match side { Some("left") => -1, Some("right") => 1, _ => 0 };
        }
        let styled = |key: &str| font.and_then(|f| f.attribute(key)) == Some("true");
        n.bold = styled("BOLD");
        n.italic = styled("ITALIC");
        n.underline = yes("ML_UNDERLINE");
        n.done = yes("ML_DONE") || kids().any(|c| c.has_tag_name("icon") && c.attribute("BUILTIN") == Some("button_ok"));
        n.collapsed = yes("FOLDED");
        n.children = kids().filter(|c| c.has_tag_name("node")).map(|c| read(c, depth + 1, foreign, total)).collect::<Result<_, _>>()?;
        Ok(n)
    }
    let positions: Vec<Option<&str>> = root.children().filter(|c| c.has_tag_name("node")).map(|c| c.attribute("POSITION")).collect();
    let value = |key: &str| map.attribute(key).unwrap_or("");
    let mut doc = Doc {
        root: read(root, 0, own_layout.is_none(), &mut 0)?,
        layout: match own_layout.filter(|l| !l.is_empty()) {
            Some(name) => Layout::parse(name),
            None if !positions.is_empty() && positions.iter().all(|p| *p == Some("left")) => Layout::Left,
            None if positions.contains(&Some("left")) => Layout::Both,
            None => Layout::Right,
        },
        curve: value("ML_LINE") == "curve",
        color_mode: ColorMode::parse(value("ML_COLOR_MODE")),
        color: value("ML_COLOR").into(),
        title: value("ML_TITLE").into(),
    };
    doc.check()?;
    let requires_copy = map.descendants().filter(|e| e.is_element()).any(|e| {
        let allowed: &[&str] = match e.tag_name().name() {
            "map" => &["version", "ML_TITLE", "ML_LAYOUT", "ML_LINE", "ML_COLOR_MODE", "ML_COLOR"],
            "node" => &["TEXT", "ID", "POSITION", "FOLDED", "ML_SIDE", "ML_UNDERLINE", "ML_DONE", "ML_X", "ML_Y"],
            "font" => &["NAME", "SIZE", "BOLD", "ITALIC"],
            "icon" => &["BUILTIN"],
            _ => return true,
        };
        e.tag_name().namespace().is_some()
            || e.namespaces().any(|n| n.name() != Some("xml"))
            || e.attributes().any(|a| a.namespace().is_some() || !allowed.contains(&a.name()))
            || (e.has_tag_name("icon") && e.attribute("BUILTIN") != Some("button_ok"))
            || (e.has_tag_name("font") && (e.attribute("SIZE").is_some_and(|s| s != "14") || e.attribute("NAME").is_some_and(|s| s != "SansSerif")))
    });
    Ok(Opened { doc, requires_copy })
}

pub fn escape(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => return Err(format!("文字包含 FreeMind/XML 不支持的字符 U+{:04X}，请删除后再保存。", c as u32)),
            _ => out.push(c),
        }
    }
    Ok(out)
}

pub fn to_mm(doc: &Doc, size: &mut dyn FnMut(&Node, bool) -> Size) -> Result<String, String> {
    let attr = |text: &str| Ok::<_, String>(escape(text)?.replace('\t', "&#9;").replace('\n', "&#10;").replace('\r', "&#13;"));
    let sides = branch_sides(doc, size);
    fn write(n: &Node, depth: usize, sides: &HashMap<String, f64>, attr: &dyn Fn(&str) -> Result<String, String>, out: &mut String) -> Result<(), String> {
        let (outer, inner) = ("  ".repeat(depth + 1), "  ".repeat(depth + 2));
        let _ = write!(out, "{outer}<node TEXT=\"{}\" ID=\"{}\"", attr(&n.text)?, attr(&n.id)?);
        if depth == 1 { let _ = write!(out, " POSITION=\"{}\"", if sides.get(&n.id) == Some(&-1.0) { "left" } else { "right" }); }
        if n.side != 0 { let _ = write!(out, " ML_SIDE=\"{}\"", if n.side < 0 { "left" } else { "right" }); }
        if n.collapsed { out.push_str(" FOLDED=\"true\""); }
        if n.underline { out.push_str(" ML_UNDERLINE=\"true\""); }
        if n.done { out.push_str(" ML_DONE=\"true\""); }
        let _ = write!(out, ">\n{inner}<font NAME=\"SansSerif\" SIZE=\"14\" BOLD=\"{}\" ITALIC=\"{}\"/>\n", n.bold, n.italic);
        if n.done { let _ = write!(out, "{inner}<icon BUILTIN=\"button_ok\"/>\n"); }
        for c in &n.children { write(c, depth + 1, sides, attr, out)?; }
        let _ = write!(out, "{outer}</node>\n");
        Ok(())
    }
    let mut out = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<map version=\"1.0.1\" ML_TITLE=\"{}\" ML_LAYOUT=\"{}\" ML_LINE=\"{}\" ML_COLOR_MODE=\"{}\" ML_COLOR=\"{}\">\n",
        attr(&doc.title)?, doc.layout.name(), if doc.curve { "curve" } else { "rounded" }, doc.color_mode.name(), doc.color);
    write(&doc.root, 0, &sides, &attr, &mut out)?;
    out.push_str("</map>\n");
    Ok(out)
}

/// The colour of every node: shuffled decks that use each colour once per round and always come out the same.
pub fn colors(doc: &Doc) -> HashMap<String, String> {
    struct Deck { state: u32, cards: Vec<&'static str>, cursor: usize, previous: String }
    impl Deck {
        fn random(&mut self) -> f64 {
            self.state ^= self.state << 13;
            self.state ^= self.state >> 17;
            self.state ^= self.state << 5;
            self.state as f64 / 4294967296.0
        }
        fn next(&mut self) -> String {
            if self.cursor == self.cards.len() {
                self.cards = COLORS.to_vec();
                self.cursor = 0;
                for i in (1..self.cards.len()).rev() {
                    let j = (self.random() * (i + 1) as f64) as usize;
                    self.cards.swap(i, j);
                }
                if self.cards[0].eq_ignore_ascii_case(&self.previous) { self.cards.swap(0, 1); }
            }
            self.previous = self.cards[self.cursor].into();
            self.cursor += 1;
            self.previous.clone()
        }
    }
    let mut seed = 2166136261u32;
    for c in format!("{}|{}|{}", doc.root.id, doc.color_mode.name(), doc.color.to_uppercase()).chars() {
        seed = (seed ^ c.encode_utf16(&mut [0; 2])[0] as u32).wrapping_mul(16777619);
    }
    let mut deck = Deck { state: if seed == 0 { 0x9e3779b9 } else { seed }, cards: vec![], cursor: 0, previous: doc.color.clone() };
    let mut out = HashMap::from([(doc.root.id.clone(), doc.color.clone())]);
    fn visit(n: &Node, top: bool, inherited: &str, mode: ColorMode, base: &str, deck: &mut Deck, out: &mut HashMap<String, String>) {
        for c in &n.children {
            let color = match mode {
                ColorMode::Single => base.to_owned(),
                ColorMode::Branch if !top => inherited.to_owned(),
                _ => deck.next(),
            };
            out.insert(c.id.clone(), color.clone());
            visit(c, false, &color, mode, base, deck, out);
        }
    }
    visit(&doc.root, true, &doc.color, doc.color_mode, &doc.color, &mut deck, &mut out);
    out
}

pub fn rgb(hex: &str) -> [f64; 3] {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    [16, 8, 0].map(|s| (v >> s & 255) as f64 / 255.0)
}

/// The text colour that reads best on `hex`.
pub fn ink(hex: &str) -> &'static str {
    let [r, g, b] = rgb(hex).map(|c| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) });
    if r * 0.2126 + g * 0.7152 + b * 0.0722 > 0.2 { "#111827" } else { "#FFFFFF" }
}

pub fn path_data(path: &[Seg]) -> String {
    let mut out = String::new();
    for seg in path {
        let _ = match *seg {
            Seg::Move(x, y) => write!(out, "M{} {}", num(x), num(y)),
            Seg::Line(x, y) => write!(out, "L{} {}", num(x), num(y)),
            Seg::Horizontal(x) => write!(out, "H{}", num(x)),
            Seg::Vertical(y) => write!(out, "V{}", num(y)),
            Seg::Quad(a, b, x, y) => write!(out, "Q{} {} {} {}", num(a), num(b), num(x), num(y)),
            Seg::Cubic(a, b, c, d, x, y) => write!(out, "C{} {} {} {} {} {}", num(a), num(b), num(c), num(d), num(x), num(y)),
        };
    }
    out
}

fn num(v: f64) -> String { if v == 0.0 { "0".into() } else { v.to_string() } }

pub struct Svg { pub text: String, pub width: f64, pub height: f64 }

pub fn svg(doc: &Doc, size: &mut dyn FnMut(&Node, bool) -> Size) -> Result<Svg, String> {
    let nodes = layout_tree(&doc.root, doc.layout, size);
    let (b, colors, index, down) = (bounds(&nodes), colors(doc), Index::new(&doc.root), doc.layout == Layout::Down);
    let (width, height) = ((b.right - b.left).ceil(), (b.bottom - b.top).ceil());
    let by_id: HashMap<&str, &Placed> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let view = format!("{} {} {} {}", num(b.left), num(b.top), num(width), num(height));
    let mut out = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{0}\" height=\"{1}\" viewBox=\"{view}\"><rect x=\"{2}\" y=\"{3}\" width=\"{0}\" height=\"{1}\" fill=\"white\"/>", num(width), num(height), num(b.left), num(b.top));
    for n in &nodes {
        let Some(parent) = n.parent.as_deref().and_then(|p| by_id.get(p)) else { continue };
        let _ = write!(out, "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"2.6\"/>", path_data(&path(parent, n, down, doc.curve)), colors[&n.id]);
    }
    for p in &nodes {
        let (n, c, root) = (index.by_id[p.id.as_str()], &colors[&p.id], p.parent.is_none());
        let font = if root { 19.0 } else { 14.0 };
        let line = font * 1.5;
        let _ = write!(out, "<g opacity=\"{}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"{}\" stroke=\"{c}\" stroke-opacity=\"{}\" stroke-width=\"2\"/>",
            if n.done { "0.78" } else { "1" }, num(p.left()), num(p.top()), num(p.width), num(p.height), if root { 12 } else { 9 }, if root { c } else { "#f2f4f7" }, if root { "1" } else { "0.55" });
        if n.done {
            let size = if root { 22.0 } else { 18.0 };
            let _ = write!(out, "<g transform=\"translate({} {}) scale({})\" fill=\"none\" stroke=\"{}\" stroke-width=\"1.7\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"{CHECK_CIRCLE}\"/></g>",
                num(p.left() + if root { 26.0 } else { 18.0 }), num(p.y - size / 2.0), num(size / 24.0), if root { ink(c) } else { "#398963" });
        }
        let x = num(p.x + if !n.done { 0.0 } else if root { 15.0 } else { 13.0 });
        let decoration = [(n.underline, "underline"), (n.done, "line-through")].iter().filter(|d| d.0).map(|d| d.1).collect::<Vec<_>>().join(" ");
        let _ = write!(out, "<text x=\"{x}\" y=\"{}\" text-anchor=\"middle\" font-family=\"Segoe UI,Microsoft YaHei UI,sans-serif\" font-size=\"{font}\" font-weight=\"{}\" font-style=\"{}\" text-decoration=\"{decoration}\" fill=\"{}\">",
            num(p.y - (p.lines.len() as f64 - 1.0) * line / 2.0 + font * 0.35), if n.bold { 700 } else if root { 550 } else { 400 }, if n.italic { "italic" } else { "normal" }, if root { ink(c) } else { "#374151" });
        for (i, row) in p.lines.iter().enumerate() { let _ = write!(out, "<tspan x=\"{x}\" dy=\"{}\">{}</tspan>", if i == 0 { 0.0 } else { line }, escape(row)?); }
        out.push_str("</text>");
        if n.collapsed && !n.children.is_empty() {
            let side = if !root { p.side } else if doc.layout == Layout::Left { -1.0 } else { 1.0 };
            let (x, y) = if down { (p.x, p.y + p.height / 2.0 + 16.0) } else { (p.x + side * (p.width / 2.0 + 16.0), p.y) };
            let _ = write!(out, "<circle cx=\"{}\" cy=\"{}\" r=\"9.5\" fill=\"white\" stroke=\"{c}\" stroke-width=\"2\"/><path d=\"M{} {}H{}M{} {}V{}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"2\" stroke-linecap=\"round\"/>",
                num(x), num(y), num(x - 4.0), num(y), num(x + 4.0), num(x), num(y - 4.0), num(y + 4.0));
        }
        out.push_str("</g>");
    }
    out.push_str("</svg>");
    Ok(Svg { text: out, width, height })
}