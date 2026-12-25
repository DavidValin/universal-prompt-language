use std::env;
use std::fs::File;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use crossterm::execute;
use crossterm::cursor::MoveTo;
use crossterm::style::{
    Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
};
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen};
use inquire::ui::{Color as InquireColor, RenderConfig, StyleSheet};

use universal_prompt_language::upl::builder::PromptBuilder;
use universal_prompt_language::manager::ui_prompts_list;
use universal_prompt_language::upl::parser::{PromptParser, has_valid_extension, validate_prompt_file};
use universal_prompt_language::repository::protocol::{upl_home, Visibility};
use universal_prompt_language::repository::client;
use universal_prompt_language::repository::server;
use universal_prompt_language::editor::ui_prompt_editor;

fn read_file(path: &str) -> Result<String, Box<dyn std::error::Error>> {
    let mut file = File::open(path)?;
    let mut content = String::new();
    file.read_to_string(&mut content)?;
    Ok(content)
}

fn usage(prog: &str) {
    let version = env!("CARGO_PKG_VERSION");
    eprintln!("upl {version}");
    eprintln!();
    eprintln!("Usage:");
    eprintln!("  {prog} [build|b] [<folder> | <prompt.upl|txt>] [--no-history|-nh]");
    eprintln!("  {prog} [build|b] --no-input <prompt.upl|txt>");
    eprintln!("  {prog} build-from-json <prompt_name|prompt_file.txt> <params_values.json | ->");
    eprintln!("  {prog} build-from-json <prompt_name|prompt_file.txt> --params-json '<json>'");
    eprintln!("  {prog} describe <prompt_name|prompt_file.txt> [--json]");
    eprintln!("  {prog} init");
    eprintln!("  {prog} login");
    eprintln!("  {prog} push <prompt.upl|txt> [--visibility public|private]");
    eprintln!("  {prog} pull <username>/<prompt_name>[/<version>]");
    eprintln!("  {prog} del <prompt_name>");
    eprintln!("  {prog} set-rep <host:port> [--tls] [gpg_key_file]");
    eprintln!("  {prog} get-rep");
    eprintln!("  {prog} start_repository [tls_cert] [bind_addr]");
    eprintln!("  {prog} register_user");
    eprintln!("  {prog} delete_user <username>");
    eprintln!();
    eprintln!("Commands:");
    eprintln!("  build (alias: b)  Browse a prompt library or build a single prompt file.");
    eprintln!("  build-from-json   Build a prompt from JSON parameter values: a file, '-' for stdin, or --params-json (non-interactive, validated).");
    eprintln!("  describe          Print a prompt's metadata and parameter declarations (--json for machine-readable output).");
    eprintln!("  init              Create a new UPL prompt from the skeleton in the editor.");
    eprintln!("  login             Log in to the configured repository (stores a session token).");
    eprintln!("  push             Push a local prompt to the repository (uses its `name` as name).");
    eprintln!("  pull             Pull a prompt from the repository into ~/.upl/prompts.");
    eprintln!("  del              Delete all versions of one of your prompts from the repository.");
    eprintln!("  set-rep          Configure the repository endpoint (and optional TLS / GPG key).");
    eprintln!("  get-rep          Show the configured repository endpoint.");
    eprintln!("  start_repository Start the repository TCP/TLS server.");
    eprintln!("  register_user    Create a repository user (local admin, run on the server host).");
    eprintln!("  delete_user      Remove a repository user (local admin, run on the server host).");
    eprintln!();
    eprintln!("Arguments:");
    eprintln!("  <folder>          Load the prompt library from <folder> and pick one via a TUI.");
    eprintln!("  <prompt file>     Build the given .upl/.txt prompt file directly.");
    eprintln!("  (none)            Load the prompt library from ~/.upl/prompts (default).");
    eprintln!();
    eprintln!("Options:");
    eprintln!("  --no-input        Skip the interactive prompts and render using the declared `def:` defaults.");
    eprintln!("  --params-json     Inline JSON object of parameter values (build-from-json).");
    eprintln!("  --json            Machine-readable JSON output (describe).");
    eprintln!("  --no-history, -nh Disable build history tracking for this session (history is enabled by default).");
    eprintln!("  --user, -u        Provide a username non-interactively (login, register_user).");
    eprintln!("  --password, -p    Provide a password non-interactively (login, register_user).");
    eprintln!("  --visibility      Visibility for `push`: public|private (default: private).");
    eprintln!("  --tls             Use TLS when connecting to the repository (set-rep).");
    eprintln!("  --gpg-key, -g     Path to a GPG public key file or key id (register_user).");
    eprintln!("  --help, -h        Show this message.");
}

