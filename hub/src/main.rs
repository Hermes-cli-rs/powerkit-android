//! powerkit-hub — tiny std-only Rust HTTP server that gives the Lobotomy Labs Powerkit
//! stack one-click buttons on desktop and phone.
//!
//! Routes:
//!   GET  /                 mobile-friendly HTML button page (plain form POST, no JS)
//!   GET  /health           200 ok
//!   GET  /api/actions      tab-separated: id \t label \t description \t 1|0 (available)
//!   POST `/run/<id>`        run action, HTML result page (browser form)
//!   POST `/api/run/<id>`    run action, text/plain combined output (native Android app)
//!
//! Auth: `--token TOKEN` (or env `POWERKIT_HUB_TOKEN`) makes every route except
//! `/health` require `X-Powerkit-Token: TOKEN` (or `?token=TOKEN`). No token
//! configured keeps the original open behaviour.
//!
//! Every action is a fixed argv list of an installed Rust binary — this server
//! never takes command text from the request, so the worst a stray form POST
//! can do is trigger one of the maintenance commands listed here.

use std::collections::HashMap;
use std::env;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

mod jsonlite;
use jsonlite::Value;

const INDEX_HTML: &str = include_str!("ui.html");
const FAVICON_ICO: &[u8] = include_bytes!("favicon.ico");
const FAVICON_SVG: &[u8] = include_bytes!("favicon.svg");
const RUN_TIMEOUT: Duration = Duration::from_secs(900);
const PROBE_TTL: Duration = Duration::from_secs(10);
const LITTLEBIT_TIMEOUT: Duration = Duration::from_secs(4);

struct Action {
    id: &'static str,
    label: &'static str,
    description: &'static str,
    /// Candidate argv lists, first whose program (and subcommand, when probed)
    /// exists wins. Lets an action fall back to an older tool while another
    /// worker lands a new subcommand.
    candidates: &'static [&'static [&'static str]],
    /// When true, probe `<prog> <sub...> --help` so a missing subcommand shows
    /// as unavailable instead of failing every click.
    probe_help: bool,
}

const ACTIONS: &[Action] = &[
    Action {
        id: "knowledge",
        label: "Build knowledge base",
        description: "Ingest + gzip local docs, dedupe by SHA-256, write the searchable index",
        candidates: &[&["lobotomy-powerkit", "knowledge", "ingest", "-y"]],
        probe_help: true,
    },
    Action {
        id: "consolidate",
        label: "Consolidate skills + KB index",
        description: "Merge skill libraries, fold LESSONS.md into skill bodies, refresh knowledge-base.md",
        candidates: &[&["lobotomy-powerkit", "consolidate", "-y"]],
        probe_help: true,
    },
    Action {
        id: "usage",
        label: "Token usage report",
        description: "Per-day tokens/cost from Lobotomy Labs state DBs + knowledge compression savings",
        candidates: &[&["lobotomy-powerkit", "usage"]],
        probe_help: true,
    },
    Action {
        id: "packs",
        label: "Build local-model packs",
        description: "LittleBit pack per kept profile + default, verified under ~/.local/share/littlebit/packs",
        candidates: &[&["lobotomy-powerkit", "littlebit-packs", "-y"]],
        probe_help: true,
    },
    Action {
        id: "verify-models",
        label: "Verify local models",
        description: "littlebit packs verify + per-profile status; fails on any pack not ok",
        candidates: &[&["lobotomy-powerkit", "verify-models"]],
        probe_help: true,
    },
    Action {
        id: "sync-souls",
        label: "Sync SOULs",
        description: "Rebase every profile's SOUL.md on the default SOUL (custom SOULs untouched)",
        candidates: &[&["lobotomy-powerkit", "sync-souls", "-y"]],
        probe_help: true,
    },
    Action {
        id: "organize-skills",
        label: "Organize skills",
        description: "File every shared-library skill under its category folder",
        candidates: &[&["lobotomy-powerkit", "organize-skills", "-y"]],
        probe_help: true,
    },
    Action {
        id: "free-council",
        label: "Free council: daily free seats",
        description: "free-council daily — refresh free models, print today's new suggestions and ready seats",
        candidates: &[&["free-council", "daily"]],
        probe_help: true,
    },
    Action {
        id: "council-seats",
        label: "Free council: ready seats",
        description: "free-council seats list — providers with a key or keyless endpoint",
        candidates: &[&["free-council", "seats", "list"]],
        probe_help: true,
    },
    Action {
        id: "doctor",
        label: "Doctor",
        description: "Check tools, config, LSP, plugins, researcher, noname, tiny models and stack status",
        candidates: &[&["lobotomy-powerkit", "doctor", "-y"]],
        probe_help: true,
    },
    Action {
        id: "tiny-status",
        label: "Tiny models",
        description: "Compound packs + multi-seat runtime status (LittleBit compound list + multi status)",
        candidates: &[&["lobotomy-powerkit", "tiny", "status"]],
        probe_help: true,
    },
    Action {
        id: "small-models-report",
        label: "Small models report",
        description: "Tiny models status as JSON: compound packs, seats, pack verify",
        candidates: &[&["lobotomy-powerkit", "tiny", "status", "--json"]],
        probe_help: true,
    },
];

fn find_action(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

fn extra_path_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".cargo/bin"));
        dirs.push(home.join(".lobotomy/tools"));
    }
    if let Some(path) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&path));
    }
    dirs
}

