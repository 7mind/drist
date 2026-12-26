//! A small notation for hand-written models.

use super::super::Solution;
use super::conformance::{
    Bind, BindKind, Model, NamedActivation, NamedPoint, Translation, upstream_view,
};

pub fn pts(s: &str) -> Vec<NamedPoint> {
    s.split_whitespace()
        .map(|p| {
            let (axis, value) = p.split_once(':').unwrap_or((p, ""));
            NamedPoint {
                axis: axis.to_string(),
                value: value.to_string(),
            }
        })
        .collect()
}

pub fn act(s: &str) -> NamedActivation {
    pts(s).into_iter().map(|p| (p.axis, p.value)).collect()
}

fn bind(id: &str, kind: BindKind, key: &str, tags: &str, deps: &[&str]) -> Bind {
    Bind {
        id: id.to_string(),
        kind,
        key: key.to_string(),
        tags: pts(tags),
        deps: deps.iter().map(|d| d.to_string()).collect(),
        weak: None,
        reference: None,
    }
}

pub fn def(id: &str, key: &str, tags: &str, deps: &[&str]) -> Bind {
    bind(id, BindKind::Plain, key, tags, deps)
}

pub fn mutator(id: &str, key: &str, tags: &str, deps: &[&str]) -> Bind {
    bind(id, BindKind::Mutator, key, tags, deps)
}

pub fn elem(id: &str, set: &str, tags: &str, deps: &[&str]) -> Bind {
    bind(id, BindKind::SetElement, set, tags, deps)
}

fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

/// A model whose axes have exactly the choices its bindings mention.
pub fn model(roots: &str, sets: &str, binds: Vec<Bind>) -> Model {
    Model::new("m", words(roots), words(sets), binds)
}

/// Translates the model and solves it under the activation. A choice that the bindings do not
/// mention is still a choice of the axis: it is declared first.
pub fn solve(m: &mut Model, a: &NamedActivation) -> (Translation, Solution) {
    for (axis, value) in a {
        if m.axes.contains_key(axis) {
            m.declare(axis, &[value]);
        }
    }
    let tr = m.translate().expect("the model translates");
    let sa = tr.activation(a).expect("the activation fits the model");
    let sol = tr.compiled.solve(&sa).expect("the activation is valid");
    (tr, sol)
}

/// A solution, compactly: "FAIL" or the selections, sets and unbound keys in sorted order.
pub fn render(m: &Model, tr: &Translation, sol: &Solution) -> String {
    let view = upstream_view(m, tr, sol);
    if view == "ERR" {
        return "FAIL".to_string();
    }
    let mut parts = Vec::new();
    for section in view.trim_start_matches("OK ").split_whitespace() {
        let (name, body) = section.split_once('=').expect("a section has a name");
        if body.is_empty() {
            continue;
        }
        let imports = name == "imports";
        for item in body.split(if imports { ',' } else { ';' }) {
            parts.push(if imports {
                format!("import:{item}")
            } else {
                item.to_string()
            });
        }
    }
    parts.sort();
    parts.join(" ")
}
