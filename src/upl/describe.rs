// describe.rs
//
// Machine-readable description of a parsed UPL prompt, used by
// `upl describe <prompt> --json` and by tools that embed `upl` (for example
// a flow engine that needs to render a parameter form or type-check the
// values it is about to pass to `build-from-json`).
//
// The description is a plain serde-serialisable structure: metadata, the
// parameter declarations in declaration order (recursively for `ofields`),
// the list of collectible top-level parameters, and the root variables the
// body references without declaring (RFC §9 step 5 allows those; a value must
// then be supplied at render time).

use std::collections::BTreeSet;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::parser::{CondExpr, Node, Prompt, VariableDefinition, VariableType, VariableValue};

/// Top-level description of a prompt.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PromptDescription {
    pub name: String,
    pub title: Option<String>,
    pub desc: Option<String>,
    pub source: Option<String>,
    /// sha256 (hex) of the prompt file content the description was built from.
    pub sha256: String,
    /// Parameter declarations in declaration order (including `object_shape`
    /// type definitions, flagged by their `type`).
    pub params: Vec<ParamDescription>,
    /// Names of the top-level parameters that are collected at build time
    /// (everything except `object_shape` definitions), in declaration order.
    pub collectible: Vec<String>,
    /// Uppercase root variable names referenced in the body (placeholders,
    /// ternary branches, loop lists, conditions) that are not declared in
    /// `params`. Their values must be supplied programmatically.
    pub body_refs: Vec<String>,
}

/// One parameter (or object field) declaration.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ParamDescription {
    pub name: String,
    #[serde(rename = "type")]
    pub r#type: String,
    /// Element type for `list` / `option_single` / `option_multi`: a built-in
    /// type name, or the name of the referenced `object_shape`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etype: Option<String>,
    /// For `object` declared as `type: <object_shape>`: the shape name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    /// Declared default (`def:`) in the JSON mapping used by `build-from-json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub def: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opts: Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Build-time exclude condition, printed back in RFC §5 syntax.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude_condition: Option<String>,
    /// Field declarations for `object`, `object_shape`, and list/option
    /// variables with an inline `etype: object`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ofields: Option<Vec<ParamDescription>>,
}

/// Build the description of `prompt`. `content` is the raw file text and is
/// only used to compute the sha256.
pub fn describe(prompt: &Prompt, content: &str) -> PromptDescription {
    let sha256 = {
        let mut hasher = Sha256::new();
        hasher.update(content.as_bytes());
        format!("{:x}", hasher.finalize())
    };

    let params: Vec<ParamDescription> = prompt
        .variable_definitions
        .iter()
        .map(|(name, def)| describe_definition(prompt, name, name, def))
        .collect();

    let collectible = prompt
        .variable_definitions
        .iter()
        .filter(|(_, def)| def.r#type != VariableType::ObjectShape)
        .map(|(name, _)| name.clone())
        .collect();

    PromptDescription {
        name: prompt.name.clone(),
        title: prompt.title.clone(),
        desc: prompt.desc.clone(),
        source: prompt.source.clone(),
        sha256,
        params,
        collectible,
        body_refs: body_root_refs(prompt),
    }
}

fn describe_definition(
    prompt: &Prompt,
    path: &str,
    name: &str,
    def: &VariableDefinition,
) -> ParamDescription {
    // Defaults are stored by dotted path (`materials.preferred_language`),
    // for top-level variables and nested fields alike.
    let default = super::parser::lookup_default(&prompt.variable_defaults, path);
    let def_value = default.as_ref().map(value_to_json);

    let etype = match (&def.element_ref, def.element_type) {
        (Some(reference), _) => Some(reference.clone()),
        (None, Some(t)) => Some(type_name(t).to_string()),
        // RFC §3: `etype` is optional for option_single and defaults to string.
        (None, None) if def.r#type == VariableType::OptionSingle => Some("string".to_string()),
        (None, None) => None,
    };

    let ofields = def.ofields_definitions.as_ref().map(|fields| {
        fields
            .iter()
            .map(|(fname, fdef)| describe_definition(prompt, &format!("{path}.{fname}"), fname, fdef))
            .collect::<Vec<_>>()
    });

    ParamDescription {
        name: name.to_string(),
        r#type: type_name(def.r#type).to_string(),
        etype,
        type_ref: def.type_ref.clone(),
        desc: def.desc.clone(),
        def: def_value,
        opts: def
            .options
            .as_ref()
            .map(|opts| opts.iter().map(value_to_json).collect()),
        label: def.label.clone(),
        exclude_condition: def.exclude_condition.as_ref().map(cond_to_string),
        ofields,
    }
}

/// RFC §3.1 lowercase type names.
pub fn type_name(t: VariableType) -> &'static str {
    match t {
        VariableType::String => "string",
        VariableType::LongString => "long_string",
        VariableType::Number => "number",
        VariableType::Boolean => "boolean",
        VariableType::List => "list",
        VariableType::Object => "object",
        VariableType::ObjectShape => "object_shape",
        VariableType::OptionSingle => "option_single",
        VariableType::OptionMulti => "option_multi",
    }
}

