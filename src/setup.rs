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
    pbxproj.lines().any(|l| {
        l.contains("baseConfigurationReference") && l.contains(&format!("/* {XCCONFIG_NAME} */"))
    })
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
                && pbxproj.lines().any(|l| {
                    l.contains("baseConfigurationReference") && l.contains(&format!("/* {name} */"))
                })
        })
        .collect()
}

/// `text` with the `#include?` of HotReload.xcconfig added at the end, or `None`
/// when it already includes it. `#include?` doesn't fail when the file is missing.
pub fn with_include(text: &str, relative: &str) -> Option<String> {
    let line = format!("#include? \"{relative}\"");
    if text
        .lines()
        .any(|l| l.trim() == line || l.trim() == format!("#include \"{relative}\""))
    {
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
    }) && (source.contains(": App")
        || source.contains("UIApplicationDelegate")
        || source.contains("UIResponder"))
}

/// Folders for InjectionNext to watch so it sees every Swift source under `root`.
///
/// InjectionNext's `watch_project` patches the `.pbxproj` of any project directly
/// inside the folder it is given (it adds `-Xlinker -interposable` and leaves a
/// `.prepatch` copy), so a folder that directly holds a `.xcodeproj` or
/// `.xcworkspace` (`containers`: those folders) is never watched itself: its
/// subfolders are. A source lying directly in such a folder can't be covered
/// and is returned in the second list.
pub fn watch_folders(
    root: &str,
    containers: &[String],
    swift_files: &[String],
) -> (Vec<String>, Vec<String>) {
    let root = root.trim_end_matches('/');
    let mut folders: Vec<String> = Vec::new();
    let mut uncovered = Vec::new();
    for file in swift_files {
        let Some(rel) = file.strip_prefix(root).and_then(|r| r.strip_prefix('/')) else {
            continue;
        };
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
    folders.retain(|f| {
        !all.iter()
            .any(|g| g != f && f.starts_with(&format!("{g}/")))
    });
    folders.sort();
    (folders, uncovered)
}

/// The object block `\t\t<id> … = { … \t\t};` of a pbxproj written by Xcode: (start, end) byte offsets.
fn object_block(pbxproj: &str, id: &str) -> Option<(usize, usize)> {
    let start = pbxproj.find(&format!("\n\t\t{id} "))? + 1;
    let open = start + pbxproj[start..].find('\n')?;
    if !pbxproj[start..open].trim_end().ends_with("= {") {
        return None;
    }
    let end = open + pbxproj[open..].find("\n\t\t};")? + "\n\t\t};".len();
    Some((start, end))
}

/// The value of `key = value;` in a block (the id before a `/* comment */`).
fn field<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    let line = block
        .lines()
        .find(|l| l.trim_start().starts_with(&format!("{key} = ")))?;
    let value = line.trim_start()[key.len() + 3..].trim_end_matches(';');
    Some(
        value
            .split(" /*")
            .next()
            .unwrap_or(value)
            .trim()
            .trim_matches('"'),
    )
}

/// The ids listed in `key = ( … );` of a block.
fn list<'a>(block: &'a str, key: &str) -> Vec<&'a str> {
    let Some(start) = block.find(&format!("{key} = (")) else {
        return Vec::new();
    };
    let rest = &block[start..];
    let body = &rest[rest.find('(').unwrap_or(0) + 1..rest.find(");").unwrap_or(rest.len())];
    body.split(',')
        .filter_map(|e| e.split_whitespace().next())
        .collect()
}