fn print_build_header(title: &str) {
    let mut err = std::io::stderr();
    let _ = execute!(err, EnterAlternateScreen, MoveTo(0, 0));
    let _ = execute!(
        err,
        SetBackgroundColor(Color::DarkGreen),
        SetForegroundColor(Color::Black),
        SetAttribute(Attribute::Bold),
        Print(" Building prompt "),
        ResetColor,
        SetAttribute(Attribute::Reset),
        Print(" "),
        SetForegroundColor(Color::Yellow),
        Print(title),
        ResetColor,
        Print("\n\n"),
    );
    let _ = err.flush();
}

fn end_build_header() {
    let mut err = std::io::stderr();
    let _ = execute!(err, LeaveAlternateScreen);
    let _ = err.flush();
}

fn emit_prompt(rendered: &str) {
    let mut out = std::io::stdout();
    let _ = out.write_all(rendered.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

/// Build a single prompt file (interactive by default, or with defaults when
/// `no_input` is set). When `no_history` is true, build progress is not
/// tracked in the history store.
fn build_prompt_file(path: &str, no_input: bool, no_history: bool) -> Result<(), Box<dyn std::error::Error>> {
    let p = Path::new(path);
    if !universal_prompt_language::upl::parser::has_valid_extension(p) {
        return Err(
            "prompt files must use the '.txt' or '.upl' extension".into(),
        );
    }
    let content = read_file(path)?;
    let prompt = PromptParser::parse(&content)?;
    universal_prompt_language::upl::parser::validate_prompt_file(&prompt, p)
        .map_err(|e| -> Box<dyn std::error::Error> { e.to_string().into() })?;

    let title = prompt.title.clone().unwrap_or_else(|| path.to_string());
    print_build_header(&title);

    let rendered = (|| -> Result<String, Box<dyn std::error::Error>> {
        if no_input {
            Ok(PromptBuilder::new(prompt).render_with_defaults()?)
        } else if no_history {
            Ok(PromptBuilder::new(prompt).build_interactive()?)
        } else {
            let prompt_sha256 = {
                use sha2::{Digest, Sha256};
                let mut hasher = Sha256::new();
                hasher.update(content.as_bytes());
                format!("{:x}", hasher.finalize())
            };
            match PromptBuilder::new(prompt).build_interactive_tracked(path, &prompt_sha256) {
                Ok(r) => Ok(r),
                Err(universal_prompt_language::upl::builder::BuilderError::SwitchBuild { .. }) => {
                    Err("switched to another build — use 'upl' (browser) to resume".into())
                }
                Err(e) => Err(e.into()),
            }
        }
    })();
    end_build_header();
    let rendered = rendered?;
    emit_prompt(&rendered);
    Ok(())
}

/// Load a prompt library (TUI picker) and build the selected prompt.
fn build_library(folder: Option<&str>, no_history: bool) -> Result<(), Box<dyn std::error::Error>> {
    ui_prompts_list::run(folder, no_history)?;
    Ok(())
}

fn run_init() -> Result<(), Box<dyn std::error::Error>> {
    // Open the editor with the skeleton template. The editor handles saving
    // the new prompt to ~/.upl/prompts/<name>.txt on Ctrl+S.
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return Err("init must be run in a TTY".into());
    }
    ui_prompt_editor::run_editor_standalone(ui_prompt_editor::SKELETON)?;
    // After the editor closes (saved or quit), drop into the prompt browser
    // so the user lands on their prompt list rather than the shell.
    build_library(None, false)
}

fn run_build(args: &[String], prog: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut no_input = false;
    let mut no_history = false;
    let mut positional: Vec<&str> = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                usage(prog);
                return Ok(());
            }
            "--no-input" => no_input = true,
            "--no-history" | "-nh" => no_history = true,
            other => positional.push(other),
        }
    }

    if no_input {
        if positional.is_empty() {
            usage(prog);
            return Err("missing prompt file after --no-input".into());
        }
        return build_prompt_file(positional[0], true, no_history);
    }

    if positional.is_empty() {
        return build_library(None, no_history);
    }

    let path = Path::new(positional[0]);
    if path.is_dir() {
        build_library(Some(positional[0]), no_history)
    } else if path.is_file() {
        build_prompt_file(positional[0], false, no_history)
    } else {
        usage(prog);
        Err(format!("not a file or folder: {}", positional[0]).into())
    }
}