/// Convert a UPL value to the JSON shape accepted by `build-from-json`.
/// Integer-valued numbers are emitted as JSON integers so that `3` does not
/// round-trip as `3.0`.
pub fn value_to_json(v: &VariableValue) -> serde_json::Value {
    use serde_json::Value as J;
    match v {
        VariableValue::String(s) | VariableValue::LongString(s) => J::String(s.clone()),
        VariableValue::Number(n) => {
            if n.fract() == 0.0 && n.is_finite() && n.abs() < 9.007_199_254_740_992e15 {
                J::from(*n as i64)
            } else {
                serde_json::Number::from_f64(*n).map(J::Number).unwrap_or(J::Null)
            }
        }
        VariableValue::Boolean(b) => J::Bool(*b),
        VariableValue::List(items) => J::Array(items.iter().map(value_to_json).collect()),
        VariableValue::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, val) in map.iter() {
                out.insert(k.clone(), value_to_json(val));
            }
            J::Object(out)
        }
    }
}

/// Print a condition AST back in RFC §5 syntax. Binary operators are fully
/// parenthesised so the output re-parses to the same tree regardless of
/// precedence.
pub fn cond_to_string(e: &CondExpr) -> String {
    match e {
        CondExpr::Literal(v) => literal_to_string(v),
        CondExpr::Var(name) => name.clone(),
        CondExpr::Not(inner) => format!("not {}", wrap(inner)),
        CondExpr::Bin { op, left, right } => {
            format!("{} {} {}", wrap(left), op, wrap(right))
        }
    }
}

fn wrap(e: &CondExpr) -> String {
    match e {
        CondExpr::Bin { .. } => format!("({})", cond_to_string(e)),
        _ => cond_to_string(e),
    }
}

fn literal_to_string(v: &VariableValue) -> String {
    match v {
        VariableValue::String(s) | VariableValue::LongString(s) => {
            format!("\"{}\"", s.replace('"', "'"))
        }
        VariableValue::Number(n) => {
            if n.fract() == 0.0 {
                format!("{}", *n as i64)
            } else {
                format!("{}", n)
            }
        }
        VariableValue::Boolean(b) => b.to_string(),
        other => serde_json::to_string(&value_to_json(other)).unwrap_or_default(),
    }
}

/// Uppercase root names referenced by the body that are not declared in
/// `params`. Loop item bindings are excluded within their loop body.
pub fn body_root_refs(prompt: &Prompt) -> Vec<String> {
    let declared: BTreeSet<String> = prompt
        .variable_definitions
        .keys()
        .map(|k| k.to_uppercase())
        .collect();
    let mut found = BTreeSet::new();
    let mut bound: Vec<String> = Vec::new();
    collect_nodes(&prompt.template.nodes, &declared, &mut bound, &mut found);
    found.into_iter().collect()
}

fn root_of(path: &str) -> String {
    path.split('.').next().unwrap_or("").trim().to_uppercase()
}

fn note(path: &str, declared: &BTreeSet<String>, bound: &[String], found: &mut BTreeSet<String>) {
    let root = root_of(path);
    if root.is_empty() || declared.contains(&root) || bound.contains(&root) {
        return;
    }
    found.insert(root);
}

fn collect_nodes(
    nodes: &[Node],
    declared: &BTreeSet<String>,
    bound: &mut Vec<String>,
    found: &mut BTreeSet<String>,
) {
    for node in nodes {
        match node {
            Node::Text(_) => {}
            Node::Placeholder(p) => note(p, declared, bound, found),
            Node::Ternary {
                cond,
                true_branch,
                false_branch,
            } => {
                collect_cond(cond, declared, bound, found);
                for branch in [true_branch, false_branch] {
                    let b = branch.trim();
                    if b.starts_with("[[[") && b.ends_with("]]]") && b.len() >= 6 {
                        note(&b[3..b.len() - 3], declared, bound, found);
                    }
                }
            }
            Node::Loop { item, list, body } => {
                note(list, declared, bound, found);
                bound.push(item.to_uppercase());
                collect_nodes(body, declared, bound, found);
                bound.pop();
            }
            Node::If { cond, body } => {
                collect_cond(cond, declared, bound, found);
                collect_nodes(body, declared, bound, found);
            }
        }
    }
}

fn collect_cond(
    cond: &CondExpr,
    declared: &BTreeSet<String>,
    bound: &[String],
    found: &mut BTreeSet<String>,
) {
    match cond {
        CondExpr::Literal(_) => {}
        CondExpr::Var(name) => note(name, declared, bound, found),
        CondExpr::Not(inner) => collect_cond(inner, declared, bound, found),
        CondExpr::Bin { left, right, .. } => {
            collect_cond(left, declared, bound, found);
            collect_cond(right, declared, bound, found);
        }
    }
}
