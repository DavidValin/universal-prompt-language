// Tests for `upl::describe` (library) and the `upl describe` / stdin and
// inline `build-from-json` command-line surface.

use std::io::Write;
use std::process::{Command, Stdio};

use universal_prompt_language::upl::describe::{body_root_refs, cond_to_string, describe, value_to_json};
use universal_prompt_language::upl::parser::{PromptParser, VariableValue};

const REST_API: &str = include_str!("../../../samples/create_rest_api.txt");
const REST_API_INPUT: &str = include_str!("../../../samples_json_inputs/create_rest_api.json");

fn upl_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_upl"))
}

// ---------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------

#[test]
fn describe_reports_metadata_params_and_collectible() {
    let prompt = PromptParser::parse(REST_API).unwrap();
    let d = describe(&prompt, REST_API);

    assert_eq!(d.name, "create_rest_api");
    assert_eq!(d.title.as_deref(), Some("Create a REST API"));
    assert_eq!(d.sha256.len(), 64);

    let names: Vec<&str> = d.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        ["language", "api_name", "api_version", "resources", "resource", "field"],
        "params keep declaration order"
    );
    assert_eq!(d.collectible, ["language", "api_name", "api_version", "resources"]);
    assert!(d.body_refs.is_empty(), "every body root is declared: {:?}", d.body_refs);

    let language = &d.params[0];
    assert_eq!(language.r#type, "option_single");
    assert_eq!(language.etype.as_deref(), Some("string"));
    assert_eq!(language.def, Some(serde_json::json!("node.js")));
    assert_eq!(
        language.opts,
        Some(vec![serde_json::json!("ruby"), serde_json::json!("node.js")])
    );

    let resources = &d.params[3];
    assert_eq!(resources.r#type, "list");
    assert_eq!(resources.etype.as_deref(), Some("resource"), "by-name etype keeps the shape name");
    let def = resources.def.as_ref().expect("list default");
    assert_eq!(def[0]["name"], "users");
    assert_eq!(def[0]["fields"][0]["required"], true);

    let resource = &d.params[4];
    assert_eq!(resource.r#type, "object_shape");
    let fields = resource.ofields.as_ref().expect("object_shape has ofields");
    let field_names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(field_names, ["name", "actions", "fields"]);
    assert_eq!(fields[1].r#type, "option_multi");
    assert_eq!(fields[1].etype.as_deref(), Some("string"));
}

#[test]
fn describe_json_default_values_match_build_from_json_mapping() {
    let prompt = PromptParser::parse(REST_API).unwrap();
    let d = describe(&prompt, REST_API);
    // Feed every declared default back through build-from-json: the mapping
    // must be accepted as-is.
    let mut params = serde_json::Map::new();
    for p in &d.params {
        if d.collectible.contains(&p.name) {
            if let Some(v) = &p.def {
                params.insert(p.name.clone(), v.clone());
            }
        }
    }
    let json = serde_json::Value::Object(params).to_string();
    let builder = universal_prompt_language::upl::builder::PromptBuilder::new(prompt);
    let from_defaults = builder.render_with_defaults().unwrap();
    let from_json = builder.build_from_json(&json).unwrap();
    assert_eq!(from_json, from_defaults);
}

#[test]
fn value_to_json_prints_integers_without_fraction() {
    assert_eq!(value_to_json(&VariableValue::Number(3.0)), serde_json::json!(3));
    assert_eq!(value_to_json(&VariableValue::Number(-2.0)), serde_json::json!(-2));
    assert_eq!(value_to_json(&VariableValue::Number(2.5)), serde_json::json!(2.5));
    assert_eq!(value_to_json(&VariableValue::Boolean(true)), serde_json::json!(true));
    assert_eq!(
        value_to_json(&VariableValue::List(vec![VariableValue::String("a".into())])),
        serde_json::json!(["a"])
    );
}

#[test]
fn describe_reports_exclude_condition_and_body_refs() {
    let upl = "\
--
name: p
params:
  tier:
    type: option_single
    opts:
      - \"free\"
      - \"pro\"
    def: \"free\"
  seats:
    type: number
    def: 1
    exclude_condition: TIER = \"free\" or not TIER
  tags:
    type: list
    etype: string
    def: [\"a\"]
--
Hello [[[USER]]], tier [[[TIER]]] with [[[SEATS]]] seats.
{{{for TAG in TAGS}}}- [[[TAG]]] from [[[ORG.NAME]]]
{{{end for}}}
{{{if REGION = \"eu\"}}}EU{{{end if}}}
{{{FLAG ? [[[ALT]]] : \"x\"}}}
--
";
    let prompt = PromptParser::parse(upl).unwrap();
    let d = describe(&prompt, upl);

    let seats = d.params.iter().find(|p| p.name == "seats").unwrap();
    let cond = seats.exclude_condition.as_deref().expect("exclude_condition present");
    assert_eq!(cond, "(TIER = \"free\") or not TIER");

    // Declared roots (TIER, SEATS, TAGS) and the loop binding (TAG) are not
    // reported; everything else referenced by the body is, sorted.
    assert_eq!(d.body_refs, ["ALT", "FLAG", "ORG", "REGION", "USER"]);
    assert_eq!(body_root_refs(&prompt), d.body_refs);

    // The printed condition re-parses to an equivalent tree.
    let reparsed = PromptParser::parse(&upl.replace(
        "exclude_condition: TIER = \"free\" or not TIER",
        &format!("exclude_condition: {cond}"),
    ))
    .unwrap();
    let again = reparsed
        .variable_definitions
        .get("seats")
        .unwrap()
        .exclude_condition
        .as_ref()
        .map(cond_to_string)
        .unwrap();
    assert_eq!(again, cond);
}

// ---------------------------------------------------------------------------
// Command line
// ---------------------------------------------------------------------------

fn sample_path(name: &str) -> String {
    format!("{}/samples/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn cli_describe_json_outputs_document() {
    let out = upl_bin()
        .args(["describe", &sample_path("create_rest_api.txt"), "--json"])
        .env("HOME", std::env::temp_dir())
        .output()
        .expect("run upl");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("stdout is JSON");
    assert_eq!(v["name"], "create_rest_api");
    assert_eq!(v["collectible"][0], "language");
    assert_eq!(v["params"][0]["type"], "option_single");
    assert!(v["body_refs"].as_array().unwrap().is_empty());
}

#[test]
fn cli_describe_text_output_lists_params() {
    let out = upl_bin()
        .args(["describe", &sample_path("create_rest_api.txt")])
        .env("HOME", std::env::temp_dir())
        .output()
        .expect("run upl");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("name:   create_rest_api"));
    assert!(text.contains("language: option_single of string"));
    assert!(text.contains("resource: object_shape"));
}

#[test]
fn cli_describe_invalid_prompt_exits_2() {
    let dir = std::env::temp_dir().join(format!("upl_describe_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bad = dir.join("broken.txt");
    std::fs::write(&bad, "--\nname: broken\nparams:\n  x:\n    type: nope\n--\nhi\n--\n").unwrap();
    let out = upl_bin()
        .args(["describe", bad.to_str().unwrap(), "--json"])
        .env("HOME", &dir)
        .output()
        .expect("run upl");
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(!out.stderr.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_build_from_json_reads_stdin_with_dash() {
    let mut child = upl_bin()
        .args(["build-from-json", &sample_path("create_rest_api.txt"), "-"])
        .env("HOME", std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn upl");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(REST_API_INPUT.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    let from_file = upl_bin()
        .args([
            "build-from-json",
            &sample_path("create_rest_api.txt"),
            &format!("{}/samples_json_inputs/create_rest_api.json", env!("CARGO_MANIFEST_DIR")),
        ])
        .env("HOME", std::env::temp_dir())
        .output()
        .unwrap();
    assert!(from_file.status.success());
    assert_eq!(out.stdout, from_file.stdout, "stdin and file inputs render identically");
}

#[test]
fn cli_build_from_json_accepts_inline_params() {
    let out = upl_bin()
        .args([
            "build-from-json",
            &sample_path("create_rest_api.txt"),
            "--params-json",
            r#"{"api_name": "Inline API", "language": "ruby"}"#,
        ])
        .env("HOME", std::env::temp_dir())
        .output()
        .expect("run upl");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("named \"Inline API\""));
    assert!(text.contains("implemented in ruby"));
}

#[test]
fn cli_build_from_json_invalid_params_exit_2_and_missing_file_exit_1() {
    let bad_params = upl_bin()
        .args([
            "build-from-json",
            &sample_path("create_rest_api.txt"),
            "--params-json",
            r#"{"not_a_param": 1}"#,
        ])
        .env("HOME", std::env::temp_dir())
        .output()
        .unwrap();
    assert_eq!(bad_params.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad_params.stderr).contains("unknown parameter"));

    let missing = upl_bin()
        .args([
            "build-from-json",
            &sample_path("create_rest_api.txt"),
            "/definitely/not/here.json",
        ])
        .env("HOME", std::env::temp_dir())
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1));
}
