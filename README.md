# OpenIDEA iOS Hot Reload

English · [简体中文](https://github.com/wildcatDownstairs/openidea-ios-hot-reload/blob/main/README.zh-CN.md)

**Where to find it:** _Tools › iOS Hot Reload: Set Up Hot Reload…_, _Show Checklist_ and _Show Status_, and the _Hot Reload_ item
in the status bar while a Swift file of an Xcode project is open.

Hot reload for SwiftUI and UIKit apps running in the iOS Simulator, driven from
[OpenIDEA](https://github.com/l0ng-ai/openidea): change a view, save, and the running app shows it without a
rebuild. The injection itself is done by [InjectionNext](https://github.com/johnno1962/InjectionNext) (MIT, by
John Holdsworth); this plugin sets your project up for it, tells it which folders to watch and shows what it is
doing. Community plugin for item F7 of [l0ng-ai/openidea#6665](https://github.com/l0ng-ai/openidea/issues/6665)
(SwiftUI Preview can't be offered; hot reload is the practical alternative).

- **Set Up Hot Reload…** (Tools menu, status bar menu, Find Action): shows what the project needs and, after you
  confirm, writes `HotReload.xcconfig` (Debug-only build settings), makes it the app target's Debug base
  configuration (an `#include?` in a base `.xcconfig` the project already uses, or, when the Debug configuration has
  none, `baseConfigurationReference` in `project.pbxproj`), puts `HotReload.swift` next to your `@main` app file,
  turns on InjectionNext's control socket and starts InjectionNext. Then it opens the **Hot Reload Checklist**: what
  is done and what is left (a missing permission, views to mark, build and run).
- **Show Checklist**: the same checklist without writing anything. A missing permission is named there, with
  _Open Permissions_ to grant it.
- **Status bar**: _off_ (InjectionNext not running), _waiting for app_, _connected_, _injected ContentView.swift_ or
  _ContentView.swift failed_. Click it for a menu: _Show Status_ (the details and InjectionNext's log) and _Set Up
  Hot Reload…_. It updates after Set Up, builds, app connections and saves.
- **On save** of a `.swift` file: InjectionNext's own file watcher recompiles it; the plugin follows its log for a
  few seconds and shows the result (compile errors go to the output).
- **Stale build log**: InjectionNext reads compile commands from the last build log it saw. When that log isn't one
  of an open project's (the app was built while InjectionNext wasn't running) or a save fails with _Could not locate
  command_, the plugin points it at the project's newest log in its DerivedData folder.
- Builds made by `xcodebuild` work, not only builds made by Xcode; Xcode doesn't need to be open.
- macOS only.

## How it works

| Step                | Who does it                                                                                         |
| ------------------- | --------------------------------------------------------------------------------------------------- |
| Build (Debug, sim)  | You or OpenIDEA's Xcode run configuration (`xcodebuild`). `HotReload.xcconfig` adds `-Xlinker -interposable`, `EMIT_FRONTEND_COMMAND_LINES=YES`, `COMPILATION_CACHE_ENABLE_CACHING=NO`, all `[config=Debug]` |
| Load the injection code | `HotReload.swift`: in Debug simulator builds it loads `/Applications/InjectionNext.app/Contents/Resources/iOSInjection.bundle` the first time a view uses `@ObserveInjection`; the bundle connects to InjectionNext.app on `127.0.0.1:8887` |
| Watch the sources   | InjectionNext.app, for the folders the plugin gives it through its control socket (`watch_project`) |
| Recompile a saved file | InjectionNext.app: it finds the file's compile command in the newest `.xcactivitylog` under a watched folder (`~/Library/Developer` is always watched), compiles and links a dylib |
| Load it             | The bundle in the app: interposes the new function bodies, then posts `INJECTION_BUNDLE_NOTIFICATION` |
| Redraw SwiftUI      | `HotReload.swift`: `@ObserveInjection` observes that notification; `.enableInjection()` erases the view's type so a changed body fits |
| Status, results     | This plugin: `status` and `get_logs` on `/tmp/InjectionNext-control.sock` |

The plugin gives InjectionNext the **subfolders** of your project root that hold Swift sources, never a folder that
directly contains a `.xcodeproj` or `.xcworkspace`: when InjectionNext is told to watch such a folder, it patches
that project's `project.pbxproj` itself (adds the linker flag and leaves a `project.pbxproj.prepatch` copy).

## Which injection tool, and does it work without Xcode?

Researched November 2026 (Xcode 27.1, iOS 27.0 simulator). All four are by John Holdsworth and MIT licensed.

| Tool | Latest | Form | Where it gets compile commands | Without Xcode (`xcodebuild`) | Xcode 27 |
| ---- | ------ | ---- | ------------------------------ | ---------------------------- | -------- |
| [InjectionNext](https://github.com/johnno1962/InjectionNext) | 2.0.2RC6 (2026-11-10) | Menu bar app + bundle or SPM package | Xcode's output when Xcode is launched from the app; otherwise ("Watch Project" mode) the build logs in watched folders, or an optional compiler proxy that patches the toolchain | **Yes**, in Watch Project mode, verified here | Yes (2.0.1 and 2.0.2RC6 name it) |
| [InjectionIII](https://github.com/johnno1962/InjectionIII) | 5.2.1RC5 (2026-06-14) | Menu bar app + bundle | Build logs in `~/Library/Developer/Xcode/DerivedData` | Partly: logs of a custom `-derivedDataPath` aren't found | Not stated; InjectionNext is its successor |
| [InjectionLite](https://github.com/johnno1962/InjectionLite) | 3.0.3 | SPM package, runs inside the app | Build logs anywhere under your home folder | Yes | It's InjectionNext's fallback engine |
| [HotReloading](https://github.com/johnno1962/HotReloading) | 5.1.0 (last push 2026-05) | SPM package | Build logs | Yes | Superseded by InjectionLite |

InjectionNext is used because it is the maintained one with Xcode 27 support, its bundle needs no package added to
the project (so no `project.pbxproj` edit), and it has a control socket (`/tmp/InjectionNext-control.sock`, opt-in)
through which a plugin can tell it what to watch and read its status and log. When InjectionNext.app isn't running,
the same bundle falls back to InjectionLite inside the app, which watches your whole home folder; hot reload then
still works, but the status bar can't see it.

What was checked with a throwaway SwiftUI app built by `xcodebuild -derivedDataPath <folder outside DerivedData>`:
the app connects, InjectionNext finds `ContentView.swift`'s compile command in that build's log and recompiles it in
about 3 s, and the running app shows the new text. With Xcode 27.1 InjectionNext reports _Falling back to "builtin"
compilation_ (Xcode's logs carry `builtin-SwiftCompile` lines); that mode only injects files of the app's own module,
not of packages or frameworks.

**DerivedData outside `~/Library/Developer`.** InjectionNext reads build logs only from folders it watches. Xcode and
plain `xcodebuild` write them under `~/Library/Developer/Xcode/DerivedData`, which is always watched. A build with
`-derivedDataPath` elsewhere (older OpenIDEA versions' Xcode run configuration used a folder in its cache; current ones build into Xcode's default DerivedData) needs that folder in the
plugin's setting _Extra folders for InjectionNext to watch_; build once after adding it.

## Requirements

- macOS, Xcode with an iOS simulator runtime, an app target that builds for the simulator
- [InjectionNext](https://github.com/johnno1962/InjectionNext/releases) 2.0.1 or later in `/Applications` (the
  plugin does not install it). Set Up turns on its control socket and starts it. Don't use its _Launch Xcode_ or
  _Watch Project_ menu items; the plugin tells it what to watch.
- OpenIDEA with plugin API 1.19 (0.1.56 or later), a trusted project

Capabilities, asked for at install:

| Capability | Required | Used for |
| ---------- | -------- | -------- |
| `project.read` | yes | find the `.xcodeproj`, the Swift sources, the `@main` app file and base `.xcconfig` files |
| `events` | yes | Swift files saved, editor focus (refreshes the status bar) |
| `ipc:/tmp/InjectionNext-control.sock` | yes | InjectionNext's control socket: status, folders to watch, its log |
| `project.write` | optional | Set Up writes `HotReload.xcconfig`, `HotReload.swift` and the Debug base configuration (after you confirm) |
| `fs.read:/Applications/InjectionNext.app` | optional | tell "not installed" from "not running" |
| `process:defaults` | optional | turn on InjectionNext's control socket; read which build log it uses |
| `process:open` | optional | start InjectionNext (Set Up) |
| `fs.read:~/Library/Developer/Xcode/DerivedData` | optional | find the project's DerivedData folder and newest build log |
| `fs.write:~/Library/Developer/Xcode/DerivedData` | optional | rewrite that log unchanged, so InjectionNext reads it |
| `fs.read:~/Library/Preferences/com.johnholdsworth.InjectionNext.plist` | optional | InjectionNext saves it after builds and connections: the status bar follows it |

Without an optional permission Set Up does what it can and the checklist names the permission.

## Using it

1. Run **iOS Hot Reload: Set Up Hot Reload…** and confirm. Then follow the **Hot Reload Checklist** it opens
   (_Show Checklist_ opens it again). What it can't do itself is there, for example adding `HotReload.swift` to the
   app target in a project that lists its files one by one.
2. Grant any permission the checklist names (_Open Permissions_) and run Set Up again.
3. In each SwiftUI view that should redraw:

   ```swift
   struct ContentView: View {
       @ObserveInjection var forceRedraw

       var body: some View {
           Text("Hello")
               .enableInjection()
       }
   }
   ```

   UIKit only: call `_ = InjectionObserver.shared` once at launch; implement `@objc func injected()` on view
   controllers that should rebuild their views.
4. Build and run the app on a simulator (Debug). The status bar shows _connected_.
5. Edit a function body or a view's `body`, save: the status bar shows _injected …_ and the app updates.

The names `@ObserveInjection` / `.enableInjection()` are those of the
[Inject](https://github.com/krzysztofzablocki/Inject) package, so you can switch to it later without touching the
views.

## Limitations

- Debug builds on the iOS Simulator only. Devices need InjectionNext's _Enable Devices_ and a copy-bundle build
  phase, which this plugin doesn't set up; Release builds are unchanged.
- Only function bodies (including computed properties such as `body`) can change. Adding, removing or renaming
  stored properties, changing a function's signature, adding methods to or reordering methods of a non-final class,
  and changing generics' layout need a rebuild. `@State` values survive; new `@State` properties don't appear.
- With Xcode 27 ("builtin" compilation): only files of the app target itself, not of Swift packages or frameworks.
- Whole Module compilation and compilation caching aren't supported (the xcconfig turns caching off for Debug).
- A Swift file directly next to the `.xcodeproj` (not in a subfolder) isn't watched: Show Status lists such files.
- InjectionNext serves one app at a time and reads the newest build log it saw. With two Xcode projects open, the
  plugin leaves it on either project's log; a save that fails because of it moves it to the saved file's project
  (save again).
- A build log from a DerivedData folder outside `~/Library/Developer/Xcode/DerivedData` takes precedence over
  Xcode's own, so building another project with a custom `-derivedDataPath` meanwhile (another OpenIDEA window, a
  second checkout) makes InjectionNext look for compile commands in that project's log; build your app again to
  take it back.
- With Xcode 27 only the newest build log is read: after a build that compiled nothing, injection fails
  until a build recompiles something (touch a file of the app and build).
- `.enableInjection()` wraps views in `AnyView` in Debug builds.
- `HotReload.swift` builds in Swift 5 and Swift 6 language mode (its observer is `@MainActor`).
- If InjectionNext ever asks to patch your project, choose _No Thanks_: the xcconfig already sets the flag.

## Layout

```
plugin.toml              manifest
settings.schema.json     the plugin's setting (extra folders to watch)
icon.svg, icon_dark.svg plugin icon (light and dark themes)
src/lib.rs               commands, status bar, save handling, the control socket
src/setup.rs             what a project needs, the pbxproj edit (pure functions, tested)
src/injection.rs         InjectionNext's requests and answers (pure functions, tested)
templates/               HotReload.xcconfig and HotReload.swift as written into projects
Cargo.toml
```

## Build

Needs Rust with the `wasm32-wasip2` target and an `openidea-plugin` for API 1.19 (shipped with OpenIDEA releases, or
`cargo run -p ide-host --bin openidea-plugin --` in the OpenIDEA repository).

```bash
cargo test
```

```bash
openidea-plugin build    # → dist/plugin.wasm, then check
```

## Debugging in the IDE

```bash
openidea-plugin link .
```

`link` writes to the plugin directory of the released IDE by default; to link to the development build started by
`pnpm dev:app` only, set `OPENIDEA_PLUGINS_DIR=<dev data directory>/plugins`. Allow the capabilities in Settings ›
Plugins, open an iOS project, then after changing the code run `openidea-plugin build` and _Reload_ in Settings ›
Plugins.

## Release

```bash
RUSTFLAGS="--remap-path-prefix=$HOME=~" openidea-plugin build   # keeps home paths out of the wasm
```

```bash
openidea-plugin pack . --key <publisher private key> --publisher wildcatdownstairs
```

Attach the resulting `wildcatdownstairs.ios-hot-reload-<version>.oiplugin` to a GitHub Release, then open a PR to
[openidea-plugins](https://github.com/l0ng-ai/openidea-plugins) that updates `[[versions]]`.

## Contact

Questions, bugs and suggestions: [GitHub Issues](https://github.com/wildcatDownstairs/openidea-ios-hot-reload/issues).

## License

[MIT](LICENSE). InjectionNext is a separate project under its own MIT license; `templates/HotReload.swift` follows
the API of [Inject](https://github.com/krzysztofzablocki/Inject) (MIT) but contains no code from it.
