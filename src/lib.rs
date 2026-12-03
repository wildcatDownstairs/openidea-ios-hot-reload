//! iOS Hot Reload for OpenIDEA: drives InjectionNext (github.com/johnno1962/InjectionNext)
//! for apps running in the iOS Simulator. InjectionNext watches the Swift sources,
//! recompiles a saved file from the build log and loads it into the running app;
//! this plugin sets the project up, tells InjectionNext which folders to watch,
//! and shows its state in the status bar.

pub mod injection;
pub mod setup;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use injection::{Outcome, State};
use openidea_plugin::host::{self, fs};
use openidea_plugin::{
    ContentTab, Context, Error, Event, EventKind, Invocation, LogLevel, NotificationAction,
    NotificationLevel, Plugin, Project, StatusItem, StatusMenuEntry, register_plugin,
};
use serde_json::Value;

const ITEM: &str = "hot-reload";
const OUTPUT: &str = "iOS Hot Reload";
const CHECKLIST: &str = "ios-hot-reload-checklist";
/// How long to follow InjectionNext after a save, and to wait for the app after a build.
const WAIT_MS: u64 = 10_000;
const CONNECT_MS: u64 = 20_000;

#[derive(Default)]
pub struct HotReload {
    /// Project roots whose window watches InjectionNext's defaults.
    watched: HashSet<String>,
}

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
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// `defaults <args>` (the `process:defaults` grant): its output, trimmed.
fn defaults(args: &[&str]) -> Result<String, Error> {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let out = host::run_process("defaults", &args, None)?;
    match out.status {
        Some(0) => Ok(out.stdout.trim().to_owned()),
        _ => Err(Error::Failed(out.stderr.trim().to_owned())),
    }
}

fn read_default(key: &str) -> Result<String, Error> {
    defaults(&["read", injection::DOMAIN, key])
}

/// The DerivedData folders (`~/Library/Developer/Xcode/DerivedData/<Name>-<hash>`) of the
/// open Xcode projects, the invoking window's first: Xcode, and the IDE's Xcode runs, build
/// there, and each folder's info.plist names its project or workspace.
fn open_derived_data(ctx: &Invocation) -> Vec<String> {
    let Ok(entries) = fs::read_dir(injection::DERIVED_DATA) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (project, _) in xcode_projects(ctx) {
        let containers: Vec<String> = [
            "**/*.xcodeproj/project.pbxproj",
            "**/*.xcworkspace/contents.xcworkspacedata",
        ]
        .iter()
        .flat_map(|g| project.find_files(g, 50).unwrap_or_default())
        .map(|f| setup::parent(&f).to_owned())
        .filter(|c| !c.contains(".xcodeproj/") && !c.contains("/Pods/"))
        .collect();
        for container in &containers {
            let stem = setup::file_name(container)
                .rsplit_once('.')
                .map_or("", |(s, _)| s);
            for e in entries
                .iter()
                .filter(|e| e.name.starts_with(&format!("{stem}-")))
            {
                let dd = format!("{}/{}", injection::DERIVED_DATA, e.name);
                let plist = fs::read_file(&format!("{dd}/info.plist")).unwrap_or_default();
                if injection::workspace_path(&plist).as_deref() == Some(container.as_str())
                    && !out.contains(&dd)
                {
                    out.push(dd);
                }
            }
        }
    }
    out
}

/// Set when rewriting a build log was denied: the checklist then asks for `fs.write`.
static LOG_WRITE_DENIED: AtomicBool = AtomicBool::new(false);