fn which(prog: &str) -> Option<PathBuf> {
    if prog.contains('/') {
        let p = PathBuf::from(prog);
        return p.is_file().then_some(p);
    }
    for dir in extra_path_dirs() {
        let p = dir.join(prog);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Split a candidate argv into (program, args) with the program resolved.
fn resolve(candidate: &[&str]) -> Option<(PathBuf, Vec<String>)> {
    let prog = which(candidate[0])?;
    Some((prog, candidate[1..].iter().map(|s| s.to_string()).collect()))
}

fn probe_available(action: &Action) -> Option<(PathBuf, Vec<String>)> {
    for candidate in action.candidates {
        let Some((prog, args)) = resolve(candidate) else {
            continue;
        };
        if !action.probe_help {
            return Some((prog, args));
        }
        // Drop global flag-only args like -y for the help probe.
        let mut help_args: Vec<String> = args.iter().filter(|a| *a != "-y").cloned().collect();
        help_args.push("--help".into());
        let ok = Command::new(&prog)
            .args(&help_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return Some((prog, args));
        }
    }
    None
}

fn availability(action: &Action, cache: &MutAvailability) -> bool {
    let now = Instant::now();
    {
        let guard = cache.lock().unwrap();
        if let Some((stamp, ok)) = guard.get(action.id) {
            if now.duration_since(*stamp) < PROBE_TTL {
                return *ok;
            }
        }
    }
    let ok = probe_available(action).is_some();
    cache
        .lock()
        .unwrap()
        .insert(action.id.to_string(), (now, ok));
    ok
}

type MutAvailability = Arc<Mutex<HashMap<String, (Instant, bool)>>>;

struct RunResult {
    ok: bool,
    output: String,
}

fn run_action(action: &Action) -> RunResult {
    let Some((prog, args)) = probe_available(action) else {
        return RunResult {
            ok: false,
            output: format!(
                "not installed yet: none of the commands for '{}' is available on PATH",
                action.id
            ),
        };
    };
    let mut child = match Command::new(&prog)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return RunResult {
                ok: false,
                output: format!("failed to start {}: {e}", prog.display()),
            };
        }
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if started.elapsed() > RUN_TIMEOUT {
                    let _ = child.kill();
                    return RunResult {
                        ok: false,
                        output: format!(
                            "{}\n\ntimed out after {} s and was killed",
                            args.join(" "),
                            RUN_TIMEOUT.as_secs()
                        ),
                    };
                }
                thread::sleep(Duration::from_millis(60));
            }
            Err(e) => {
                return RunResult {
                    ok: false,
                    output: format!("wait failed: {e}"),
                };
            }
        }
    }
    let out = child.wait_with_output().ok();
    let mut text = String::new();
    if let Some(o) = out {
        text.push_str(&String::from_utf8_lossy(&o.stdout));
        let err = String::from_utf8_lossy(&o.stderr);
        if !err.trim().is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&err);
        }
        RunResult {
            ok: o.status.success(),
            output: text.trim_end().to_string(),
        }
    } else {
        RunResult {
            ok: false,
            output: "lost child output".into(),
        }
    }
}

fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn littlebit_root() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/share/littlebit")
}

/// Run `littlebit --root ~/.local/share/littlebit <args>` with a wall-clock timeout.
fn run_littlebit(args: &[&str], timeout: Duration) -> Option<String> {
    let prog = which("littlebit")?;
    let mut child = Command::new(&prog)
        .arg("--root")
        .arg(littlebit_root())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut b = Vec::new();
        let _ = out.read_to_end(&mut b);
        b
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let b = reader.join().unwrap_or_default();
                return if st.success() {
                    Some(String::from_utf8_lossy(&b).into_owned())
                } else {
                    None
                };
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return None;
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = reader.join();
                return None;
            }
        }
    }
}

/// Compound packs + multi-seat status as a JSON value (also serves `/api/littlebit?status=1`).
fn tiny_data() -> Value {
    let has_littlebit = which("littlebit").is_some();
    let mut errors: Vec<Value> = Vec::new();
    let mut compounds: Vec<Value> = Vec::new();
    let mut packs_dir = String::new();
    let mut seats: Vec<Value> = Vec::new();
    let mut state_file = String::new();
    let mut count = 0u64;
    let mut up_count = 0u64;
    let mut compounds_ok = false;
    let mut seats_ok = false;
    if !has_littlebit {
        errors.push(Value::Str("littlebit not installed".into()));
    } else {
        match run_littlebit(&["compound", "list", "--json"], LITTLEBIT_TIMEOUT)
            .and_then(|t| jsonlite::parse(&t))
        {
            Some(v) => {
                compounds_ok = true;
                if let Some(a) = v.get("compounds").and_then(Value::as_array) {
                    compounds = a.clone();
                }
                if let Some(s) = v.get("packs_dir").and_then(Value::as_str) {
                    packs_dir = s.to_string();
                }
            }
            None => errors.push(Value::Str(
                "littlebit compound list failed or timed out".into(),
            )),
        }
        match run_littlebit(&["multi", "status", "--json"], LITTLEBIT_TIMEOUT)
            .and_then(|t| jsonlite::parse(&t))
        {
            Some(v) => {
                seats_ok = true;
                if let Some(a) = v.get("seats").and_then(Value::as_array) {
                    seats = a.clone();
                }
                if let Some(s) = v.get("state_file").and_then(Value::as_str) {
                    state_file = s.to_string();
                }
                count = v
                    .get("count")
                    .and_then(Value::as_u64)
                    .unwrap_or(seats.len() as u64);
                up_count = v.get("up_count").and_then(Value::as_u64).unwrap_or(0);
            }
            None => errors.push(Value::Str(
                "littlebit multi status failed or timed out".into(),
            )),
        }
    }
    Value::Obj(vec![
        (
            "ok".into(),
            Value::Bool(has_littlebit && (compounds_ok || seats_ok)),
        ),
        ("littlebit".into(), Value::Bool(has_littlebit)),
        ("compounds".into(), Value::Arr(compounds)),
        ("packs_dir".into(), Value::Str(packs_dir)),
        ("seats".into(), Value::Arr(seats)),
        ("state_file".into(), Value::Str(state_file)),
        ("count".into(), Value::Num(count as f64)),
        ("up_count".into(), Value::Num(up_count as f64)),
        ("errors".into(), Value::Arr(errors)),
    ])
}

