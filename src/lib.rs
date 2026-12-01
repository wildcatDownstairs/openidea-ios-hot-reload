//! iOS Hot Reload for OpenIDEA: drives InjectionNext (github.com/johnno1962/InjectionNext)
//! for apps running in the iOS Simulator. InjectionNext watches the Swift sources,
//! recompiles a saved file from the build log and loads it into the running app;
//! this plugin sets the project up, tells InjectionNext which folders to watch,
//! and shows its state in the status bar.

pub mod injection;
pub mod setup;

use injection::{Outcome, State};
use openidea_plugin::host::{self, fs};
use openidea_plugin::{Context, Error, Event, EventKind, Invocation, LogLevel, Plugin, Project, StatusItem, StatusMenuEntry, register_plugin};
use serde_json::Value;

const ITEM: &str = "hot-reload";
const OUTPUT: &str = "iOS Hot Reload";
/// How long to wait for InjectionNext to finish a saved file (a command or event gets 5 s).
const WAIT_MS: u64 = 4000;

#[derive(Default)]
pub struct HotReload;

/// One request on InjectionNext's control socket; the answer's `data`.
fn call(request: &str) -> Result<Value, String> {
    let conn = host::ipc_connect(injection::SOCKET).map_err(|e| e.to_string())?;
    conn.write(request.as_bytes()).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    // The app answers with one line and closes the connection.
    while !bytes.contains(&b'\n') {
        let chunk = conn.read(64 * 1024, 2000).map_err(|e| e.to_string())?;
        if chunk.is_empty() {
            break;
        }
        bytes.extend(chunk);
    }
    injection::answer(&String::from_utf8_lossy(&bytes))
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn installed() -> Option<bool> {
    match fs::stat(injection::APP) {
        Ok(_) => Some(true),
        Err(Error::NotFound(_)) => Some(false),
        // No `fs.read` grant: can't tell.
        Err(_) => None,
    }
}

/// The open projects that hold an Xcode project, the invoking window's first.
fn xcode_projects(ctx: &Invocation) -> Vec<(Project, String)> {
    let mut all: Vec<Project> = ctx.project().into_iter().collect();
    all.extend(host::projects().unwrap_or_default());
    let mut out: Vec<(Project, String)> = Vec::new();
    for p in all {
        let Ok(root) = p.root() else { continue };
        if out.iter().any(|(_, r)| *r == root) {
            continue;
        }
        if p.find_files("**/*.xcodeproj/project.pbxproj", 1).is_ok_and(|f| !f.is_empty()) {
            out.push((p, root));
        }
    }
    out
}

/// Folders InjectionNext should watch for `project`, and Swift files it can't cover.
fn folders_to_watch(project: &Project, root: &str) -> (Vec<String>, Vec<String>) {
    let containers: Vec<String> = ["**/*.xcodeproj/project.pbxproj", "**/*.xcworkspace/contents.xcworkspacedata"]
        .iter()
        .flat_map(|g| project.find_files(g, 200).unwrap_or_default())
        // …/App.xcodeproj/project.pbxproj → the folder holding App.xcodeproj
        .map(|f| setup::parent(setup::parent(&f)).to_owned())
        .collect();
    let swift = project.find_files("**/*.swift", 20_000).unwrap_or_default();
    setup::watch_folders(root, &containers, &swift)
}

/// Asks InjectionNext to watch the folders it doesn't watch yet; the current status.
fn ensure_watching(ctx: &Invocation) -> Result<injection::Status, String> {
    let mut status = injection::status(&call(&injection::request("status"))?);
    let covered = |watching: &[String], folder: &str| {
        watching.iter().any(|w| folder == w || folder.starts_with(&format!("{w}/")) || w.starts_with(&format!("{folder}/")))
    };
    let mut folders = setup::setting_lines(&host::setting_string("extraWatchFolders").unwrap_or_default());
    for (project, root) in xcode_projects(ctx) {
        // Listing the sources is the costly part: only when nothing of this project is watched
        // (first time, or InjectionNext was restarted).
        if !covered(&status.watching, &root) {
            folders.extend(folders_to_watch(&project, &root).0);
        }
    }
    for folder in folders {
        if !covered(&status.watching, &folder) {
            call(&injection::watch_request(&folder))?;
            status.watching.push(folder);
        }
    }
    Ok(status)
}

fn show(state: &State) {
    let item = StatusItem {
        text: injection::label(state),
        tooltip: Some(injection::tooltip(state)),
        command: Some("status".into()),
    };
    // A click opens this menu instead of running `command`.
    let menu = [
        StatusMenuEntry::action("Show Status", "status"),
        StatusMenuEntry::action("Set Up Hot Reload…", "setup"),
    ];
    // Only in the window the event or command came from; the global item otherwise.
    if host::set_window_status_item_menu(ITEM, &item, &menu).is_err() {
        let _ = host::set_status_item_menu(ITEM, &item, &menu);
    }
}

fn current_state(ctx: &Invocation) -> (State, Option<injection::Status>) {
    if installed() == Some(false) {
        return (State::NotInstalled, None);
    }
    match ensure_watching(ctx) {
        Ok(status) => (if status.connected { State::Connected } else { State::Waiting }, Some(status)),
        Err(e) => {
            host::log(LogLevel::Info, &format!("InjectionNext: {e}"));
            (State::NotRunning, None)
        }
    }
}

fn refresh(ctx: &Invocation) -> State {
    let (state, _) = current_state(ctx);
    if xcode_projects(ctx).is_empty() {
        let _ = host::remove_window_status_item(ITEM);
    } else {
        show(&state);
    }
    state
}

/// After a Swift file is saved: InjectionNext's own watcher picks it up; follow
/// its log until it reports the result, and show it.
fn follow_injection(path: &str, ctx: &Invocation) {
    // Events of an idle plugin are batched for up to 2 s, and a busy machine delays them more.
    let since = now() - 5.0;
    let (state, status) = current_state(ctx);
    if !status.is_some_and(|s| s.connected) {
        show(&state);
        return;
    }
    let file = setup::file_name(path).to_owned();
    show(&State::Connected);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(WAIT_MS);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(400));
        let Ok(data) = call(&injection::logs_request(since)) else { break };
        let logs = data["logs"].as_array().cloned().unwrap_or_default();
        match injection::outcome(&logs) {
            Some(Outcome::Injected) => {
                let _ = host::output_append(OUTPUT, &injection::log_text(&logs));
                show(&State::Injected(file));
                return;
            }
            Some(Outcome::Failed(message)) => {
                let _ = host::output_append(OUTPUT, &injection::log_text(&logs));
                show(&State::Failed(file.clone()));
                let error = call(&injection::request("get_last_error"))
                    .ok()
                    .and_then(|d| d["error"].as_str().map(str::to_owned))
                    .filter(|e| e != "No error.");
                let _ = host::output_append(OUTPUT, &format!("{}\n", error.unwrap_or(message)));
                return;
            }
            None => {}
        }
    }
    // Still compiling (or nothing to do for this file): the next save or a click updates it.
}