/// InjectionNext reads compile commands from the last build log its file watcher saw (it
/// saves it in its defaults). When the app was built while InjectionNext wasn't running,
/// that log belongs to another build, often a deleted one, and every save fails with
/// "Could not locate command". When the log isn't one of an open project, this points
/// InjectionNext at the window's project: rewriting its newest build log as it is (an atomic
/// replace, which the watcher sees as a new file; a changed modification time alone it
/// ignores) makes the watcher take that log. `force` (after a save failed for that reason)
/// also takes it from another open project. The folder, when it did.
fn point_at_app_build(ctx: &Invocation, force: bool) -> Option<String> {
    let logs = read_default(injection::LOGS_KEY).unwrap_or_default();
    let current =
        injection::derived_data(&logs).map(|d| d.rsplit('/').next().unwrap_or(d).to_owned());
    let open = open_derived_data(ctx);
    // Compared by folder name: the defaults hold absolute paths, the list `~/…` ones.
    let checked = if force {
        &open[..open.len().min(1)]
    } else {
        &open[..]
    };
    if checked
        .iter()
        .any(|dd| current.as_deref() == Some(setup::file_name(dd)))
    {
        return None;
    }
    let dd = open.into_iter().next()?;
    let dir = format!("{dd}/Logs/Build");
    let newest = fs::read_dir(&dir)
        .ok()?
        .into_iter()
        .filter(|e| e.name.ends_with(".xcactivitylog"))
        .filter_map(|e| {
            let path = format!("{dir}/{}", e.name);
            fs::stat(&path).ok()?.modified.map(|m| (m, path))
        })
        .max()?
        .1;
    // A call gets 5 s; an open task gives it up to 60 s.
    let _task = host::begin_task(
        "Hot reload: pointing InjectionNext at the app's build log",
        false,
    );
    let bytes = fs::read_bytes(&newest).ok()?;
    if let Err(e) = fs::write_bytes(&newest, &bytes) {
        LOG_WRITE_DENIED.store(matches!(e, Error::Denied(_)), Ordering::Relaxed);
        host::log(LogLevel::Info, &format!("rewriting {newest}: {e}"));
        return None;
    }
    LOG_WRITE_DENIED.store(false, Ordering::Relaxed);
    let name = setup::file_name(&dd).to_owned();
    for _ in 0..10 {
        sleep(300);
        let now = read_default(injection::LOGS_KEY).unwrap_or_default();
        if injection::derived_data(&now).is_some_and(|d| d.ends_with(&format!("/{name}"))) {
            let _ = host::output_append(
                OUTPUT,
                &format!("InjectionNext now reads this project's build logs: {dir}\n"),
            );
            return Some(dd);
        }
    }
    host::log(
        LogLevel::Info,
        &format!("InjectionNext didn't take the build log in {dir}"),
    );
    None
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
        if p.find_files("**/*.xcodeproj/project.pbxproj", 1)
            .is_ok_and(|f| !f.is_empty())
        {
            out.push((p, root));
        }
    }
    out
}

/// Folders InjectionNext should watch for `project`, and Swift files it can't cover.
fn folders_to_watch(project: &Project, root: &str) -> (Vec<String>, Vec<String>) {
    let containers: Vec<String> = [
        "**/*.xcodeproj/project.pbxproj",
        "**/*.xcworkspace/contents.xcworkspacedata",
    ]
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
        watching.iter().any(|w| {
            folder == w
                || folder.starts_with(&format!("{w}/"))
                || w.starts_with(&format!("{folder}/"))
        })
    };
    let mut folders =
        setup::setting_lines(&host::setting_string("extraWatchFolders").unwrap_or_default());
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
        StatusMenuEntry::action("Show Checklist", "checklist"),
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
        Ok(status) if status.connected => {
            point_at_app_build(ctx, false);
            (State::Connected, Some(status))
        }
        Ok(status) => (State::Waiting, Some(status)),
        Err(e) => {
            host::log(LogLevel::Info, &format!("InjectionNext: {e}"));
            (State::NotRunning, None)
        }
    }
}

fn refresh(ctx: &Invocation) -> State {
    if xcode_projects(ctx).is_empty() {
        let _ = host::remove_window_status_item(ITEM);
        return State::NotRunning;
    }
    let (state, _) = current_state(ctx);
    show(&state);
    state
}