/// Resolve a prompt specification into a file path. If the spec has a valid
/// UPL extension and exists as a file, it is used directly. Otherwise the
/// spec is treated as a prompt name and resolved in `~/.upl/prompts/`.
fn resolve_prompt_path(spec: &str) -> Result<String, Box<dyn std::error::Error>> {
    let p = Path::new(spec);
    if has_valid_extension(p) && p.is_file() {
        return Ok(spec.to_string());
    }
    let home = upl_home()?;
    for ext in &["txt", "upl"] {
        let candidate = home.join("prompts").join(format!("{}.{}", spec, ext));
        if candidate.is_file() {
            return Ok(candidate.display().to_string());
        }
    }
    Err(format!(
        "could not resolve prompt '{}' (not an existing file and not found in ~/.upl/prompts/)",
        spec
    )
    .into())
}

/// Error carrying a specific process exit code.
///
/// Non-interactive commands meant to be driven by other programs
/// (`build-from-json`, `describe`) distinguish between usage/IO failures
/// (exit 1) and prompt/parameter validation failures (exit 2) so callers can
/// tell "the prompt or its parameters are wrong" from "upl could not run".
#[derive(Debug)]
struct ExitError {
    code: u8,
    message: String,
}

impl std::fmt::Display for ExitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ExitError {}

/// Exit code 2: invalid prompt or invalid parameter values.
fn validation_error(e: impl std::fmt::Display) -> Box<dyn std::error::Error> {
    Box::new(ExitError {
        code: 2,
        message: e.to_string(),
    })
}

/// Read a whole stream (used for `-` = stdin).
fn read_stdin() -> Result<String, Box<dyn std::error::Error>> {
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s)?;
    Ok(s)
}

/// Load and validate a prompt given a name or file path. Parse and
/// name/extension errors map to exit code 2.
fn load_prompt(
    spec: &str,
) -> Result<(universal_prompt_language::upl::parser::Prompt, String), Box<dyn std::error::Error>> {
    let prompt_file_path = resolve_prompt_path(spec)?;
    let content = read_file(&prompt_file_path)?;
    let prompt = PromptParser::parse(&content).map_err(validation_error)?;
    validate_prompt_file(&prompt, Path::new(&prompt_file_path)).map_err(validation_error)?;
    Ok((prompt, content))
}

/// `upl build-from-json <prompt_name|prompt_file.txt> <params_values.json | ->`
/// `upl build-from-json <prompt_name|prompt_file.txt> --params-json '<json>'`
///
/// Loads a UPL prompt (by name from `~/.upl/prompts/` or by file path),
/// reads a JSON document of parameter values (from a file, from stdin when
/// the argument is `-`, or inline with `--params-json`), validates them
/// against the prompt's declared parameter definitions, and renders the
/// final prompt to stdout. Missing parameters fall back to declared `def:`
/// defaults.
///
/// Exit codes: 0 rendered; 1 usage or I/O error; 2 invalid prompt or
/// parameter values.
fn run_build_from_json(args: &[String], prog: &str) -> Result<(), Box<dyn std::error::Error>> {
    const USAGE: &str = "usage: upl build-from-json <prompt_name|prompt_file.txt> <params_values.json | -> | --params-json '<json>'";

    let mut prompt_spec: Option<&str> = None;
    let mut json_source: Option<JsonSource<'_>> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                usage(prog);
                return Ok(());
            }
            "--params-json" => {
                let inline = args
                    .get(i + 1)
                    .ok_or_else(|| -> Box<dyn std::error::Error> { "missing value after --params-json".into() })?;
                if json_source.is_some() {
                    usage(prog);
                    return Err(USAGE.into());
                }
                json_source = Some(JsonSource::Inline(inline));
                i += 2;
            }
            other => {
                if prompt_spec.is_none() {
                    prompt_spec = Some(other);
                } else if json_source.is_none() {
                    json_source = Some(if other == "-" {
                        JsonSource::Stdin
                    } else {
                        JsonSource::File(other)
                    });
                } else {
                    usage(prog);
                    return Err(USAGE.into());
                }
                i += 1;
            }
        }
    }

    let (prompt_spec, json_source) = match (prompt_spec, json_source) {
        (Some(p), Some(j)) => (p, j),
        _ => {
            usage(prog);
            return Err(USAGE.into());
        }
    };

    let (prompt, _content) = load_prompt(prompt_spec)?;

    let json_content = match json_source {
        JsonSource::File(path) => read_file(path)?,
        JsonSource::Stdin => read_stdin()?,
        JsonSource::Inline(s) => s.to_string(),
    };

    let builder = PromptBuilder::new(prompt);
    let rendered = builder
        .build_from_json(&json_content)
        .map_err(validation_error)?;

    emit_prompt(&rendered);
    Ok(())
}