/// `project.pbxproj` with `HotReload.xcconfig` (next to the .xcodeproj) as the base
/// configuration file of every application target's Debug configuration: a file
/// reference in the main group and a `baseConfigurationReference`. `None` when an
/// app target's Debug configuration already has a base file (that file includes
/// ours instead), or the project isn't laid out the way Xcode writes it.
pub fn with_base_xcconfig(pbxproj: &str) -> Option<String> {
    if references_hot_reload_xcconfig(pbxproj) {
        return None;
    }
    // The application targets' Debug configurations.
    let mut debug = Vec::new();
    let mut rest = pbxproj;
    while let Some(i) = rest.find("productType = \"com.apple.product-type.application\";") {
        let before = &pbxproj[..pbxproj.len() - rest.len() + i];
        // The object's first line: two tabs, then its id.
        let line = before
            .lines()
            .rev()
            .find(|l| l.starts_with("\t\t") && !l.starts_with("\t\t\t"))?;
        let id = line.split_whitespace().next()?;
        let (s, e) = object_block(pbxproj, id)?;
        let configs = field(&pbxproj[s..e], "buildConfigurationList")?;
        let (ls, le) = object_block(pbxproj, configs)?;
        for config in list(&pbxproj[ls..le], "buildConfigurations") {
            let (cs, ce) = object_block(pbxproj, config)?;
            if field(&pbxproj[cs..ce], "name") == Some("Debug") {
                if pbxproj[cs..ce].contains("baseConfigurationReference") {
                    return None;
                }
                debug.push(config.to_owned());
            }
        }
        rest = &rest[i + 1..];
    }
    let main_group = field(pbxproj, "mainGroup")?;
    let (gs, ge) = object_block(pbxproj, main_group)?;
    // A main group with its own path isn't the folder holding the .xcodeproj.
    if debug.is_empty()
        || field(&pbxproj[gs..ge], "path").is_some()
        || !pbxproj[gs..ge].contains("children = (")
    {
        return None;
    }
    let id = (0u32..)
        .map(|n| format!("B07D{n:020X}"))
        .find(|id| !pbxproj.contains(id.as_str()))?;
    let comment = format!("{id} /* {XCCONFIG_NAME} */");
    let mut out = pbxproj.to_owned();
    // Edits from the end of the file backwards, so earlier offsets stay valid.
    let mut inserts: Vec<(usize, String)> = Vec::new();
    for config in &debug {
        let (cs, _) = object_block(pbxproj, config)?;
        // After `isa = XCBuildConfiguration;`, where Xcode puts it.
        let isa = cs + pbxproj[cs..].find("isa = XCBuildConfiguration;\n")?;
        let line_end = isa + pbxproj[isa..].find('\n')? + 1;
        inserts.push((
            line_end,
            format!("\t\t\tbaseConfigurationReference = {comment};\n"),
        ));
    }
    let children = gs + pbxproj[gs..].find("children = (")? + "children = (".len();
    inserts.push((children, format!("\n\t\t\t\t{comment},")));
    let reference = format!(
        "\t\t{comment} = {{isa = PBXFileReference; lastKnownFileType = text.xcconfig; path = {XCCONFIG_NAME}; sourceTree = \"<group>\"; }};\n"
    );
    match pbxproj.find("/* End PBXFileReference section */") {
        Some(i) => inserts.push((i, reference)),
        None => {
            let i = pbxproj.find("/* Begin PBXGroup section */")?;
            inserts.push((i, format!("/* Begin PBXFileReference section */\n{reference}/* End PBXFileReference section */\n\n")));
        }
    }
    inserts.sort_by_key(|i| std::cmp::Reverse(i.0));
    for (at, text) in inserts {
        out.insert_str(at, &text);
    }
    Some(out)
}