/// After InjectionNext saved its defaults (it does after each build it sees and when an
/// app connects): the app usually connects a few seconds after its build.
fn refresh_until_connected(ctx: &Invocation) {
    if refresh(ctx) != State::Waiting {
        return;
    }
    let task = host::begin_task("Hot reload: waiting for the app to connect", true);
    let deadline = Instant::now() + Duration::from_millis(CONNECT_MS);
    while Instant::now() < deadline && !task.is_cancelled() {
        sleep(1000);
        if refresh(ctx) != State::Waiting {
            return;
        }
    }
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
    let _task = host::begin_task(&format!("Hot reload: {file}"), false);
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    while Instant::now() < deadline {
        sleep(300);
        let Ok(data) = call(&injection::logs_request(since)) else {
            break;
        };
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
                let _ =
                    host::output_append(OUTPUT, &format!("{}\n", error.unwrap_or(message.clone())));
                let stale = ["Could not locate command", "Logs dir not initialised"]
                    .iter()
                    .any(|m| message.contains(m));
                if stale && point_at_app_build(ctx, true).is_some() {
                    let _ = host::output_append(
                        OUTPUT,
                        "It was reading another build's log. Save the file again.\n",
                    );
                }
                return;
            }
            None => {}
        }
    }
    // Still compiling (or nothing to do for this file): the next save or a click updates it.
}