fn status_report(ctx: &Invocation) -> String {
    let (state, status) = current_state(ctx);
    let mut out = format!("{}\n{}\n", injection::label(&state), injection::tooltip(&state));
    if let Some(status) = status {
        out.push_str("\nInjectionNext watches:\n");
        for w in &status.watching {
            out.push_str(&format!("  {w}\n"));
        }
        if let Some(e) = status.last_error {
            out.push_str(&format!("\nLast error:\n{e}\n"));
        }
        if let Ok(data) = call(&injection::logs_request(now() - 600.0)) {
            let logs = data["logs"].as_array().cloned().unwrap_or_default();
            out.push_str("\nInjectionNext log (last 10 minutes):\n");
            out.push_str(&injection::log_text(&logs));
        }
    }
    for (project, root) in xcode_projects(ctx) {
        let uncovered = folders_to_watch(&project, &root).1;
        if !uncovered.is_empty() {
            out.push_str(&format!(
                "\nThese files are next to an Xcode project and can't be watched without letting InjectionNext edit the .pbxproj; move them into a subfolder:\n  {}\n",
                uncovered.join("\n  ")
            ));
        }
    }
    show(&state);
    out
}

/// The set-up plan for one Xcode project and the edits it makes.
struct Plan {
    text: String,
    writes: Vec<(String, String)>,
}

