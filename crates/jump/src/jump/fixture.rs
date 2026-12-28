//! A sway tree for tests, with every field `swayipc` requires.

use serde_json::{Value, json};
use swayipc::Node;

pub fn rect() -> Value {
    json!({"x": 0, "y": 0, "width": 1440, "height": 900})
}

/// A node with every field `swayipc` requires, overridden by `extra`.
pub fn node(extra: Value) -> Value {
    let mut base = json!({
        "id": 0, "type": "con", "focus": [], "nodes": [], "floating_nodes": [],
        "border": "none", "current_border_width": 0, "layout": "none",
        "orientation": "none", "percent": null, "rect": rect(),
        "window_rect": rect(), "deco_rect": rect(), "geometry": rect(),
        "urgent": false, "focused": false, "marks": [], "sticky": false,
        "fullscreen_mode": 0,
    });
    if let (Value::Object(b), Value::Object(e)) = (&mut base, extra) {
        for (k, v) in e {
            b.insert(k, v);
        }
    }
    base
}

/// One output, with its workspaces and its MRU order over them.
pub fn output(id: i64, name: &str, focus: Vec<i64>, workspaces: Vec<Value>) -> Value {
    node(json!({
        "id": id, "type": "output", "name": name,
        "focus": focus, "nodes": workspaces,
    }))
}

pub fn tree(focus: Vec<i64>, outputs: Vec<Value>) -> Node {
    let root = node(json!({
        "id": 1, "type": "root", "name": "root",
        "focus": focus, "nodes": outputs,
    }));
    serde_json::from_value(root).expect("fixture tree must deserialize")
}