fn status_report(ctx: &Invocation) -> String {
    let (state, status) = current_state(ctx);
    let mut out = format!(
        "{}\n{}\n",
        injection::label(&state),
        injection::tooltip(&state)
    );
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

/// One line of the checklist.
struct Item {
    done: bool,
    text: String,
}

fn item(done: bool, text: impl Into<String>) -> Item {
    Item {
        done,
        text: text.into(),
    }
}

/// What Set Up does for one Xcode project, and the checklist after it.
struct Plan {
    name: String,
    /// (path, new contents); a project.pbxproj comes last, after the files it refers to.
    writes: Vec<(String, String)>,
    /// Done once `writes` are written.
    project_items: Vec<Item>,
}

fn plan(project: &Project, pbxproj_path: &str) -> Result<Plan, Error> {
    let pbxproj = project.read_file(pbxproj_path)?;
    let root = project.root()?;
    let short = |p: &str| setup::relative(&root, p);
    let project_dir = setup::parent(setup::parent(pbxproj_path)).to_owned();
    let name = setup::file_name(setup::parent(pbxproj_path)).to_owned();
    let target = name.trim_end_matches(".xcodeproj").to_owned();
    let mut writes = Vec::new();
    let mut items = Vec::new();

    // Build settings, in an xcconfig that is the app's Debug base configuration.
    let xcconfig_path = format!("{project_dir}/{}", setup::XCCONFIG_NAME);
    if project.stat(&xcconfig_path).is_err() {
        writes.push((xcconfig_path.clone(), setup::XCCONFIG.to_owned()));
    }
    let candidates = project.find_files("**/*.xcconfig", 200).unwrap_or_default();
    let bases = setup::base_xcconfigs(&pbxproj, &candidates);
    let settings = format!(
        "Debug build settings for hot reload: {}",
        short(&xcconfig_path)
    );
    if setup::references_hot_reload_xcconfig(&pbxproj) {
        items.push(item(
            true,
            format!("{settings}, the Debug base configuration of {target}"),
        ));
    } else if !bases.is_empty() {
        let mut names = Vec::new();
        for base in bases {
            let include = setup::relative(setup::parent(base), &xcconfig_path);
            if let Some(updated) = setup::with_include(&project.read_file(base)?, &include) {
                writes.push((base.clone(), updated));
            }
            names.push(short(base));
        }
        items.push(item(
            true,
            format!("{settings}, included from {}", names.join(", ")),
        ));
    } else if let Some(updated) = setup::with_base_xcconfig(&pbxproj) {
        writes.push((pbxproj_path.to_owned(), updated));
        items.push(item(
            true,
            format!("{settings}, the Debug base configuration of {target}"),
        ));
    } else {
        items.push(item(
            false,
            format!(
                "In Xcode, select the project › Info › Configurations and set the app target's Debug configuration file to \"HotReload\" ({settings}). If the target sets Other Linker Flags itself, keep $(inherited) in them."
            ),
        ));
    }
    if setup::has_interposable(&pbxproj) {
        host::log(
            LogLevel::Info,
            &format!("{name} already has -interposable in its own settings"),
        );
    }

    // The Swift file that loads InjectionNext and redraws SwiftUI views.
    let swift = project.find_files("**/*.swift", 5000).unwrap_or_default();
    let what = "loads InjectionNext in Debug simulator builds and redraws SwiftUI views";
    match swift
        .iter()
        .find(|f| setup::file_name(f) == setup::SWIFT_NAME)
    {
        Some(path) => items.push(item(true, format!("{} {what}", short(path)))),
        None => {
            let entry = swift
                .iter()
                .filter(|f| f.starts_with(&format!("{project_dir}/")))
                .find(|f| project.read_file(f).is_ok_and(|s| setup::is_app_entry(&s)));
            match entry {
                Some(entry) => {
                    let path = format!("{}/{}", setup::parent(entry), setup::SWIFT_NAME);
                    items.push(item(true, format!("{} {what}", short(&path))));
                    if !setup::uses_synchronized_folders(&pbxproj) {
                        items.push(item(false, format!("In Xcode, add {} to the app target (File › Add Files to…): {name} lists its files one by one", short(&path))));
                    }
                    writes.push((path, setup::SWIFT.to_owned()));
                }
                None => items.push(item(
                    false,
                    format!("No @main app file under {}: add templates/HotReload.swift from the plugin's repository to the app target", short(&project_dir)),
                )),
            }
        }
    }

    // The views (the user's code: not edited).
    let observed = swift
        .iter()
        .filter(|f| setup::file_name(f) != setup::SWIFT_NAME)
        .any(|f| {
            project
                .read_file(f)
                .is_ok_and(|s| s.contains("@ObserveInjection"))
        });
    items.push(item(
        observed,
        format!(
            "In each SwiftUI view to redraw after a save, add `@ObserveInjection var forceRedraw` and end its body with `.enableInjection()`:\n\n```swift\n{}\n```\n\nUIKit only: call `_ = InjectionObserver.shared` once at launch and implement `@objc func injected()` on view controllers.",
            setup::VIEW_SNIPPET
        ),
    ));
    writes.sort_by_key(|(p, _)| p.ends_with(".pbxproj"));
    Ok(Plan {
        name,
        writes,
        project_items: items,
    })
}

/// Optional grants this plugin needs and doesn't have, with what each is for.
fn missing_grants(write_denied: bool) -> Vec<(&'static str, &'static str)> {
    let denied = |r: Result<(), Error>| matches!(r, Err(Error::Denied(_)));
    let mut out = Vec::new();
    if write_denied {
        out.push((
            "project.write",
            "writes HotReload.xcconfig, HotReload.swift and the Debug base configuration",
        ));
    }
    if installed().is_none() {
        out.push((
            "fs.read:/Applications/InjectionNext.app",
            "checks that InjectionNext is installed",
        ));
    }
    if denied(read_default("mcpServer").map(drop)) {
        out.push((
            "process:defaults",
            "turns on InjectionNext's control socket and reads which build log it uses",
        ));
    }
    // A harmless call that only checks the grant: `open` without arguments prints its usage.
    if denied(host::run_process("open", &[], None).map(drop)) {
        out.push(("process:open", "starts InjectionNext"));
    }
    if denied(fs::stat(injection::DERIVED_DATA).map(drop)) {
        out.push((
            "fs.read:~/Library/Developer/Xcode/DerivedData",
            "finds the project's build log",
        ));
    }
    // Known only from a real rewrite: a probe write could create a file named DerivedData.
    if LOG_WRITE_DENIED.load(Ordering::Relaxed) {
        out.push((
            "fs.write:~/Library/Developer/Xcode/DerivedData",
            "points InjectionNext at the project's build log (rewrites it unchanged)",
        ));
    }
    if denied(fs::stat(injection::PREFS).map(drop)) {
        out.push((
            "fs.read:~/Library/Preferences/com.johnholdsworth.InjectionNext.plist",
            "updates the status bar when the app connects",
        ));
    }
    out
}

/// Turns InjectionNext's control socket on and starts it (`process:defaults`, `process:open`).
fn start_injection_next() -> Result<(), Error> {
    if call(&injection::request("status")).is_ok() {
        return Ok(());
    }
    let was_on = read_default("mcpServer")? == "1";
    if !was_on {
        defaults(&["write", injection::DOMAIN, "mcpServer", "-bool", "true"])?;
    }
    let _task = host::begin_task("Hot reload: starting InjectionNext", false);
    // -g: in the background; a running InjectionNext stays as it is.
    host::run_process("open", &["-g".into(), injection::APP.into()], None)?;
    for _ in 0..20 {
        sleep(500);
        if call(&injection::request("status")).is_ok() {
            return Ok(());
        }
    }
    Err(Error::Failed(if was_on {
        "InjectionNext didn't answer on its control socket".into()
    } else {
        "InjectionNext was already running with its control socket off: quit it (its menu bar icon › Quit) and start it again".into()
    }))
}

/// The checklist for `plan` as Markdown, and how many steps are left.
fn checklist(
    ctx: &Invocation,
    plan: &Plan,
    written: bool,
    write_denied: bool,
    start_error: Option<&Error>,
) -> (String, usize) {
    let mut items: Vec<Item> = plan
        .project_items
        .iter()
        .map(|i| {
            item(
                i.done && (written || plan.writes.is_empty()),
                i.text.clone(),
            )
        })
        .collect();
    let (state, status) = current_state(ctx);
    match installed() {
        Some(false) => items.push(item(
            false,
            format!(
                "Download InjectionNext from {} and move it to /Applications",
                injection::DOWNLOAD
            ),
        )),
        _ => {
            let running = status.is_some();
            let text = match start_error {
                Some(Error::Denied(_)) | None if !running => format!(
                    "Start /Applications/InjectionNext.app with its control socket on (the status bar reads it):\n\n```sh\n{}\nopen /Applications/InjectionNext.app\n```",
                    injection::ENABLE_SOCKET
                ),
                Some(e) if !running => {
                    format!("Start InjectionNext with its control socket on: {e}")
                }
                _ => "InjectionNext is running and answers on its control socket".into(),
            };
            items.push(item(running, text));
        }
    }
    items.push(item(
        state == State::Connected,
        "Build and run the app (Debug, on a simulator); the status bar then shows \"Hot Reload: connected\", and saving a Swift file updates the running app",
    ));
    for (grant, why) in missing_grants(write_denied) {
        items.push(item(false, format!("Grant `{grant}` in Settings › Plugins › iOS Hot Reload (Show Checklist › Open Permissions): {why}")));
    }
    let left = items.iter().filter(|i| !i.done).count();
    let mut md = format!("# Hot reload for {}\n\n", plan.name);
    md.push_str(&match left {
        0 => "Ready: save a Swift file and the running app updates.\n\n".to_owned(),
        n => format!("{n} step(s) left.\n\n"),
    });
    for i in &items {
        // Lines after the first belong to the list item.
        let text = i.text.lines().collect::<Vec<_>>().join("\n  ");
        md.push_str(&format!(
            "- [{}] {}\n",
            if i.done { "x" } else { " " },
            text.replace("\n  \n", "\n\n")
        ));
    }
    md.push_str("\nDon't use InjectionNext's \"Launch Xcode\" or \"Watch Project\": this plugin tells it what to watch. If it offers to patch the project, choose \"No Thanks\"; HotReload.xcconfig has those settings.\n");
    (md, left)
}

fn open_checklist(md: &str) {
    // Opening a tab with the key of an open one shows that tab as it was: a new checklist gets its own key.
    let hash = md.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    });
    let tab = ContentTab {
        key: format!("{CHECKLIST}-{hash:016x}"),
        title: "Hot Reload Checklist".into(),
        file_name: Some("Hot Reload Checklist.md".into()),
        language: Some("markdown".into()),
        content: md.to_owned(),
        read_only: true,
        actions: Vec::new(),
    };
    if let Err(e) = host::open_content_tab(&tab) {
        // Older hosts: the Output tab instead.
        host::log(LogLevel::Info, &format!("checklist tab: {e}"));
        let _ = host::output_clear(OUTPUT);
        let _ = host::output_append(OUTPUT, md);
        let _ = host::output_reveal(OUTPUT);
    }
}