fn tiny_section_html() -> String {
    let data = tiny_data();
    let mut html = String::from("<section class=\"tiny\">\n<h2>Tiny models</h2>\n");
    if let Some(errs) = data.get("errors").and_then(Value::as_array) {
        for e in errs {
            if let Some(s) = e.as_str() {
                html.push_str(&format!("<p class=\"desc fail\">{}</p>\n", html_escape(s)));
            }
        }
    }
    let compounds = data
        .get("compounds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let packs_dir = data.get("packs_dir").and_then(Value::as_str).unwrap_or("");
    html.push_str(&format!("<h3>Compound packs ({})", compounds.len()));
    if !packs_dir.is_empty() {
        html.push_str(&format!(" — {}", html_escape(packs_dir)));
    }
    html.push_str("</h3>\n");
    if compounds.is_empty() {
        html.push_str("<p class=\"desc\">No compound packs yet.</p>\n");
    } else {
        html.push_str("<ul class=\"tiny-list\">\n");
        for c in &compounds {
            let pack_id = c.get("pack_id").and_then(Value::as_str).unwrap_or("");
            let name = c.get("name").and_then(Value::as_str).unwrap_or("");
            let sources = c
                .get("sources")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let skills = c.get("skill_count").and_then(Value::as_u64).unwrap_or(0);
            let examples = c.get("example_count").and_then(Value::as_u64).unwrap_or(0);
            let review = c
                .get("review_status")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            html.push_str(&format!(
                "<li><b>{}</b>{} · sources: {} · {} skill(s), {} example(s) · review: {}</li>\n",
                html_escape(pack_id),
                if name.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", html_escape(name))
                },
                html_escape(&sources),
                skills,
                examples,
                html_escape(review)
            ));
        }
        html.push_str("</ul>\n");
    }
    let seats = data
        .get("seats")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let count = data.get("count").and_then(Value::as_u64).unwrap_or(0);
    let up_count = data.get("up_count").and_then(Value::as_u64).unwrap_or(0);
    html.push_str(&format!(
        "<h3>Seats ({} recorded, {} up)</h3>\n",
        count, up_count
    ));
    if seats.is_empty() {
        html.push_str("<p class=\"desc\">No seats recorded.</p>\n");
    } else {
        html.push_str(
            "<table class=\"tiny-table\"><thead><tr><th>Seat</th><th>Status</th><th>Port</th><th>URL</th><th>Model</th></tr></thead><tbody>\n",
        );
        for s in &seats {
            let name = s.get("name").and_then(Value::as_str).unwrap_or("-");
            let up = s.get("up").and_then(Value::as_bool).unwrap_or(false);
            let status =
                s.get("status")
                    .and_then(Value::as_str)
                    .unwrap_or(if up { "up" } else { "down" });
            let port = s.get("port").and_then(Value::as_u64).unwrap_or(0);
            let url = s.get("url").and_then(Value::as_str).unwrap_or("-");
            let model = s.get("model").and_then(Value::as_str).unwrap_or("-");
            html.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>\n",
                html_escape(name),
                html_escape(status),
                port,
                html_escape(url),
                html_escape(model)
            ));
        }
        html.push_str("</tbody></table>\n");
    }
    html.push_str("</section>\n");
    html
}

fn actions_html(cache: &MutAvailability) -> String {
    let mut html = String::new();
    for action in ACTIONS {
        let available = availability(action, cache);
        let badge = if available {
            r#"<span class="badge">ready</span>"#
        } else {
            r#"<span class="badge off">not installed</span>"#
        };
        let disabled = if available { "" } else { " disabled" };
        html.push_str(&format!(
            r#"<form method="post" action="/run/{id}">
  <button class="action" type="submit"{disabled}>
    {badge}<span class="label">{label}</span><span class="desc">{desc}</span>
  </button>
</form>
"#,
            id = action.id,
            label = html_escape(action.label),
            desc = html_escape(action.description),
            disabled = disabled,
            badge = badge,
        ));
    }
    html
}

fn index_page(cache: &MutAvailability) -> String {
    INDEX_HTML
        .replace("<!--ACTIONS-->", &actions_html(cache))
        .replace("<!--TINY-->", &tiny_section_html())
}