/// The lines of the multi-line setting, trimmed, without blanks and comments.
pub fn setting_lines(value: &str) -> Vec<String> {
    value
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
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
        let (folders, uncovered) =
            watch_folders("/p/", &s(&["/p"]), &s(&["/q/A.swift", "/p/A/B/C.swift"]));
        assert_eq!(folders, s(&["/p/A"]));
        assert!(uncovered.is_empty());
    }

    #[test]
    fn includes_the_xcconfig_once() {
        let added = with_include("FOO = 1", "HotReload.xcconfig").unwrap();
        assert!(added.starts_with("FOO = 1\n\n// iOS Hot Reload"));
        assert!(added.ends_with("#include? \"HotReload.xcconfig\"\n"));
        assert_eq!(with_include(&added, "HotReload.xcconfig"), None);
        assert_eq!(
            with_include("#include \"HotReload.xcconfig\"\n", "HotReload.xcconfig"),
            None
        );
        assert_eq!(
            with_include("", "../HotReload.xcconfig").unwrap(),
            "\n// iOS Hot Reload (Debug only)\n#include? \"../HotReload.xcconfig\"\n"
        );
    }

    #[test]
    fn relative_paths() {
        assert_eq!(
            relative("/p/Config", "/p/HotReload.xcconfig"),
            "../HotReload.xcconfig"
        );
        assert_eq!(
            relative("/p", "/p/HotReload.xcconfig"),
            "HotReload.xcconfig"
        );
        assert_eq!(relative("/p/a/b", "/p/c/X"), "../../c/X");
    }

    #[test]
    fn finds_base_xcconfigs_by_name() {
        let pbx = "\t\tbaseConfigurationReference = 1A /* Debug.xcconfig */;\n\t\t1B /* Shared.xcconfig */ = {isa = PBXFileReference;};\n\t\tbaseConfigurationReference = 1C /* HotReload.xcconfig */;";
        let found = s(&[
            "/p/Config/Debug.xcconfig",
            "/p/Config/Shared.xcconfig",
            "/p/HotReload.xcconfig",
        ]);
        assert_eq!(base_xcconfigs(pbx, &found), vec![&found[0]]);
        assert!(references_hot_reload_xcconfig(pbx));
        assert!(!references_hot_reload_xcconfig("Debug.xcconfig"));
    }

    const PBXPROJ: &str = "// !$*UTF8*$!\n{\n\tobjects = {\n\n/* Begin PBXFileReference section */\n\t\t1A02 /* App.app */ = {isa = PBXFileReference; path = App.app; sourceTree = BUILT_PRODUCTS_DIR; };\n/* End PBXFileReference section */\n\n/* Begin PBXGroup section */\n\t\t0A04 = {\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (\n\t\t\t\t1A03 /* App */,\n\t\t\t);\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n/* End PBXGroup section */\n\n/* Begin PBXNativeTarget section */\n\t\t1A00 /* App */ = {\n\t\t\tisa = PBXNativeTarget;\n\t\t\tbuildConfigurationList = 1A05 /* Build configuration list for PBXNativeTarget \"App\" */;\n\t\t\tproductType = \"com.apple.product-type.application\";\n\t\t};\n\t\t2A00 /* AppTests */ = {\n\t\t\tisa = PBXNativeTarget;\n\t\t\tbuildConfigurationList = 2A05 /* Build configuration list for PBXNativeTarget \"AppTests\" */;\n\t\t\tproductType = \"com.apple.product-type.bundle.unit-test\";\n\t\t};\n/* End PBXNativeTarget section */\n\n\t\t0A00 /* Project object */ = {\n\t\t\tisa = PBXProject;\n\t\t\tmainGroup = 0A04;\n\t\t};\n\n/* Begin XCBuildConfiguration section */\n\t\t1A08 /* Debug */ = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {\n\t\t\t\tSWIFT_VERSION = 5.0;\n\t\t\t};\n\t\t\tname = Debug;\n\t\t};\n\t\t1A09 /* Release */ = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {\n\t\t\t};\n\t\t\tname = Release;\n\t\t};\n\t\t2A08 /* Debug */ = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {\n\t\t\t};\n\t\t\tname = Debug;\n\t\t};\n/* End XCBuildConfiguration section */\n\n/* Begin XCConfigurationList section */\n\t\t1A05 /* Build configuration list for PBXNativeTarget \"App\" */ = {\n\t\t\tisa = XCConfigurationList;\n\t\t\tbuildConfigurations = (\n\t\t\t\t1A08 /* Debug */,\n\t\t\t\t1A09 /* Release */,\n\t\t\t);\n\t\t};\n\t\t2A05 /* Build configuration list for PBXNativeTarget \"AppTests\" */ = {\n\t\t\tisa = XCConfigurationList;\n\t\t\tbuildConfigurations = (\n\t\t\t\t2A08 /* Debug */,\n\t\t\t);\n\t\t};\n/* End XCConfigurationList section */\n\t};\n}\n";

    #[test]
    fn sets_the_xcconfig_as_the_app_targets_debug_base() {
        let out = with_base_xcconfig(PBXPROJ).unwrap();
        let id = "B07D00000000000000000000 /* HotReload.xcconfig */";
        // Only the app target's Debug configuration.
        assert!(out.contains(&format!("\t\t1A08 /* Debug */ = {{\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbaseConfigurationReference = {id};\n")));
        assert_eq!(out.matches("baseConfigurationReference").count(), 1);
        assert!(out.contains(&format!(
            "children = (\n\t\t\t\t{id},\n\t\t\t\t1A03 /* App */,"
        )));
        assert!(out.contains(&format!("\t\t{id} = {{isa = PBXFileReference; lastKnownFileType = text.xcconfig; path = HotReload.xcconfig; sourceTree = \"<group>\"; }};\n/* End PBXFileReference section */")));
        assert!(references_hot_reload_xcconfig(&out));
        // Once is enough.
        assert_eq!(with_base_xcconfig(&out), None);
    }

    #[test]
    fn leaves_projects_it_doesnt_understand() {
        // A Debug configuration that already has a base file: that file includes ours instead.
        let based = PBXPROJ.replace("\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {\n\t\t\t\tSWIFT", "\t\t\tisa = XCBuildConfiguration;\n\t\t\tbaseConfigurationReference = 9F /* Debug.xcconfig */;\n\t\t\tbuildSettings = {\n\t\t\t\tSWIFT");
        assert_eq!(with_base_xcconfig(&based), None);
        assert_eq!(
            with_base_xcconfig(&PBXPROJ.replace("application", "framework")),
            None
        );
        assert_eq!(
            with_base_xcconfig(&PBXPROJ.replace("mainGroup = 0A04;", "mainGroup = 0A99;")),
            None
        );
        assert_eq!(with_base_xcconfig(""), None);
        // No PBXFileReference section yet: one is added.
        let start = PBXPROJ.find("/* Begin PBXFileReference").unwrap();
        let end = PBXPROJ.find("/* Begin PBXGroup").unwrap();
        let bare = format!("{}{}", &PBXPROJ[..start], &PBXPROJ[end..]);
        assert!(
            with_base_xcconfig(&bare)
                .unwrap()
                .contains("/* Begin PBXFileReference section */\n\t\tB07D")
        );
    }

    #[test]
    fn recognises_app_entry_points() {
        assert!(is_app_entry(
            "import SwiftUI\n@main\nstruct DemoApp: App {}"
        ));
        assert!(is_app_entry(
            "@main class AppDelegate: UIResponder, UIApplicationDelegate {}"
        ));
        assert!(!is_app_entry("// @main\nstruct DemoApp: App {}"));
        assert!(!is_app_entry("@main struct Tool { static func main() {} }"));
    }

    #[test]
    fn project_flags() {
        assert!(has_interposable(
            "OTHER_LDFLAGS = (\"-Xlinker\", \"-interposable\");"
        ));
        assert!(uses_synchronized_folders(
            "isa = PBXFileSystemSynchronizedRootGroup;"
        ));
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
        // Swift 6 language mode: the shared observer and the wrapper are main-actor isolated.
        assert_eq!(SWIFT.matches("@MainActor\n").count(), 2);
    }
}