enum JsonSource<'a> {
    File(&'a str),
    Stdin,
    Inline(&'a str),
}

/// `upl describe <prompt_name|prompt_file.txt> [--json]`
///
/// Prints the prompt's metadata and parameter declarations. With `--json`
/// the output is a single JSON document (see `upl::describe`), intended for
/// programs that embed `upl`; without it a short human-readable listing is
/// printed. No TUI is involved. Exit codes as for `build-from-json`.
fn run_describe(args: &[String], prog: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut as_json = false;
    let mut spec: Option<&str> = None;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                usage(prog);
                return Ok(());
            }
            "--json" => as_json = true,
            other if spec.is_none() => spec = Some(other),
            _ => {
                usage(prog);
                return Err("usage: upl describe <prompt_name|prompt_file.txt> [--json]".into());
            }
        }
    }
    let spec = match spec {
        Some(s) => s,
        None => {
            usage(prog);
            return Err("usage: upl describe <prompt_name|prompt_file.txt> [--json]".into());
        }
    };

    let (prompt, content) = load_prompt(spec)?;
    let description = universal_prompt_language::upl::describe::describe(&prompt, &content);

    let mut out = std::io::stdout();
    if as_json {
        let text = serde_json::to_string_pretty(&description)?;
        out.write_all(text.as_bytes())?;
        out.write_all(b"\n")?;
    } else {
        let mut text = String::new();
        text.push_str(&format!("name:   {}\n", description.name));
        if let Some(t) = &description.title {
            text.push_str(&format!("title:  {}\n", t));
        }
        if let Some(d) = &description.desc {
            text.push_str(&format!("desc:   {}\n", d));
        }
        if let Some(s) = &description.source {
            text.push_str(&format!("source: {}\n", s));
        }
        text.push_str(&format!("sha256: {}\n", description.sha256));
        text.push_str("params:\n");
        describe_params_text(&description.params, 1, &mut text);
        if !description.body_refs.is_empty() {
            text.push_str(&format!(
                "body references not declared in params: {}\n",
                description.body_refs.join(", ")
            ));
        }
        out.write_all(text.as_bytes())?;
    }
    out.flush()?;
    Ok(())
}

fn describe_params_text(
    params: &[universal_prompt_language::upl::describe::ParamDescription],
    depth: usize,
    out: &mut String,
) {
    let indent = "  ".repeat(depth);
    for p in params {
        let mut line = format!("{indent}{}: {}", p.name, p.r#type);
        if let Some(e) = &p.etype {
            line.push_str(&format!(" of {e}"));
        }
        if let Some(r) = &p.type_ref {
            line.push_str(&format!(" ({r})"));
        }
        if let Some(d) = &p.def {
            line.push_str(&format!(" = {d}"));
        }
        if let Some(opts) = &p.opts {
            let rendered: Vec<String> = opts.iter().map(|o| o.to_string()).collect();
            line.push_str(&format!(" opts [{}]", rendered.join(", ")));
        }
        if let Some(c) = &p.exclude_condition {
            line.push_str(&format!(" hidden when ({c})"));
        }
        if let Some(d) = &p.desc {
            line.push_str(&format!("  # {d}"));
        }
        line.push('\n');
        out.push_str(&line);
        if let Some(fields) = &p.ofields {
            describe_params_text(fields, depth + 1, out);
        }
    }
}

fn run_login(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    // `upl login [--user <name>] [--password <pw>]`
    // Without flags, prompts interactively via inquire.
    let mut username: Option<String> = None;
    let mut password: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--user" | "-u" => {
                username = args.get(i + 1).map(|s| s.clone());
                if username.is_none() {
                    return Err("missing value after --user".into());
                }
                i += 2;
            }
            "--password" | "-p" => {
                password = args.get(i + 1).map(|s| s.clone());
                if password.is_none() {
                    return Err("missing value after --password".into());
                }
                i += 2;
            }
            other => return Err(format!("unexpected argument: {other}").into()),
        }
    }
    let username = match username {
        Some(u) => u,
        None => {
            if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                return Err("username required (pass --user, or run in a TTY)".into());
            }
            use inquire::Text;
            Text::new("username:").prompt()?
        }
    };
    let password = match password {
        Some(p) => p,
        None => {
            if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                return Err("password required (pass --password, or run in a TTY)".into());
            }
            use inquire::Password;
            Password::new("password:").without_confirmation().prompt()?
        }
    };
    client::login(&username, &password)
}