/// Buttons under a notice: the checklist, and the permissions when a grant is missing.
fn notify_left(title: &str, body: &str, grants: bool) {
    let mut actions = vec![NotificationAction::new("Show Checklist", "checklist")];
    if grants {
        actions.push(NotificationAction::new("Open Permissions", "permissions"));
    }
    if host::notify_with_actions(NotificationLevel::Info, title, body, &actions).is_err() {
        host::notify(NotificationLevel::Info, title, body);
    }
}

/// The Xcode project to set up: the only one, or the one the user picks.
fn pick_project(ctx: &Invocation) -> Result<(Project, String), Error> {
    let mut projects = xcode_projects(ctx);
    // The window's own project when it is an Xcode project; the other windows' otherwise.
    let own = ctx.project().and_then(|p| p.root().ok());
    if projects
        .first()
        .is_some_and(|(_, root)| Some(root) == own.as_ref())
    {
        projects.truncate(1);
    }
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
        0 => {
            return Err(Error::Failed(
                "No Xcode project (.xcodeproj) in the open projects.".into(),
            ));
        }
        1 => pbxprojs.remove(0),
        _ => {
            let items: Vec<_> = pbxprojs
                .iter()
                .enumerate()
                .map(|(i, (_, f))| openidea_plugin::PickItem::new(&i.to_string(), setup::parent(f)))
                .collect();
            let Some(key) = host::pick("Set up hot reload for", &items)? else {
                return Err(Error::Cancelled);
            };
            pbxprojs.remove(key.parse::<usize>().map_err(|_| Error::Cancelled)?)
        }
    };
    Ok((
        projects
            .into_iter()
            .nth(index)
            .map(|(p, _)| p)
            .ok_or(Error::Cancelled)?,
        pbxproj,
    ))
}

