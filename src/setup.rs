//! What an Xcode project needs for hot reload, worked out from its files.
//! Pure functions: the plugin reads the files, these decide.

pub const XCCONFIG: &str = include_str!("../templates/HotReload.xcconfig");
pub const SWIFT: &str = include_str!("../templates/HotReload.swift");
pub const XCCONFIG_NAME: &str = "HotReload.xcconfig";
pub const SWIFT_NAME: &str = "HotReload.swift";
pub const INCLUDE_LINE: &str = "#include? \"HotReload.xcconfig\"";

/// The parent folder of `path` (`/a/b/c` → `/a/b`).
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The last path segment.
pub fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// The project already passes `-interposable` to the linker (set in Xcode).
pub fn has_interposable(pbxproj: &str) -> bool {
    pbxproj.contains("-interposable")
}

/// Xcode 16+ folders: a new file in the folder joins the target without editing the project.
pub fn uses_synchronized_folders(pbxproj: &str) -> bool {
    pbxproj.contains("PBXFileSystemSynchronizedRootGroup")
}

/// `HotReload.xcconfig` is some configuration's base file.
pub fn references_hot_reload_xcconfig(pbxproj: &str) -> bool {
    pbxproj.lines().any(|l| l.contains("baseConfigurationReference") && l.contains(&format!("/* {XCCONFIG_NAME} */")))
}

/// Of `candidates` (.xcconfig paths found in the project folder), the ones the
/// project uses as a configuration's base file, matched by file name, without our own.
pub fn base_xcconfigs<'a>(pbxproj: &str, candidates: &'a [String]) -> Vec<&'a String> {
    candidates
        .iter()
        .filter(|path| {
            let name = file_name(path);
            // `baseConfigurationReference = 1A2B /* Debug.xcconfig */;`
            name != XCCONFIG_NAME
                && pbxproj.lines().any(|l| l.contains("baseConfigurationReference") && l.contains(&format!("/* {name} */")))
        })
        .collect()
}

/// `text` with the `#include?` of HotReload.xcconfig added at the end, or `None`
/// when it already includes it. `#include?` doesn't fail when the file is missing.
pub fn with_include(text: &str, relative: &str) -> Option<String> {
    let line = format!("#include? \"{relative}\"");
    if text.lines().any(|l| l.trim() == line || l.trim() == format!("#include \"{relative}\"")) {
        return None;
    }
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("\n// iOS Hot Reload (Debug only)\n");
    out.push_str(&line);
    out.push('\n');
    Some(out)
}

/// `to` relative to the folder `from` (both absolute, `/`-separated).
pub fn relative(from: &str, to: &str) -> String {
    let a: Vec<_> = from.split('/').filter(|s| !s.is_empty()).collect();
    let b: Vec<_> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts = vec![".."; a.len() - common];
    parts.extend(&b[common..]);
    parts.join("/")
}

/// The source declares the app's entry point (`@main` on an `App` or app delegate).
pub fn is_app_entry(source: &str) -> bool {
    source.lines().any(|l| {
        let l = l.trim_start();
        !l.starts_with("//") && l.contains("@main")
    }) && (source.contains(": App") || source.contains("UIApplicationDelegate") || source.contains("UIResponder"))
}

/// Folders for InjectionNext to watch so it sees every Swift source under `root`.
///
/// InjectionNext's `watch_project` patches the `.pbxproj` of any project directly
/// inside the folder it is given (it adds `-Xlinker -interposable` and leaves a
/// `.prepatch` copy), so a folder that directly holds a `.xcodeproj` or
/// `.xcworkspace` (`containers`: those folders) is never watched itself: its
/// subfolders are. A source lying directly in such a folder can't be covered
/// and is returned in the second list.
pub fn watch_folders(root: &str, containers: &[String], swift_files: &[String]) -> (Vec<String>, Vec<String>) {
    let root = root.trim_end_matches('/');
    let mut folders: Vec<String> = Vec::new();
    let mut uncovered = Vec::new();
    for file in swift_files {
        let Some(rel) = file.strip_prefix(root).and_then(|r| r.strip_prefix('/')) else { continue };
        let segments: Vec<_> = rel.split('/').collect();
        // Ancestors below the root, shortest first: root/a, root/a/b, …
        let mut chosen = None;
        let mut dir = root.to_owned();
        for segment in &segments[..segments.len() - 1] {
            dir = format!("{dir}/{segment}");
            if !containers.contains(&dir) {
                chosen = Some(dir.clone());
                break;
            }
        }
        match chosen {
            Some(dir) => {
                if !folders.contains(&dir) {
                    folders.push(dir);
                }
            }
            None => uncovered.push(file.clone()),
        }
    }
    // A folder inside another chosen folder is already covered.
    let all = folders.clone();
    folders.retain(|f| !all.iter().any(|g| g != f && f.starts_with(&format!("{g}/"))));
    folders.sort();
    (folders, uncovered)
}