fn run_push(args: &[String], prog: &str) -> Result<(), Box<dyn std::error::Error>> {
    if args.is_empty() {
        usage(prog);
        return Err("usage: upl push <prompt.upl|txt> [--visibility public|private]".into());
    }
    let mut file: Option<&str> = None;
    let mut visibility = Visibility::Private;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--visibility" | "-v" => {
                if i + 1 >= args.len() {
                    return Err("missing value after --visibility".into());
                }
                visibility = Visibility::parse(&args[i + 1])?;
                i += 2;
            }
            "--public" => {
                visibility = Visibility::Public;
                i += 1;
            }
            "--private" => {
                visibility = Visibility::Private;
                i += 1;
            }
            other => {
                if file.is_none() {
                    file = Some(other);
                } else {
                    return Err(format!("unexpected argument: {other}").into());
                }
                i += 1;
            }
        }
    }
    let file = file.ok_or("missing prompt file")?;
    client::push(file, visibility)
}

fn run_pull(args: &[String], prog: &str) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 1 {
        usage(prog);
        return Err("usage: upl pull <username>/<prompt_name>[/<version>]".into());
    }
    client::pull(&args[0])
}

fn run_del(args: &[String], prog: &str) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 1 {
        usage(prog);
        return Err("usage: upl del <prompt_name>".into());
    }
    client::del(&args[0])
}

fn run_set_rep(args: &[String], prog: &str) -> Result<(), Box<dyn std::error::Error>> {
    if args.is_empty() {
        usage(prog);
        return Err("usage: upl set-rep <host:port> [--tls] [gpg_key_file]".into());
    }
    let mut host: Option<String> = None;
    let mut tls = false;
    let mut gpg_key_file: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tls" => {
                tls = true;
                i += 1;
            }
            other => {
                if host.is_none() {
                    host = Some(other.to_string());
                } else if gpg_key_file.is_none() {
                    gpg_key_file = Some(other.to_string());
                } else {
                    return Err(format!("unexpected argument: {other}").into());
                }
                i += 1;
            }
        }
    }
    let host = host.ok_or("missing host:port")?;
    client::set_rep(&host, tls, gpg_key_file.as_deref())
}

fn run_get_rep() -> Result<(), Box<dyn std::error::Error>> {
    client::get_rep()
}

fn run_start_repository(args: &[String], prog: &str) -> Result<(), Box<dyn std::error::Error>> {
    // `upl start_repository [tls_cert] [bind_addr]`
    // No tls_cert -> plain TCP mode.
    let mut tls_cert: Option<&str> = None;
    let mut bind: Option<&str> = None;
    for a in args {
        // Skip flags; treat first non-flag as the cert, second as bind.
        if tls_cert.is_none() {
            tls_cert = Some(a);
        } else if bind.is_none() {
            bind = Some(a);
        } else {
            usage(prog);
            return Err(format!("unexpected argument: {a}").into());
        }
    }
    // `start_repository <bind>` with no cert: a single argument that is not
    // an existing file but looks like `host:port` is the bind address for
    // plain TCP mode. (The previous check here could never fire, since
    // `bind` is only ever set after `tls_cert`.)
    if let (Some(first), None) = (tls_cert, bind) {
        if !Path::new(first).is_file() && first.contains(':') {
            bind = Some(first);
            tls_cert = None;
        }
    }
    server::start_repository(tls_cert, bind)
}