fn set_up(ctx: &Invocation) -> Result<Option<String>, Error> {
    let (project, pbxproj) = pick_project(ctx)?;
    let plan = plan(&project, &pbxproj)?;
    let root = project.root()?;
    let files: Vec<_> = plan
        .writes
        .iter()
        .map(|(p, _)| format!("  {}", setup::relative(&root, p)))
        .collect();
    let start = installed() != Some(false) && call(&injection::request("status")).is_err();
    if !files.is_empty() || start {
        let mut body = format!(
            "Set up hot reload for {}? Every setting applies to Debug builds only.\n",
            plan.name
        );
        if !files.is_empty() {
            body.push_str(&format!("\nWrites:\n{}\n", files.join("\n")));
        }
        if start {
            body.push_str("\nTurns on InjectionNext's control socket and starts InjectionNext.\n");
        }
        body.push_str("\nWhat is left for you opens in a checklist.");
        if !host::confirm("Set Up Hot Reload", &body)? {
            return Err(Error::Cancelled);
        }
    }
    let mut write_denied = false;
    let mut written = true;
    for (path, text) in &plan.writes {
        match project.write_file(path, text) {
            Ok(()) => {}
            Err(Error::Denied(_)) => {
                // Nothing is written without the grant (the first write is refused).
                write_denied = true;
                written = false;
                break;
            }
            Err(e) => return Err(e),
        }
    }
    let start_error = if start {
        start_injection_next().err()
    } else {
        None
    };
    let (md, left) = checklist(ctx, &plan, written, write_denied, start_error.as_ref());
    open_checklist(&md);
    refresh(ctx);
    let grants = !missing_grants(write_denied).is_empty();
    if write_denied {
        // Without project.write nothing was set up: say so and offer the permissions page.
        let body = format!(
            "Set Up couldn't write {} file(s): the plugin isn't allowed to write project files (project.write). Open the plugin's permissions to grant it, then run Set Up again.",
            files.len()
        );
        if host::confirm(
            "iOS Hot Reload needs a permission",
            &format!("{body}\n\nOpen the permissions now?"),
        )? {
            let _ = host::open_permissions();
        }
        return Ok(Some(body));
    }
    let done = if files.is_empty() {
        "Nothing to change in the project".to_owned()
    } else {
        format!("Wrote {} file(s)", files.len())
    };
    let message = match left {
        0 => format!("{done}. Hot reload is ready."),
        n => format!("{done}. {n} step(s) left: see the Hot Reload Checklist."),
    };
    if left > 0 {
        notify_left("Hot reload", &message, grants);
    }
    Ok(Some(message))
}