fn plan(project: &Project, pbxproj_path: &str) -> Result<Plan, Error> {
    let pbxproj = project.read_file(pbxproj_path)?;
    let root = project.root()?;
    let short = |p: &str| setup::relative(&root, p);
    let project_dir = setup::parent(setup::parent(pbxproj_path)).to_owned();
    let name = setup::file_name(setup::parent(pbxproj_path)).to_owned();
    let mut text = String::new();
    let mut writes = Vec::new();
    let mut step = 0;
    let mut next = |text: &mut String, s: &str| {
        step += 1;
        text.push_str(&format!("\n{step}. {s}\n"));
    };

    // 1. Build settings, in an xcconfig.
    let xcconfig_path = format!("{project_dir}/{}", setup::XCCONFIG_NAME);
    let exists = project.stat(&xcconfig_path).is_ok();
    next(&mut text, &format!("Build settings (Debug only) in {}:", setup::XCCONFIG_NAME));
    text.push_str(&indent(setup::XCCONFIG));
    if exists {
        text.push_str("   Already there; left as it is.\n");
    } else {
        text.push_str("   → creates the file.\n");
        writes.push((xcconfig_path.clone(), setup::XCCONFIG.to_owned()));
    }
    let candidates = project.find_files("**/*.xcconfig", 200).unwrap_or_default();
    let bases = setup::base_xcconfigs(&pbxproj, &candidates);
    if setup::references_hot_reload_xcconfig(&pbxproj) {
        text.push_str(&format!("   {name} already uses it.\n"));
    } else if !bases.is_empty() {
        text.push_str("   Your configurations already have base .xcconfig files; adds to each:\n");
        for base in bases {
            let include = setup::relative(setup::parent(base), &xcconfig_path);
            let current = project.read_file(base)?;
            match setup::with_include(&current, &include) {
                Some(updated) => {
                    text.push_str(&format!("     {}: #include? \"{include}\"\n", short(base)));
                    writes.push((base.clone(), updated));
                }
                None => text.push_str(&format!("     {}: already includes it\n", short(base))),
            }
        }
    } else {
        text.push_str(&format!(
            "   You do this in Xcode (the plugin doesn't edit {name}/project.pbxproj): select the project › Info › Configurations, and for Debug set the app target's configuration file to \"HotReload\". If {name} sets Other Linker Flags itself, keep $(inherited) in them.\n"
        ));
    }
    if setup::has_interposable(&pbxproj) {
        text.push_str(&format!("   ({name} already has -interposable in its own settings.)\n"));
    }

    // 2. The Swift file that loads InjectionNext and redraws SwiftUI views.
    let swift = project.find_files("**/*.swift", 5000).unwrap_or_default();
    let already = swift.iter().find(|f| setup::file_name(f) == setup::SWIFT_NAME).cloned();
    next(&mut text, &format!("{} (loads InjectionNext in Debug simulator builds, redraws SwiftUI views):", setup::SWIFT_NAME));
    match already {
        Some(path) => text.push_str(&format!("   Already at {}; left as it is.\n", short(&path))),
        None => {
            let entry = swift
                .iter()
                .filter(|f| f.starts_with(&format!("{project_dir}/")))
                .find(|f| project.read_file(f).is_ok_and(|s| setup::is_app_entry(&s)));
            match entry {
                Some(entry) => {
                    let path = format!("{}/{}", setup::parent(entry), setup::SWIFT_NAME);
                    text.push_str(&format!("   → creates {}\n", short(&path)));
                    if !setup::uses_synchronized_folders(&pbxproj) {
                        text.push_str(&format!(
                            "   {name} lists its files one by one: add it to the app target in Xcode (File › Add Files to…).\n"
                        ));
                    }
                    writes.push((path, setup::SWIFT.to_owned()));
                }
                None => text.push_str(&format!(
                    "   No @main app file found under {}; add templates/HotReload.swift from the plugin's repository to your app target yourself.\n",
                    short(&project_dir)
                )),
            }
        }
    }

    // 3. What the views need.
    next(&mut text, "In each SwiftUI view you want redrawn (you edit these):");
    text.push_str(&indent(setup::VIEW_SNIPPET));
    text.push_str("   UIKit only: call `_ = InjectionObserver.shared` once at launch, and implement `@objc func injected()` on view controllers to rebuild them.\n");

    // 4. InjectionNext itself.
    next(&mut text, "InjectionNext.app:");
    match installed() {
        Some(true) => text.push_str("   Installed.\n"),
        Some(false) => text.push_str(&format!("   Not installed: download it from {}, move it to /Applications.\n", injection::DOWNLOAD)),
        None => text.push_str("   (Can't check /Applications without the fs.read grant.)\n"),
    }
    text.push_str(&format!(
        "   Turn on its control socket once (the status bar reads it), then start it:\n     {}\n   Don't use its \"Launch Xcode\" or \"Watch Project\": this plugin tells it what to watch. If it ever offers to patch {name}, choose \"No Thanks\"; the xcconfig does that.\n",
        injection::ENABLE_SOCKET
    ));
    text.push_str("\nThen build and run the app (Debug, on a simulator) once. Saving a Swift file updates the running app.\n");
    Ok(Plan { text, writes })
}