fn run_register_user(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    // `upl register_user [--user <name>] [--password <pw>] [--gpg-key <file|id>]`
    // Without flags, prompts interactively via inquire.
    let mut username: Option<String> = None;
    let mut password: Option<String> = None;
    let mut gpg_key_file: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--user" | "-u" => {
                username = args.get(i + 1).map(|s| s.clone());
                if username.is_none() {
                    return Err("missing value after --user".into());
                }
                i += 2;
            }
            "--password" | "-p" => {
                password = args.get(i + 1).map(|s| s.clone());
                if password.is_none() {
                    return Err("missing value after --password".into());
                }
                i += 2;
            }
            "--gpg-key" | "-g" => {
                gpg_key_file = args.get(i + 1).map(|s| s.clone());
                if gpg_key_file.is_none() {
                    return Err("missing value after --gpg-key".into());
                }
                i += 2;
            }
            other => return Err(format!("unexpected argument: {other}").into()),
        }
    }
    let username = match username {
        Some(u) => u,
        None => {
            if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                return Err("username required (pass --user, or run in a TTY)".into());
            }
            use inquire::Text;
            Text::new("username:").prompt()?
        }
    };
    let password = match password {
        Some(p) => p,
        None => {
            if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                return Err("password required (pass --password, or run in a TTY)".into());
            }
            use inquire::Password;
            let pw = Password::new("password:")
                .with_help_message("stored as argon2id hash")
                .prompt()?;
            let pw2 = Password::new("confirm password:").prompt()?;
            if pw != pw2 {
                return Err("passwords do not match".into());
            }
            pw
        }
    };
    let gpg_key_file = match gpg_key_file {
        Some(g) => Some(g),
        None => {
            // Only prompt for a GPG key interactively when stdin is a TTY.
            // In non-interactive contexts, default to no GPG key.
            if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                use inquire::{Confirm, Text};
                if Confirm::new("Register a GPG key for this user?")
                    .with_default(false)
                    .prompt()?
                {
                    Some(Text::new("path to GPG public key file (or Key id/fingerprint):").prompt()?)
                } else {
                    None
                }
            } else {
                None
            }
        }
    };
    server::register_user(&username, &password, gpg_key_file.as_deref())
}

fn run_delete_user(args: &[String], prog: &str) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 1 {
        usage(prog);
        return Err("usage: upl delete_user <username>".into());
    }
    server::delete_user(&args[0])
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    let prog = args[0].as_str();

    // Style inquire prompts: field names in light green, descriptions in
    // white, default values in grey, user-entered text in yellow, final
    // answers in yellow too.
    let mut cfg = RenderConfig::default_colored();
    cfg.prompt = StyleSheet::new().with_fg(InquireColor::LightGreen);
    cfg.help_message = StyleSheet::new().with_fg(InquireColor::AnsiValue(248));
    cfg.default_value = StyleSheet::new().with_fg(InquireColor::AnsiValue(248));
    cfg.text_input = StyleSheet::new().with_fg(InquireColor::LightYellow);
    cfg.answer = StyleSheet::new().with_fg(InquireColor::LightYellow);
    inquire::set_global_render_config(cfg);

    // First-run setup: seed ~/.upl with the bundled sample prompts and
    // tags_db if it does not exist yet.
    universal_prompt_language::seed::ensure()?;

    // No command at all: behave like `build` with no arguments (load the
    // default prompt library from ~/.upl/prompts).
    if args.len() < 2 {
        return run_build(&[], prog);
    }

    match args[1].as_str() {
        "build" | "b" => run_build(&args[2..], prog),
        "build-from-json" => run_build_from_json(&args[2..], prog),
        "describe" => run_describe(&args[2..], prog),
        "--no-history" | "-nh" => run_build(&args[1..], prog),
        "init" => run_init(),
        "login" => run_login(&args[2..]),
        "push" => run_push(&args[2..], prog),
        "pull" => run_pull(&args[2..], prog),
        "del" => run_del(&args[2..], prog),
        "set-rep" => run_set_rep(&args[2..], prog),
        "get-rep" => run_get_rep(),
        "start_repository" => run_start_repository(&args[2..], prog),
        "register_user" => run_register_user(&args[2..]),
        "delete_user" => run_delete_user(&args[2..], prog),
        "--help" | "-h" => {
            usage(prog);
            Ok(())
        }
        other => {
            usage(prog);
            Err(format!("unknown command: {other}").into())
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            let code = e.downcast_ref::<ExitError>().map(|x| x.code).unwrap_or(1);
            ExitCode::from(code)
        }
    }
}
