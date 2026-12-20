//! Lobotomy Labs Powerkit Android app — native Rust/egui UI with two screens:
//!  - Buttons: POSTs to the companion Rust `powerkit-hub` (default :8788).
//!  - Lobby Group: POSTs a question to the Rust `lobby-hub` (:8790) and shows
//!    the group answer summary + receipt path.
//!
//! No WebView, no Java, no Python, no JavaScript.

// The Android entry point only compiles for the Android target; on host builds the UI code is
// still compiled and tested, so dead-code warnings are expected there.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::Duration;

use eframe::egui;

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: &str = "8788";
const DEFAULT_LOBBY_PORT: &str = "8790";
const EFFORTS: [&str; 4] = ["auto", "low", "medium", "high"];

#[derive(Clone)]
struct ActionInfo {
    id: String,
    label: String,
    description: String,
    available: bool,
}

enum Msg {
    Actions(Vec<ActionInfo>),
    ActionsErr(String),
    Run {
        label: String,
        ok: bool,
        output: String,
    },
    Lobby {
        ok: bool,
        text: String,
    },
}

struct Resp {
    http_ok: bool,
    header_ok: bool,
    body: String,
}

fn http(
    host: &str,
    port: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Result<Resp, String> {
    let addr_str = format!("{host}:{port}");
    let addr: SocketAddr = addr_str
        .parse()
        .map_err(|_| format!("host must be an IP address (got {host})"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("cannot connect to {addr_str}: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(900)))
        .map_err(|e| format!("read timeout: {e}"))?;
    let payload = body.unwrap_or("");
    let content_type = if body.is_some() {
        "Content-Type: application/json\r\n"
    } else {
        ""
    };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n{content_type}Content-Length: {}\r\n\r\n{payload}",
        payload.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write failed: {e}"))?;
    let mut buf = Vec::new();
    stream
        .read_to_end(&mut buf)
        .map_err(|e| format!("read failed: {e}"))?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    let Some(split) = text.find("\r\n\r\n") else {
        return Err(format!("bad HTTP response: {text:.200}"));
    };
    let head = &text[..split];
    let body = text[split + 4..].to_string();
    let status_line = head.lines().next().unwrap_or("");
    let http_ok = status_line.contains(" 200");
    let header_ok = head
        .to_ascii_lowercase()
        .lines()
        .any(|l| l.trim() == "x-powerkit-ok: 1");
    Ok(Resp {
        http_ok,
        header_ok,
        body,
    })
}

fn parse_actions(body: &str) -> Vec<ActionInfo> {
    let mut out = Vec::new();
    for line in body.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 4 {
            out.push(ActionInfo {
                id: parts[0].to_string(),
                label: parts[1].to_string(),
                description: parts[2].to_string(),
                available: parts[3].trim() == "1",
            });
        }
    }
    out
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Find `"key": "..."` and decode the JSON string. Minimal, dependency-free.
fn json_get_string(body: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let bytes = body.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = body[from..].find(&needle) {
        let mut i = from + rel + needle.len();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            from = from + rel + needle.len();
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] != b'"' {
            from = from + rel + needle.len();
            continue;
        }
        i += 1;
        let mut out = String::new();
        let chars: Vec<char> = body[i..].chars().collect();
        let mut j = 0usize;
        while j < chars.len() {
            let c = chars[j];
            if c == '"' {
                return Some(out);
            }
            if c == '\\' && j + 1 < chars.len() {
                j += 1;
                match chars[j] {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{08}'),
                    'f' => out.push('\u{0c}'),
                    'u' => {
                        let mut code = String::new();
                        for _ in 0..4 {
                            if j + 1 < chars.len() {
                                j += 1;
                                code.push(chars[j]);
                            }
                        }
                        if let Ok(cp) = u32::from_str_radix(&code, 16) {
                            if let Some(ch) = char::from_u32(cp) {
                                out.push(ch);
                            }
                        }
                    }
                    other => out.push(other),
                }
            } else {
                out.push(c);
            }
            j += 1;
        }
        return Some(out);
    }
    None
}

/// Turn the hub's JSON response into (ok, display text).
fn parse_hub_response(body: &str) -> (bool, String) {
    let ok = body.contains("\"ok\":true");
    if ok {
        let summary = json_get_string(body, "summary").unwrap_or_default();
        let receipt = json_get_string(body, "receipt").unwrap_or_default();
        if !summary.trim().is_empty() {
            let mut text = summary;
            if !receipt.trim().is_empty() && !text.contains("Receipt —") {
                text.push_str("\n\nReceipt: ");
                text.push_str(&receipt);
            }
            return (true, text);
        }
        let raw = json_get_string(body, "raw");
        return (true, raw.unwrap_or_else(|| body.to_string()));
    }
    let err = json_get_string(body, "error").unwrap_or_else(|| {
        if body.trim().is_empty() {
            "hub returned an empty response".to_string()
        } else {
            body.to_string()
        }
    });
    (false, err)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Buttons,
    Lobby,
}

struct App {
    screen: Screen,
    host: String,
    port: String,
    actions: Vec<ActionInfo>,
    status: String,
    log: String,
    busy: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    first_load: bool,
    // Lobby Group screen state
    lobby_port: String,
    lobby_question: String,
    lobby_users: u32,
    lobby_effort: usize,
    lobby_busy: bool,
    lobby_status: String,
    lobby_result: String,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = channel();
        let mut app = App {
            screen: Screen::Lobby,
            host: DEFAULT_HOST.to_string(),
            port: DEFAULT_PORT.to_string(),
            actions: Vec::new(),
            status: "Loading buttons…".to_string(),
            log: String::new(),
            busy: false,
            tx,
            rx,
            first_load: true,
            lobby_port: DEFAULT_LOBBY_PORT.to_string(),
            lobby_question: String::new(),
            lobby_users: 1,
            lobby_effort: 0,
            lobby_busy: false,
            lobby_status: "Ready. Ask a question for the group.".to_string(),
            lobby_result: String::new(),
        };
        app.refresh(cc.egui_ctx.clone());
        app
    }

    fn refresh(&mut self, ctx: egui::Context) {
        let host = self.host.trim().to_string();
        let port = self.port.trim().to_string();
        let tx = self.tx.clone();
        self.status = format!("Loading buttons from {host}:{port}…");
        thread::spawn(move || {
            let msg = match http(&host, &port, "GET", "/api/actions", None) {
                Ok(r) if r.http_ok => Msg::Actions(parse_actions(&r.body)),
                Ok(r) => Msg::ActionsErr(format!("hub HTTP error: {}", r.body.trim())),
                Err(e) => Msg::ActionsErr(e),
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn run(&mut self, action: ActionInfo, ctx: egui::Context) {
        let host = self.host.trim().to_string();
        let port = self.port.trim().to_string();
        let tx = self.tx.clone();
        let label = action.label.clone();
        self.busy = true;
        self.status = format!("Running {}…", action.label);
        thread::spawn(move || {
            let msg = match http(
                &host,
                &port,
                "POST",
                &format!("/api/run/{}", action.id),
                None,
            ) {
                Ok(r) => Msg::Run {
                    label,
                    ok: r.http_ok && r.header_ok,
                    output: r.body,
                },
                Err(e) => Msg::Run {
                    label,
                    ok: false,
                    output: e,
                },
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn ask_group(&mut self, ctx: egui::Context) {
        let question = self.lobby_question.trim().to_string();
        if question.is_empty() {
            self.lobby_status = "Type a question first.".to_string();
            return;
        }
        let host = self.host.trim().to_string();
        let port = self.lobby_port.trim().to_string();
        let users = self.lobby_users.clamp(1, 64);
        let effort = EFFORTS[self.lobby_effort.min(EFFORTS.len() - 1)];
        let payload = format!(
            "{{\"question\":\"{}\",\"users\":{},\"profiles\":\"auto\",\"effort\":\"{}\"}}",
            json_escape(&question),
            users,
            effort
        );
        let tx = self.tx.clone();
        self.lobby_busy = true;
        self.lobby_status = format!(
            "Asking the group on {host}:{port} (users={users}, effort={effort})… this can take a few minutes."
        );
        self.lobby_result.clear();
        thread::spawn(move || {
            let msg = match http(&host, &port, "POST", "/ask", Some(&payload)) {
                Ok(r) => {
                    let (ok, text) = parse_hub_response(&r.body);
                    if r.http_ok || body_has_result(&r.body) {
                        let text = if ok { text } else { format!("Error: {text}") };
                        Msg::Lobby { ok, text }
                    } else {
                        Msg::Lobby {
                            ok: false,
                            text: format!("Error: HTTP {}", r.body.trim()),
                        }
                    }
                }
                Err(e) => Msg::Lobby {
                    ok: false,
                    text: format!("Error: {e}"),
                },
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn drain(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Actions(actions) => {
                    let ready = actions.iter().filter(|a| a.available).count();
                    self.status = format!("{} button(s), {} ready", actions.len(), ready);
                    self.actions = actions;
                    self.first_load = false;
                }
                Msg::ActionsErr(e) => {
                    self.first_load = false;
                    self.status = format!("Hub unreachable: {e}");
                }
                Msg::Run { label, ok, output } => {
                    self.busy = false;
                    self.status = format!("{} — {}", label, if ok { "done" } else { "failed" });
                    self.log.push_str(&format!(
                        "\n── {label} — {} ──\n{}\n",
                        if ok { "done" } else { "failed" },
                        output.trim_end()
                    ));
                }
                Msg::Lobby { ok, text } => {
                    self.lobby_busy = false;
                    self.lobby_status = if ok {
                        "Done".to_string()
                    } else {
                        "Failed".to_string()
                    };
                    self.lobby_result = text;
                }
            }
        }
    }
}

fn body_has_result(body: &str) -> bool {
    body.contains("\"ok\":")
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain();
        let ctx = ui.ctx().clone();
        // Reserve space for the Android status bar.
        egui::Panel::top("status_space").show(ui, |ui| {
            ui.set_height(26.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                let buttons = egui::Button::new(egui::RichText::new("Buttons").size(16.0))
                    .selected(self.screen == Screen::Buttons);
                if ui.add(buttons).clicked() {
                    self.screen = Screen::Buttons;
                }
                let lobby = egui::Button::new(egui::RichText::new("Lobby Group").size(16.0))
                    .selected(self.screen == Screen::Lobby);
                if ui.add(lobby).clicked() {
                    self.screen = Screen::Lobby;
                }
                ui.label(
                    egui::RichText::new("Lobotomy Labs Powerkit")
                        .size(13.0)
                        .color(egui::Color32::from_rgb(147, 168, 194)),
                );
            });
            ui.separator();
            match self.screen {
                Screen::Buttons => self.buttons_ui(ui, &ctx),
                Screen::Lobby => self.lobby_ui(ui, &ctx),
            }
        });
    }
}

impl App {
    fn buttons_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading(egui::RichText::new("Lobotomy Labs Powerkit").size(26.0));
        ui.label("One tap runs the installed Rust tools; output shows below.");
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Host");
            ui.add(
                egui::TextEdit::singleline(&mut self.host)
                    .desired_width(170.0)
                    .hint_text("192.168.1.10"),
            );
            ui.label("Port");
            ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(64.0));
        });
        ui.horizontal(|ui| {
            if ui.button("Refresh buttons").clicked() {
                self.refresh(ctx.clone());
            }
            if self.busy {
                ui.spinner();
            }
        });
        ui.label(egui::RichText::new(&self.status).size(14.0));
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            let width = ui.available_width();
            let mut clicked: Option<ActionInfo> = None;
            for action in &self.actions {
                let color = if action.available {
                    egui::Color32::from_rgb(242, 247, 255)
                } else {
                    egui::Color32::from_rgb(140, 150, 165)
                };
                let text = egui::RichText::new(&action.label).size(20.0).color(color);
                let btn = egui::Button::new(text).min_size(egui::vec2(width, 60.0));
                let resp = ui.add_enabled(action.available && !self.busy, btn);
                if resp.clicked() {
                    clicked = Some(action.clone());
                }
                let badge = if action.available {
                    "ready"
                } else {
                    "not installed"
                };
                ui.label(
                    egui::RichText::new(format!("{}  ·  {badge}", action.description))
                        .size(13.0)
                        .color(egui::Color32::from_rgb(147, 168, 194)),
                );
                ui.add_space(8.0);
            }
            if let Some(action) = clicked {
                self.run(action, ctx.clone());
            }
            if self.actions.is_empty() {
                ui.label("No buttons loaded. Check the host/port and tap Refresh buttons.");
            }
            if !self.log.is_empty() {
                ui.separator();
                ui.heading(egui::RichText::new("Output").size(20.0));
                ui.add(
                    egui::Label::new(egui::RichText::new(self.log.trim()).monospace().size(13.0))
                        .wrap(),
                );
            }
        });
    }

    fn lobby_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading(egui::RichText::new("Lobby Group").size(26.0));
        ui.label("Ask a group of Lobotomy Labs profiles; the Rust lobby-hub runs lobby group ask.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Host");
            ui.add(
                egui::TextEdit::singleline(&mut self.host)
                    .desired_width(170.0)
                    .hint_text("192.168.1.10"),
            );
            ui.label("Port");
            ui.add(egui::TextEdit::singleline(&mut self.lobby_port).desired_width(64.0));
        });
        ui.add_space(6.0);
        ui.label("Question");
        ui.add(
            egui::TextEdit::multiline(&mut self.lobby_question)
                .desired_width(f32::INFINITY)
                .desired_rows(5)
                .hint_text("What should the group work out? (max 4000 chars)"),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("People / agents active");
            if ui.button("−").clicked() {
                self.lobby_users = self.lobby_users.saturating_sub(1).max(1);
            }
            ui.label(
                egui::RichText::new(format!("{}", self.lobby_users))
                    .size(20.0)
                    .strong(),
            );
            if ui.button("+").clicked() {
                self.lobby_users = (self.lobby_users + 1).min(64);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Effort");
            egui::ComboBox::from_id_salt("lobby_effort")
                .selected_text(EFFORTS[self.lobby_effort.min(EFFORTS.len() - 1)])
                .show_ui(ui, |ui| {
                    for (i, e) in EFFORTS.iter().enumerate() {
                        ui.selectable_value(&mut self.lobby_effort, i, *e);
                    }
                });
            ui.label("Profiles: auto");
        });
        ui.add_space(6.0);
        let width = ui.available_width();
        let ask = egui::Button::new(egui::RichText::new("Ask group").size(22.0))
            .min_size(egui::vec2(width, 64.0));
        if ui.add_enabled(!self.lobby_busy, ask).clicked() {
            self.ask_group(ctx.clone());
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if self.lobby_busy {
                ui.spinner();
            }
            ui.label(egui::RichText::new(&self.lobby_status).size(14.0));
        });
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            if !self.lobby_result.is_empty() {
                ui.heading(egui::RichText::new("Result").size(18.0));
                ui.add(
                    egui::Label::new(egui::RichText::new(self.lobby_result.trim()).size(15.0))
                        .wrap(),
                );
            } else {
                ui.label(
                    egui::RichText::new("No answer yet — type a question and tap Ask group.")
                        .size(14.0)
                        .color(egui::Color32::from_rgb(147, 168, 194)),
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hub_summary_and_error() {
        let ok = r#"{"ok":true,"result":{"x":1},"summary":"Plan — a\nAnswer — a\n  hi","receipt":"/tmp/r.json"}"#;
        let (flag, text) = parse_hub_response(ok);
        assert!(flag);
        assert!(text.contains("Plan — a"));
        assert!(text.contains("Answer — a"));
        let err = r#"{"ok":false,"code":"lobby_missing","error":"lobby group not installed yet"}"#;
        let (flag, text) = parse_hub_response(err);
        assert!(!flag);
        assert_eq!(text, "lobby group not installed yet");
    }

    #[test]
    fn escapes_question_for_json() {
        assert_eq!(json_escape("a \"b\"\n\\"), "a \\\"b\\\"\\n\\\\");
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    let options = eframe::NativeOptions {
        android_app: Some(app),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Lobotomy Labs Powerkit",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    );
}