fn indent(s: &str) -> String {
    s.lines().map(|l| format!("     {l}\n")).collect()
}

fn set_up(ctx: &Invocation) -> Result<Option<String>, Error> {
    let projects = xcode_projects(ctx);
    // (index into `projects`, path of a project.pbxproj); projects of dependencies (Pods) aren't the app.
    let mut pbxprojs: Vec<(usize, String)> = Vec::new();
    for (i, (p, _)) in projects.iter().enumerate() {
        for f in p.find_files("**/*.xcodeproj/project.pbxproj", 50)? {
            if !f.contains("/Pods/") {
                pbxprojs.push((i, f));
            }
        }
    }
    let (index, pbxproj) = match pbxprojs.len() {
        0 => return Err(Error::Failed("No Xcode project (.xcodeproj) in the open projects.".into())),
        1 => pbxprojs.remove(0),
        _ => {
            let items: Vec<_> = pbxprojs
                .iter()
                .enumerate()
                .map(|(i, (_, f))| openidea_plugin::PickItem::new(&i.to_string(), setup::parent(f)))
                .collect();
            let Some(key) = host::pick("Set up hot reload for", &items)? else { return Err(Error::Cancelled) };
            pbxprojs.remove(key.parse::<usize>().map_err(|_| Error::Cancelled)?)
        }
    };
    let project = &projects[index].0;
    let plan = plan(project, &pbxproj)?;
    let _ = host::output_clear(OUTPUT);
    let _ = host::output_append(OUTPUT, &format!("Hot reload for {}\n{}", setup::file_name(setup::parent(&pbxproj)), plan.text));
    let _ = host::output_reveal(OUTPUT);
    if plan.writes.is_empty() {
        return Ok(Some("Nothing to change in the project; the remaining steps are in the iOS Hot Reload output.".into()));
    }
    let root = project.root()?;
    let files: Vec<_> = plan.writes.iter().map(|(p, _)| format!("  {}", setup::relative(&root, p))).collect();
    let body = format!(
        "Write these files? Every setting applies to Debug only.\n\n{}\n\nThe full plan, with the steps you do yourself, is in the iOS Hot Reload output.",
        files.join("\n")
    );
    if !host::confirm("Set Up Hot Reload", &body)? {
        return Err(Error::Cancelled);
    }
    for (path, text) in &plan.writes {
        project.write_file(path, text)?;
    }
    let _ = host::output_append(OUTPUT, &format!("\nWrote:\n{}\n", files.join("\n")));
    refresh(ctx);
    Ok(Some(format!("Wrote {} file(s). The remaining steps are in the iOS Hot Reload output.", plan.writes.len())))
}

impl Plugin for HotReload {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
        // Only Swift saves wake the plugin.
        let _ = host::subscribe_paths(EventKind::FileSaved.name(), &["**/*.swift"]);
        let _ = host::subscribe(EventKind::EditorFocused);
        Ok(())
    }

    fn run_command(&mut self, id: &str, ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            "setup" => set_up(ctx),
            "status" => {
                let report = status_report(ctx);
                let _ = host::output_clear(OUTPUT);
                let _ = host::output_append(OUTPUT, &report);
                let _ = host::output_reveal(OUTPUT);
                Ok(None)
            }
            _ => Err(Error::NotFound(id.into())),
        }
    }

    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        let saved = events.iter().rev().find_map(|e| match e {
            Event::FileSaved(path) if path.ends_with(".swift") => Some(path.clone()),
            _ => None,
        });
        match saved {
            Some(path) => follow_injection(&path, ctx),
            None => {
                refresh(ctx);
            }
        }
    }
}

register_plugin!(HotReload);