fn result_page(action: &Action, res: &RunResult) -> String {
    let (class, status) = if res.ok {
        ("ok", "done")
    } else {
        ("fail", "failed")
    };
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<link rel="icon" type="image/svg+xml" href="/favicon.svg">
<link rel="icon" type="image/png" sizes="32x32" href="/favicon.ico">
<style>
body{{margin:0;padding:20px 16px;font-family:ui-sans-serif,system-ui,sans-serif;background:#0b1220;color:#e8eef7}}
main{{max-width:720px;margin:0 auto}}
h1{{font-size:1.35rem;margin:4px 0 6px}} .{class}{{color:{color}}}
pre{{background:#0a111c;border:1px solid #24354c;border-radius:14px;padding:14px;overflow-x:auto;white-space:pre-wrap;word-break:break-word;font-size:.84rem;line-height:1.45}}
a{{display:inline-block;margin:14px 0 18px;padding:12px 20px;border-radius:12px;background:#22558c;color:#fff;text-decoration:none;font-weight:600}}
</style></head><body><main>
<h1>{label} <span class="{class}">— {status}</span></h1>
<a href="/">← Back to buttons</a>
<pre>{out}</pre>
</main></body></html>"#,
        title = html_escape(action.label),
        label = html_escape(action.label),
        class = class,
        color = if res.ok { "#7ee2a8" } else { "#f0a7a0" },
        status = status,
        out = html_escape(&res.output),
    )
}

struct Request {
    method: String,
    path: String,
    query: String,
    #[allow(dead_code)]
    headers: HashMap<String, String>,
    #[allow(dead_code)]
    body: Vec<u8>,
}

/// Token from `X-Powerkit-Token`, `Authorization: Bearer …`, or `?token=`.
fn request_token(req: &Request) -> Option<String> {
    if let Some(t) = req.headers.get("x-powerkit-token") {
        if !t.is_empty() {
            return Some(t.clone());
        }
    }
    if let Some(a) = req.headers.get("authorization") {
        if let Some(rest) = a.strip_prefix("Bearer ") {
            let rest = rest.trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    for pair in req.query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "token" && !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn authorized(token: Option<&str>, req: &Request) -> bool {
    match token {
        None => true,
        Some(expected) => request_token(req).as_deref() == Some(expected),
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(15))).ok();
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let mut header_end = None;
    while header_end.is_none() {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = Some(pos + 4);
        }
        if buf.len() > 64 * 1024 {
            break;
        }
    }
    let end = header_end?;
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?;
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);
    Some(Request {
        method,
        path,
        query,
        headers,
        body,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn respond(stream: &mut TcpStream, status: &str, content_type: &str, extra: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}Cache-Control: no-store\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

fn respond_bytes(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: max-age=86400\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn handle(mut stream: TcpStream, cache: &MutAvailability, token: Option<&str>) {
    let Some(req) = read_request(&mut stream) else {
        return;
    };
    let method = req.method.as_str();
    let path = req.path.as_str();

    if method == "GET" && path == "/health" {
        respond(
            &mut stream,
            "200 OK",
            "text/plain; charset=utf-8",
            "",
            "ok\n",
        );
        return;
    }

    if method == "GET" && path == "/favicon.ico" {
        respond_bytes(&mut stream, "200 OK", "image/x-icon", FAVICON_ICO);
        return;
    }

    if method == "GET" && path == "/favicon.svg" {
        respond_bytes(&mut stream, "200 OK", "image/svg+xml", FAVICON_SVG);
        return;
    }

    if !authorized(token, &req) {
        respond(
            &mut stream,
            "401 Unauthorized",
            "text/plain; charset=utf-8",
            "",
            "missing or wrong token (send X-Powerkit-Token or ?token=)\n",
        );
        return;
    }

    if method == "GET" && (path == "/" || path == "/index.html") {
        let body = index_page(cache);
        respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", &body);
        return;
    }

    if method == "GET" && path == "/api/actions" {
        let mut body = String::new();
        for action in ACTIONS {
            let available = availability(action, cache);
            body.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                action.id,
                action.label,
                action.description,
                if available { 1 } else { 0 }
            ));
        }
        respond(
            &mut stream,
            "200 OK",
            "text/plain; charset=utf-8",
            "",
            &body,
        );
        return;
    }

    let path_no_query = path.split('?').next().unwrap_or(path);
    if method == "GET" && path_no_query == "/api/littlebit" {
        let body = tiny_data().to_json();
        respond(
            &mut stream,
            "200 OK",
            "application/json; charset=utf-8",
            "",
            &body,
        );
        return;
    }

    if method == "POST" && path.starts_with("/run/") {
        let id = &path["/run/".len()..];
        if let Some(action) = find_action(id) {
            let res = run_action(action);
            let body = result_page(action, &res);
            respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", &body);
        } else {
            respond(
                &mut stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                "",
                "unknown action\n",
            );
        }
        return;
    }

    if method == "POST" && path.starts_with("/api/run/") {
        let id = &path["/api/run/".len()..];
        if let Some(action) = find_action(id) {
            let res = run_action(action);
            let extra = if res.ok {
                "X-Powerkit-Ok: 1\r\n"
            } else {
                "X-Powerkit-Ok: 0\r\n"
            };
            respond(
                &mut stream,
                "200 OK",
                "text/plain; charset=utf-8",
                extra,
                &res.output,
            );
        } else {
            respond(
                &mut stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                "",
                "unknown action\n",
            );
        }
        return;
    }

    respond(
        &mut stream,
        "404 Not Found",
        "text/plain; charset=utf-8",
        "",
        "not found\n",
    );
}

fn main() {
    let mut bind = "0.0.0.0".to_string();
    let mut port: u16 = 8788;
    let mut token = env::var("POWERKIT_HUB_TOKEN")
        .ok()
        .filter(|t| !t.is_empty());
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().unwrap_or_else(|| "0.0.0.0".into()),
            "--port" => {
                port = args.next().and_then(|v| v.parse().ok()).unwrap_or(8788);
            }
            "--token" => match args.next() {
                Some(v) if !v.is_empty() => token = Some(v),
                _ => {
                    eprintln!("powerkit-hub: --token needs a value");
                    std::process::exit(2);
                }
            },
            "--list-actions" => {
                for a in ACTIONS {
                    println!("{}\t{}\t{}", a.id, a.label, a.description);
                }
                return;
            }
            "-h" | "--help" => {
                println!("powerkit-hub [--bind ADDR] [--port PORT] [--token TOKEN]");
                println!("One-click Rust HTTP buttons for the Lobotomy Labs Powerkit stack.");
                println!("  --token TOKEN   Require X-Powerkit-Token header or ?token= on every route except /health");
                println!("                  (or set POWERKIT_HUB_TOKEN; unset = open)");
                println!("Routes: GET /, GET /health, GET /api/actions, GET /api/littlebit?status=1, POST /run/<id>, POST /api/run/<id>");
                return;
            }
            other => {
                eprintln!("powerkit-hub: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let cache: MutAvailability = Arc::new(Mutex::new(HashMap::new()));
    let addr = format!("{bind}:{port}");
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("powerkit-hub: cannot bind {addr}: {e}");
            std::process::exit(1);
        }
    };
    println!("powerkit-hub listening on http://{addr}/");
    // Warm the availability cache once so the first page load is fast.
    for action in ACTIONS {
        let _ = availability(action, &cache);
    }
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let cache = cache.clone();
                let token = token.clone();
                thread::spawn(move || handle(s, &cache, token.as_deref()));
            }
            Err(e) => eprintln!("accept error: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(headers: &[(&str, &str)], query: &str) -> Request {
        Request {
            method: "GET".into(),
            path: "/api/actions".into(),
            query: query.into(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
                .collect(),
            body: Vec::new(),
        }
    }

    #[test]
    fn no_token_configured_allows_everything() {
        assert!(authorized(None, &req(&[], "")));
        assert!(authorized(None, &req(&[("x-powerkit-token", "wrong")], "")));
    }

    #[test]
    fn token_required_when_configured() {
        let r = req(&[], "");
        assert!(!authorized(Some("secret"), &r));
        assert!(!authorized(
            Some("secret"),
            &req(&[("x-powerkit-token", "nope")], "")
        ));
        assert!(!authorized(
            Some("secret"),
            &req(&[("x-powerkit-token", "")], "")
        ));
        assert!(authorized(
            Some("secret"),
            &req(&[("x-powerkit-token", "secret")], "")
        ));
    }

    #[test]
    fn token_accepts_bearer_and_query() {
        let bearer = req(&[("authorization", "Bearer secret")], "");
        assert!(authorized(Some("secret"), &bearer));
        assert!(authorized(
            Some("secret"),
            &req(&[], "status=1&token=secret")
        ));
        assert!(!authorized(
            Some("secret"),
            &req(&[], "status=1&token=other")
        ));
        assert!(!authorized(Some("secret"), &req(&[], "status=1")));
    }
}
