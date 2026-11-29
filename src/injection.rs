//! InjectionNext's control socket: requests, and reading its answers.
//! The app listens on a Unix socket when `mcpServer` is on in its defaults;
//! one JSON line in, one JSON line out, then it closes the connection.

use serde_json::{Value, json};

pub const SOCKET: &str = "/tmp/InjectionNext-control.sock";
pub const APP: &str = "/Applications/InjectionNext.app";
pub const ENABLE_SOCKET: &str = "defaults write com.johnholdsworth.InjectionNext mcpServer -bool true";
pub const DOWNLOAD: &str = "https://github.com/johnno1962/InjectionNext/releases";

pub fn request(action: &str) -> String {
    format!("{}\n", json!({ "action": action }))
}

pub fn watch_request(path: &str) -> String {
    format!("{}\n", json!({ "action": "watch_project", "path": path }))
}

pub fn logs_request(since: f64) -> String {
    format!("{}\n", json!({ "action": "get_logs", "since": since, "limit": 100 }))
}

/// The `data` of a successful answer, or the app's error.
pub fn answer(line: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|e| format!("unreadable answer from InjectionNext: {e}"))?;
    if v["success"].as_bool() == Some(true) {
        Ok(v.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(v["error"].as_str().unwrap_or("InjectionNext refused the request").to_owned())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub connected: bool,
    pub watching: Vec<String>,
    pub last_error: Option<String>,
}

pub fn status(data: &Value) -> Status {
    Status {
        connected: data["has_connected_client"].as_bool().unwrap_or(false),
        watching: data["watching_directories"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default(),
        last_error: data["last_error"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned),
    }
}

/// What happened to a saved file, read from InjectionNext's log.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Recompiled and loaded into the app.
    Injected,
    /// The message to show.
    Failed(String),
}

/// Log lines that end an injection, newest decides. Messages come from
/// InjectionNext (NextCompiler / InjectionServer) and InjectionLite.
pub fn outcome(logs: &[Value]) -> Option<Outcome> {
    let mut result = None;
    for entry in logs {
        let message = entry["message"].as_str().unwrap_or("");
        let failed = ["Recompile failed", "Linking failed", "Codesign failed", "Injection failed", "Could not locate command", "Logs dir not initialised", "Postponing:"]
            .iter()
            .any(|m| message.contains(m));
        if failed {
            // A failure in the same injection wins over an earlier "Compiled".
            result = Some(Outcome::Failed(first_line(message)));
        } else if message.contains("Compiled in") && !matches!(result, Some(Outcome::Failed(_))) {
            result = Some(Outcome::Injected);
        }
    }
    result
}

/// Every message of `logs`, one per line, for the Output tab.
pub fn log_text(logs: &[Value]) -> String {
    logs.iter().filter_map(|e| e["message"].as_str()).map(|m| format!("{m}\n")).collect()
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").trim().trim_start_matches("⚠️").trim().to_owned()
}

/// The status bar state.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// /Applications/InjectionNext.app is missing.
    NotInstalled,
    /// No answer on the socket: the app isn't running, or its socket is off.
    NotRunning,
    /// Running; no app has loaded the injection bundle yet.
    Waiting,
    Connected,
    Injected(String),
    Failed(String),
}

pub fn label(state: &State) -> String {
    match state {
        State::NotInstalled => "Hot Reload: not installed".into(),
        State::NotRunning => "Hot Reload: off".into(),
        State::Waiting => "Hot Reload: waiting for app".into(),
        State::Connected => "Hot Reload: connected".into(),
        State::Injected(file) => format!("Hot Reload: injected {file}"),
        State::Failed(file) => format!("Hot Reload: {file} failed"),
    }
}

pub fn tooltip(state: &State) -> String {
    match state {
        State::NotInstalled => format!("InjectionNext isn't in /Applications. Download it from {DOWNLOAD}.\nClick for setup."),
        State::NotRunning => format!(
            "InjectionNext isn't answering on {SOCKET}.\nStart /Applications/InjectionNext.app; if it is running, turn its control socket on with\n  {ENABLE_SOCKET}\nand restart it. Click to retry."
        ),
        State::Waiting => "InjectionNext is running. Build and run the app (Debug, simulator) to connect.\nClick for details.".into(),
        State::Connected => "The app on the simulator is connected: saving a Swift file injects it.\nClick for details.".into(),
        State::Injected(file) => format!("{file} was recompiled and loaded into the running app.\nClick for details."),
        State::Failed(file) => format!("{file} couldn't be injected. Click to see InjectionNext's log."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logs(messages: &[&str]) -> Vec<Value> {
        messages.iter().map(|m| json!({ "level": "info", "message": m, "timestamp": 1.0 })).collect()
    }

    #[test]
    fn reads_answers() {
        let data = answer(r#"{"success":true,"data":{"has_connected_client":true,"watching_directories":["/p/App"],"last_error":""}}"#).unwrap();
        assert_eq!(status(&data), Status { connected: true, watching: vec!["/p/App".into()], last_error: None });
        assert_eq!(answer(r#"{"success":false,"error":"Missing 'path' parameter"}"#), Err("Missing 'path' parameter".into()));
        assert!(answer("garbage").is_err());
        assert_eq!(status(&Value::Null), Status::default());
    }

    #[test]
    fn requests_are_single_json_lines() {
        assert_eq!(request("status"), "{\"action\":\"status\"}\n");
        let watch: Value = serde_json::from_str(&watch_request("/p/a \"b\"")).unwrap();
        assert_eq!(watch["path"], "/p/a \"b\"");
        assert!(logs_request(12.5).ends_with('\n'));
    }

    #[test]
    fn classifies_injections() {
        assert_eq!(outcome(&logs(&["Platform connected: iPhoneSimulator"])), None);
        assert_eq!(outcome(&logs(&["🔄 [ContentView.swift] Recompiling", "⚡ Compiled in 2946ms"])), Some(Outcome::Injected));
        assert_eq!(
            outcome(&logs(&["⚡ Compiled in 900ms", "Linking failed:\nld: error"])),
            Some(Outcome::Failed("Linking failed:".into()))
        );
        assert_eq!(
            outcome(&logs(&["⚠️ Logs dir not initialised. Edit a file and build your project."])),
            Some(Outcome::Failed("Logs dir not initialised. Edit a file and build your project.".into()))
        );
        assert_eq!(log_text(&logs(&["a", "b"])), "a\nb\n");
    }

    #[test]
    fn labels() {
        assert_eq!(label(&State::Injected("ContentView.swift".into())), "Hot Reload: injected ContentView.swift");
        assert!(tooltip(&State::NotRunning).contains(ENABLE_SOCKET));
    }
}