/// The lines of the multi-line setting, trimmed, without blanks and comments.
pub fn setting_lines(value: &str) -> Vec<String> {
    value.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned).collect()
}

/// What to add to a SwiftUI view, shown in the instructions.
pub const VIEW_SNIPPET: &str = "struct ContentView: View {\n    @ObserveInjection var forceRedraw\n\n    var body: some View {\n        Text(\"Hello\")\n            .enableInjection()\n    }\n}";

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn watches_subfolders_never_a_folder_holding_a_project() {
        let root = "/p";
        let containers = s(&["/p", "/p/ios"]);
        let files = s(&[
            "/p/App/ContentView.swift",
            "/p/App/Views/Row.swift",
            "/p/Packages/Core/Sources/Core/A.swift",
            "/p/ios/Runner/AppDelegate.swift",
            "/p/Root.swift",
        ]);
        let (folders, uncovered) = watch_folders(root, &containers, &files);
        assert_eq!(folders, s(&["/p/App", "/p/Packages", "/p/ios/Runner"]));
        assert_eq!(uncovered, s(&["/p/Root.swift"]));
    }

    #[test]
    fn ignores_files_outside_the_root_and_tolerates_a_trailing_slash() {
        let (folders, uncovered) = watch_folders("/p/", &s(&["/p"]), &s(&["/q/A.swift", "/p/A/B/C.swift"]));
        assert_eq!(folders, s(&["/p/A"]));
        assert!(uncovered.is_empty());
    }

    #[test]
    fn includes_the_xcconfig_once() {
        let added = with_include("FOO = 1", "HotReload.xcconfig").unwrap();
        assert!(added.starts_with("FOO = 1\n\n// iOS Hot Reload"));
        assert!(added.ends_with("#include? \"HotReload.xcconfig\"\n"));
        assert_eq!(with_include(&added, "HotReload.xcconfig"), None);
        assert_eq!(with_include("#include \"HotReload.xcconfig\"\n", "HotReload.xcconfig"), None);
        assert_eq!(with_include("", "../HotReload.xcconfig").unwrap(), "\n// iOS Hot Reload (Debug only)\n#include? \"../HotReload.xcconfig\"\n");
    }

    #[test]
    fn relative_paths() {
        assert_eq!(relative("/p/Config", "/p/HotReload.xcconfig"), "../HotReload.xcconfig");
        assert_eq!(relative("/p", "/p/HotReload.xcconfig"), "HotReload.xcconfig");
        assert_eq!(relative("/p/a/b", "/p/c/X"), "../../c/X");
    }

    #[test]
    fn finds_base_xcconfigs_by_name() {
        let pbx = "\t\tbaseConfigurationReference = 1A /* Debug.xcconfig */;\n\t\t1B /* Shared.xcconfig */ = {isa = PBXFileReference;};\n\t\tbaseConfigurationReference = 1C /* HotReload.xcconfig */;";
        let found = s(&["/p/Config/Debug.xcconfig", "/p/Config/Shared.xcconfig", "/p/HotReload.xcconfig"]);
        assert_eq!(base_xcconfigs(pbx, &found), vec![&found[0]]);
        assert!(references_hot_reload_xcconfig(pbx));
        assert!(!references_hot_reload_xcconfig("Debug.xcconfig"));
    }

    #[test]
    fn recognises_app_entry_points() {
        assert!(is_app_entry("import SwiftUI\n@main\nstruct DemoApp: App {}"));
        assert!(is_app_entry("@main class AppDelegate: UIResponder, UIApplicationDelegate {}"));
        assert!(!is_app_entry("// @main\nstruct DemoApp: App {}"));
        assert!(!is_app_entry("@main struct Tool { static func main() {} }"));
    }

    #[test]
    fn project_flags() {
        assert!(has_interposable("OTHER_LDFLAGS = (\"-Xlinker\", \"-interposable\");"));
        assert!(uses_synchronized_folders("isa = PBXFileSystemSynchronizedRootGroup;"));
        assert_eq!(setting_lines(" /a \n\n# note\n/b"), s(&["/a", "/b"]));
        assert_eq!(parent("/p/a/B.swift"), "/p/a");
        assert_eq!(file_name("/p/a/B.swift"), "B.swift");
    }

    #[test]
    fn templates_limit_settings_to_debug() {
        for line in XCCONFIG.lines().filter(|l| l.contains('=')) {
            assert!(line.contains("[config=Debug]"), "{line}");
        }
        assert!(SWIFT.contains("#if DEBUG") && SWIFT.contains("#else"));
    }
}