/// The checklist without changing anything.
fn show_checklist(ctx: &Invocation) -> Result<Option<String>, Error> {
    let (project, pbxproj) = pick_project(ctx)?;
    let plan = plan(&project, &pbxproj)?;
    let (md, _) = checklist(ctx, &plan, false, false, None);
    open_checklist(&md);
    refresh(ctx);
    Ok(None)
}

impl HotReload {
    /// Watches InjectionNext's defaults for the window's project once: they change after each
    /// build InjectionNext sees and when an app connects (needs the `fs.read` grant on the file).
    fn watch(&mut self, ctx: &Invocation) {
        let Some(root) = ctx.project().and_then(|p| p.root().ok()) else {
            return;
        };
        if !self.watched.contains(&root)
            && !xcode_projects(ctx).is_empty()
            && host::watch_paths(&[injection::PREFS]).is_ok()
        {
            self.watched.insert(root);
        }
    }
}

impl Plugin for HotReload {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
        // Only Swift saves wake the plugin.
        let _ = host::subscribe_paths(EventKind::FileSaved.name(), &["**/*.swift"]);
        let _ = host::subscribe(EventKind::EditorFocused);
        let _ = host::subscribe(EventKind::WatchedFilesChanged);
        Ok(())
    }

    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        self.watch(ctx);
        match id {
            "setup" => set_up(ctx),
            "checklist" => show_checklist(ctx),
            "permissions" => host::open_permissions().map(|_| None),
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
        self.watch(ctx);
        let saved = events.iter().rev().find_map(|e| match e {
            Event::FileSaved(path) if path.ends_with(".swift") => Some(path.clone()),
            _ => None,
        });
        if let Some(path) = saved {
            follow_injection(&path, ctx);
        } else if events
            .iter()
            .any(|e| matches!(e, Event::WatchedFilesChanged(_)))
        {
            refresh_until_connected(ctx);
        } else {
            refresh(ctx);
        }
    }
}

register_plugin!(HotReload);

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    #[test]
    fn checking_grants_leaves_a_missing_derived_data_folder_alone() {
        let host = MockHost::install().with_capabilities(&[
            "fs.read:/Applications/InjectionNext.app",
            "process:defaults",
            "process:open",
            "fs.read:/Users/me/Library/Developer/Xcode",
            &format!("fs.read:{}", injection::DERIVED_DATA),
            &format!("fs.write:{}", injection::DERIVED_DATA),
        ]);
        // ~/Library/Developer/Xcode exists, DerivedData doesn't (never built, or cleaned up).
        host.add_external_file(
            "/Users/me/Library/Developer/Xcode/UserData/IDEEditorInteractivityHistory",
            "",
        );
        let missing = missing_grants(false);
        let after = fs::stat(injection::DERIVED_DATA);
        assert!(matches!(after, Err(Error::NotFound(_))), "{after:?}");
        assert!(!missing.iter().any(|(cap, _)| cap.starts_with("fs.write")));
    }
}
