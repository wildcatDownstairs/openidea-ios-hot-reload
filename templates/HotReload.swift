// Added by the OpenIDEA "iOS Hot Reload" plugin; edit or delete it freely.
// Debug simulator builds load InjectionNext and redraw SwiftUI views after each
// injection. The names match the Inject package (krzysztofzablocki/Inject):
// give a view `@ObserveInjection var forceRedraw` and end its body with
// `.enableInjection()`. UIKit-only apps call `_ = InjectionObserver.shared`
// once at launch. Release builds compile the no-op versions at the bottom.
import SwiftUI

#if DEBUG
import Combine

// @MainActor: the file builds in Swift 5 and Swift 6 language mode.
@MainActor
final class InjectionObserver: ObservableObject {
    static let shared = InjectionObserver()
    @Published private(set) var count = 0
    private var cancellable: AnyCancellable?

    private init() {
        #if targetEnvironment(simulator)
        // The bundle connects to InjectionNext.app, or runs on its own when the app isn't running.
        _ = Bundle(path: "/Applications/InjectionNext.app/Contents/Resources/iOSInjection.bundle")?.load()
        #endif
        cancellable = NotificationCenter.default
            .publisher(for: Notification.Name("INJECTION_BUNDLE_NOTIFICATION"))
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.count += 1 }
    }
}

@MainActor
@propertyWrapper
struct ObserveInjection: DynamicProperty {
    @ObservedObject private var observer = InjectionObserver.shared
    init() {}
    var wrappedValue: Int { observer.count }
}

extension View {
    /// Erases the view's type, so a body whose type changed can still be swapped in.
    func enableInjection() -> some View { AnyView(self) }
}
#else
@propertyWrapper
struct ObserveInjection {
    init() {}
    var wrappedValue: Int { 0 }
}

extension View {
    @inlinable func enableInjection() -> some View { self }
}
#endif
