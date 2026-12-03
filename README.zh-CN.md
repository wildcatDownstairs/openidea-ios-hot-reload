# OpenIDEA iOS Hot Reload

[English](https://github.com/wildcatDownstairs/openidea-ios-hot-reload/blob/main/README.md) · 简体中文

**入口：** _Tools › iOS Hot Reload: Set Up Hot Reload…_、_Show Checklist_ 和 _Show Status_；打开 Xcode 工程里的 Swift 文件时，状态栏还有
_Hot Reload_ 项。

在 [OpenIDEA](https://github.com/l0ng-ai/openidea) 里给 iOS 模拟器中运行的 SwiftUI、UIKit 应用做热重载：改一个视图、
保存，正在运行的应用就显示新内容，不用重新构建。注入本身由 [InjectionNext](https://github.com/johnno1962/InjectionNext)
（MIT，作者 John Holdsworth）完成；本插件负责为它配置工程、告诉它要监视哪些目录、显示它的状态。这是
[l0ng-ai/openidea#6665](https://github.com/l0ng-ai/openidea/issues/6665) F7 项的社区插件（SwiftUI Preview 无法提供，
热重载是可行的替代）。

- **Set Up Hot Reload…**（Tools 菜单、状态栏菜单、Find Action）：列出工程需要的改动，确认后写入 `HotReload.xcconfig`
  （只对 Debug 生效的构建设置），并把它设为应用 target 的 Debug 基础配置（在工程已经使用的基础 `.xcconfig` 里加一行
  `#include?`；Debug 配置还没有基础配置时，在 `project.pbxproj` 里设置 `baseConfigurationReference`），在 `@main`
  应用文件旁边放 `HotReload.swift`，开启 InjectionNext 的控制 socket 并启动 InjectionNext。之后打开
  **Hot Reload Checklist**：列出已完成和剩下的步骤（缺少的权限、要标记的视图、构建并运行）。
- **Show Checklist**：不写入任何文件，只打开同一份清单。缺少权限时清单会写明，并提供 _Open Permissions_ 去授予。
- **状态栏**：_off_（InjectionNext 没有运行）、_waiting for app_、_connected_、_injected ContentView.swift_ 或
  _ContentView.swift failed_。点击弹出菜单：_Show Status_（详情和 InjectionNext 的日志）、_Set Up Hot Reload…_。Set Up、构建、应用连接和保存之后都会更新。
- **保存** `.swift` 文件时：InjectionNext 自己的文件监视会重新编译它；插件跟踪它的日志几秒钟并显示结果（编译错误
  写到输出里）。
- **过期的构建日志**：InjectionNext 从它最后看到的构建日志里读取编译命令。如果这个日志不属于任何已打开的工程（应用
  是在 InjectionNext 没运行时构建的），或者保存后报 _Could not locate command_，插件会让它改读本工程 DerivedData
  目录里最新的日志。
- 用 `xcodebuild` 构建的应用也可以，不限于 Xcode 构建；不需要打开 Xcode。
- 仅 macOS。

## 工作方式

| 步骤 | 由谁完成 |
| ---- | -------- |
| 构建（Debug，模拟器） | 你，或 OpenIDEA 的 Xcode 运行配置（`xcodebuild`）。`HotReload.xcconfig` 加上 `-Xlinker -interposable`、`EMIT_FRONTEND_COMMAND_LINES=YES`、`COMPILATION_CACHE_ENABLE_CACHING=NO`，都带 `[config=Debug]` |
| 加载注入代码 | `HotReload.swift`：Debug 模拟器构建里，第一个使用 `@ObserveInjection` 的视图出现时加载 `/Applications/InjectionNext.app/Contents/Resources/iOSInjection.bundle`；bundle 连接 `127.0.0.1:8887` 上的 InjectionNext.app |
| 监视源码 | InjectionNext.app，监视插件通过控制 socket（`watch_project`）交给它的目录 |
| 重新编译保存的文件 | InjectionNext.app：在被监视目录里最新的 `.xcactivitylog` 中找到该文件的编译命令（`~/Library/Developer` 总是被监视），编译并链接成 dylib |
| 加载 | 应用里的 bundle：替换新的函数体，然后发出 `INJECTION_BUNDLE_NOTIFICATION` |
| 重绘 SwiftUI | `HotReload.swift`：`@ObserveInjection` 监听这个通知；`.enableInjection()` 擦除视图类型，让改过的 body 能换进去 |
| 状态、结果 | 本插件：通过 `/tmp/InjectionNext-control.sock` 调用 `status`、`get_logs` |

插件交给 InjectionNext 的是项目根目录下含 Swift 源码的**子目录**，从不交出直接包含 `.xcodeproj` 或 `.xcworkspace`
的目录：让 InjectionNext 监视这种目录时，它会自己修改该工程的 `project.pbxproj`（加上链接参数，并留下
`project.pbxproj.prepatch` 备份）。

## 选哪个注入工具，不用 Xcode 能不能工作？

调研于 2026 年 11 月（Xcode 27.1、iOS 27.0 模拟器）。四个工具都出自 John Holdsworth，都是 MIT 许可。

| 工具 | 最新版本 | 形式 | 从哪里拿到编译命令 | 不用 Xcode（`xcodebuild`） | Xcode 27 |
| ---- | -------- | ---- | ------------------ | -------------------------- | -------- |
| [InjectionNext](https://github.com/johnno1962/InjectionNext) | 2.0.2RC6（2026-11-10） | 菜单栏应用 + bundle 或 SPM 包 | 由它启动 Xcode 时读 Xcode 的输出；否则（Watch Project 模式）读被监视目录里的构建日志，或可选的编译器代理（修改工具链） | **可以**，Watch Project 模式，本仓库已验证 | 支持（2.0.1 和 2.0.2RC6 写明） |
| [InjectionIII](https://github.com/johnno1962/InjectionIII) | 5.2.1RC5（2026-06-14） | 菜单栏应用 + bundle | `~/Library/Developer/Xcode/DerivedData` 里的构建日志 | 部分：找不到自定义 `-derivedDataPath` 的日志 | 未说明；InjectionNext 是它的后继 |
| [InjectionLite](https://github.com/johnno1962/InjectionLite) | 3.0.3 | SPM 包，在应用内运行 | 主目录下任意位置的构建日志 | 可以 | 是 InjectionNext 的后备引擎 |
| [HotReloading](https://github.com/johnno1962/HotReloading) | 5.1.0（最后提交 2026-05） | SPM 包 | 构建日志 | 可以 | 已被 InjectionLite 取代 |

选 InjectionNext 的原因：它是仍在维护、支持 Xcode 27 的那个；它的 bundle 不需要往工程里加包（因此不用改
`project.pbxproj`）；它有控制 socket（`/tmp/InjectionNext-control.sock`，需手动开启），插件可以通过它指定监视目录、
读取状态和日志。InjectionNext.app 没有运行时，同一个 bundle 会退回到应用内的 InjectionLite，监视整个主目录；
热重载仍然可用，但状态栏看不到。

用一个一次性的 SwiftUI 应用、以 `xcodebuild -derivedDataPath <DerivedData 之外的目录>` 构建验证过：应用能连上，
InjectionNext 在该次构建的日志里找到 `ContentView.swift` 的编译命令，约 3 秒重新编译完，运行中的应用显示新文字。
Xcode 27.1 下 InjectionNext 提示 _Falling back to "builtin" compilation_（Xcode 的日志里是 `builtin-SwiftCompile`
行）；这种模式只能注入应用自身模块的文件，不能注入 Swift 包或 framework 里的文件。

**`~/Library/Developer` 之外的 DerivedData。** InjectionNext 只读取它监视的目录里的构建日志。Xcode 和普通的
`xcodebuild` 把日志写在 `~/Library/Developer/Xcode/DerivedData`，那里总是被监视。用 `-derivedDataPath` 指到别处的
构建（旧版 OpenIDEA 的 Xcode 运行配置用它缓存里的目录；现在的版本构建到 Xcode 默认的 DerivedData）需要把那个目录填进插件设置 _Extra folders for InjectionNext
to watch_，填好后再构建一次。

## 要求

- macOS、带 iOS 模拟器运行时的 Xcode、能为模拟器构建的应用 target
- `/Applications` 里的 [InjectionNext](https://github.com/johnno1962/InjectionNext/releases) 2.0.1 或更新版本（插件
  不会安装它）。Set Up 会开启它的控制 socket 并启动它。不要用它的 _Launch Xcode_ 或 _Watch Project_ 菜单项，监视
  目录由插件告诉它。
- 插件 API 1.19 的 OpenIDEA（0.1.56 或更新），已信任的项目

安装时申请的权限：

| 权限 | 必需 | 用途 |
| ---- | ---- | ---- |
| `project.read` | 是 | 查找 `.xcodeproj`、Swift 源码、`@main` 应用文件和基础 `.xcconfig` |
| `events` | 是 | Swift 文件保存、编辑器焦点（刷新状态栏） |
| `ipc:/tmp/InjectionNext-control.sock` | 是 | InjectionNext 的控制 socket：状态、监视目录、日志 |
| `project.write` | 可选 | Set Up 写入 `HotReload.xcconfig`、`HotReload.swift` 和 Debug 基础配置（经你确认） |
| `fs.read:/Applications/InjectionNext.app` | 可选 | 区分“没有安装”和“没有运行” |
| `process:defaults` | 可选 | 开启 InjectionNext 的控制 socket；读取它正在用的构建日志 |
| `process:open` | 可选 | 启动 InjectionNext（Set Up） |
| `fs.read:~/Library/Developer/Xcode/DerivedData` | 可选 | 找到工程的 DerivedData 目录和最新的构建日志 |
| `fs.write:~/Library/Developer/Xcode/DerivedData` | 可选 | 原样重写这个日志，让 InjectionNext 改读它 |
| `fs.read:~/Library/Preferences/com.johnholdsworth.InjectionNext.plist` | 可选 | InjectionNext 在构建和连接后保存它，状态栏据此更新 |

缺少可选权限时，Set Up 做能做的部分，清单里写明缺哪个权限。

## 使用

1. 运行 **iOS Hot Reload: Set Up Hot Reload…** 并确认。然后按它打开的 **Hot Reload Checklist** 操作（_Show Checklist_
   可以再次打开）。插件自己做不了的步骤都在里面，例如工程逐个列文件时，把 `HotReload.swift` 加到应用 target。
2. 授予清单里列出的权限（_Open Permissions_），再运行一次 Set Up。
3. 在每个需要重绘的 SwiftUI 视图里：

   ```swift
   struct ContentView: View {
       @ObserveInjection var forceRedraw

       var body: some View {
           Text("Hello")
               .enableInjection()
       }
   }
   ```

   只用 UIKit 时：启动时调用一次 `_ = InjectionObserver.shared`；需要重建视图的 view controller 实现
   `@objc func injected()`。
4. 在模拟器上构建并运行应用（Debug）。状态栏显示 _connected_。
5. 修改函数体或视图的 `body`，保存：状态栏显示 _injected …_，应用随之更新。

`@ObserveInjection` / `.enableInjection()` 沿用 [Inject](https://github.com/krzysztofzablocki/Inject) 包的名字，
以后换成那个包不用改视图。

## 限制

- 只支持 iOS 模拟器上的 Debug 构建。真机需要 InjectionNext 的 _Enable Devices_ 和一个复制 bundle 的构建阶段，本插件
  不负责；Release 构建不受影响。
- 只能改函数体（包括 `body` 这类计算属性）。增删或改名存储属性、改函数签名、给非 final 类加方法或调整方法顺序、
  改变泛型布局，都需要重新构建。`@State` 的值会保留；新增的 `@State` 属性不会出现。
- Xcode 27（"builtin" 编译）下：只能注入应用 target 自身的文件，不能注入 Swift 包或 framework 的文件。
- 不支持 Whole Module 编译和编译缓存（xcconfig 已为 Debug 关闭缓存）。
- 直接放在 `.xcodeproj` 旁边（不在子目录里）的 Swift 文件不会被监视：Show Status 会列出这些文件。
- InjectionNext 一次只服务一个应用，并读取它见到的最新一份构建日志。打开两个 Xcode 工程时，插件不会在两者的日志之间
  来回切换；如果保存因此失败，会切到所保存文件所在的工程（再保存一次）。
- 来自 `~/Library/Developer/Xcode/DerivedData` 以外的 DerivedData 目录的构建日志优先于 Xcode 自己的。所以期间如果用自定义
  `-derivedDataPath` 构建了别的项目（另一个 OpenIDEA 窗口、另一份 checkout），InjectionNext 会去那个项目的日志里找编译命令；
  重新构建一次你的应用即可恢复。
- 在 Xcode 27 下只读取最新的一份构建日志：一次什么都没编译的构建之后，注入会失败，
  直到某次构建真正重新编译了文件（改动应用里的一个文件再构建）。
- `.enableInjection()` 在 Debug 构建里会把视图包进 `AnyView`。
- `HotReload.swift` 可在 Swift 5 和 Swift 6 语言模式下编译（观察者标为 `@MainActor`）。
- 如果 InjectionNext 提出要修改你的工程，选 _No Thanks_：xcconfig 已经设置了那个参数。

## 目录结构

```
plugin.toml              清单
settings.schema.json     插件设置（额外的监视目录）
icon.svg, icon_dark.svg 插件图标（浅色、深色主题）
src/lib.rs               命令、状态栏、保存处理、控制 socket
src/setup.rs             工程需要什么、pbxproj 的修改（纯函数，有测试）
src/injection.rs         InjectionNext 的请求和应答（纯函数，有测试）
templates/               写入工程的 HotReload.xcconfig 和 HotReload.swift
Cargo.toml
```

## 构建

需要带 `wasm32-wasip2` target 的 Rust，以及支持 API 1.19 的 `openidea-plugin`（随 OpenIDEA 发布，或在 OpenIDEA
仓库里 `cargo run -p ide-host --bin openidea-plugin --`）。

```bash
cargo test
```

```bash
openidea-plugin build    # → dist/plugin.wasm，然后检查
```

## 在 IDE 中调试

```bash
openidea-plugin link .
```

`link` 默认写入正式版 IDE 的插件目录；只想链接到 `pnpm dev:app` 启动的开发版，设置
`OPENIDEA_PLUGINS_DIR=<开发版数据目录>/plugins`。在 Settings › Plugins 里允许所需权限，打开一个 iOS 项目；改完代码后
运行 `openidea-plugin build`，再在 Settings › Plugins 里点 _Reload_。

## 发布

```bash
RUSTFLAGS="--remap-path-prefix=$HOME=~" openidea-plugin build   # wasm 里不留本机 home 路径
```

```bash
openidea-plugin pack . --key <发布者私钥> --publisher wildcatdownstairs
```

把生成的 `wildcatdownstairs.ios-hot-reload-<version>.oiplugin` 附到 GitHub Release，再向
[openidea-plugins](https://github.com/l0ng-ai/openidea-plugins) 提 PR 更新 `[[versions]]`。

## 联系

问题、bug 和建议：[GitHub Issues](https://github.com/wildcatDownstairs/openidea-ios-hot-reload/issues)。

## 许可

[MIT](LICENSE)。InjectionNext 是独立项目，使用它自己的 MIT 许可；`templates/HotReload.swift` 沿用
[Inject](https://github.com/krzysztofzablocki/Inject)（MIT）的 API，但不包含它的代码。
