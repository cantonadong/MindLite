//! Compares this crate with the JavaScript of version 1.1.2. PARITY_JSON names the cases that
//! tools/parity.js wrote; without it the tests pass without checking anything.
use mindlite_core::{formats, layout::*, model::*};
use serde_json::Value;
use std::collections::HashSet;

fn advances(line: &str, s: Style) -> Vec<f64> {
    let font = if s.root { 19.0 } else { 14.0 };
    line.chars().map(|c| if c as u32 > 255 { font } else { font * 0.5 } + if s.bold { 0.25 } else { 0.0 }).collect()
}
fn sized(n: &Node, root: bool) -> Size { size(n, root, &advances) }
fn cases() -> Option<Value> { Some(parse_json(&std::fs::read_to_string(std::env::var_os("PARITY_JSON")?).unwrap()).unwrap()) }
fn same(p: &Placed, v: &Value) -> bool {
    p.id == v["id"].as_str().unwrap() && p.parent.as_deref() == v["parentId"].as_str() && p.x == v["x"].as_f64().unwrap() && p.y == v["y"].as_f64().unwrap()
        && p.width == v["width"].as_f64().unwrap() && p.height == v["height"].as_f64().unwrap() && p.branch as i64 == v["branchIndex"].as_i64().unwrap() && p.side == v["side"].as_f64().unwrap()
        && p.lines.iter().map(String::as_str).eq(v["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()))
}
fn placed(v: &Value) -> Placed {
    Placed { id: v["id"].as_str().unwrap().into(), parent: v["parentId"].as_str().map(Into::into), x: v["x"].as_f64().unwrap(), y: v["y"].as_f64().unwrap(), width: v["width"].as_f64().unwrap(), height: v["height"].as_f64().unwrap(),
        branch: v["branchIndex"].as_i64().unwrap() as i32, side: v["side"].as_f64().unwrap(), lines: vec![] }
}

#[test]
fn documents_match() {
    let Some(cases) = cases() else { return };
    let mut previews = 0;
    for (i, case) in cases["docs"].as_array().unwrap().iter().enumerate() {
        let doc = Doc::from_json(&case["doc"].to_string()).unwrap();
        assert_eq!(parse_json(&doc.to_json()).unwrap(), case["doc"], "json {i}");
        let nodes = layout_tree(&doc.root, doc.layout, &mut sized);
        let wanted = case["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), wanted.len(), "node count {i}");
        for (p, v) in nodes.iter().zip(wanted) { assert!(same(p, v), "layout {i}: {p:?} / {v}"); }
        let mm = formats::to_mm(&doc, &mut sized).unwrap();
        assert_eq!(mm, case["mm"].as_str().unwrap(), "mm {i}");
        assert_eq!(formats::svg(&doc, &mut sized).unwrap().text, case["svg"].as_str().unwrap(), "svg {i}");
        let back = formats::from_mm(&mm).unwrap();
        assert!(!back.requires_copy);
        assert_eq!(back.doc, doc, "round trip {i}");
        for v in case["previews"].as_array().unwrap() {
            let list = |key: &str| v[key].as_array().unwrap().iter().map(placed).collect::<Vec<_>>();
            let ids: HashSet<String> = v["ids"].as_array().unwrap().iter().map(|s| s.as_str().unwrap().into()).collect();
            let placement = match v["placement"].as_str().unwrap() { "child" => Placement::Child, "before" => Placement::Before, _ => Placement::After };
            let original: Vec<_> = nodes.iter().map(|n| Placed { lines: vec![], ..n.clone() }).collect();
            let got = insertion_preview(&list("moving"), &original, &ids, v["target"].as_str().unwrap(), doc.layout == Layout::Down, placement, v["anchor"].as_f64().unwrap());
            assert_eq!(got.incoming, list("incoming"), "incoming {i}");
            let displaced = list("displaced");
            assert_eq!(got.displaced.len(), displaced.len(), "displaced count {i}");
            for d in displaced { assert_eq!(got.displaced[&d.id], d, "displaced {i}"); }
            previews += 1;
        }
    }
    println!("{} documents, {previews} previews", cases["docs"].as_array().unwrap().len());
}

#[test]
fn freemind_files_match() {
    let Some(cases) = cases() else { return };
    for case in cases["files"].as_array().unwrap() {
        let xml = case["xml"].as_str().unwrap();
        match (formats::parse(xml, "mm"), case["error"].as_str()) {
            (Err(e), Some(wanted)) => assert_eq!(e, wanted, "{xml}"),
            (Ok(o), None) => {
                assert_eq!(parse_json(&o.doc.to_json()).unwrap(), case["doc"], "{xml}");
                assert_eq!(o.requires_copy, case["copy"].as_bool().unwrap(), "{xml}");
            }
            (got, wanted) => panic!("{xml}: {:?} / {wanted:?}", got.map(|o| o.doc)),
        }
    }
}

#[test]
fn old_flowchart_is_found() {
    let (Some(dir), Some(wanted)) = (std::env::var_os("LEGACY_WEBVIEW"), std::env::var("LEGACY_NODES").ok()) else { return };
    let text = mindlite_core::legacy::flowchart(dir.as_ref()).expect("flowchart");
    assert_eq!(parse_json(&text).unwrap()["nodes"].as_array().unwrap().len().to_string(), wanted);
}

#[test]
fn deep_and_broken_input_is_refused() {
    assert!(Doc::from_json(&"[".repeat(1_000_000)).is_err());
    assert!(Doc::from_json("{\"root\":{\"children\":5}}").is_err());
    let mut doc = Doc::blank();
    let mut at = &mut doc.root;
    for _ in 0..100 { at.children.push(Node::new("x")); at = &mut at.children[0]; }
    assert!(Doc::from_json(&doc.to_json()).is_ok());
}

#[test]
fn history_steps() {
    let mut s = Store::new(Doc::blank());
    s.doc.root.text = "a".into();
    assert!(s.commit() && s.dirty() && !s.commit());
    assert!(s.undo() && !s.dirty() && s.doc.root.text.is_empty() && !s.undo());
    assert!(s.redo() && s.doc.root.text == "a" && !s.redo());
}