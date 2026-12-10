import SwiftUI
import SyncdenKit
import UIKit

@main
struct SyncdenApp: App {
    @UIApplicationDelegateAdaptor private var delegate: AppDelegate
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(delegate.model)
                .onOpenURL { url in _ = GoogleIdToken.handle(url) }
        }
        .onChange(of: scenePhase, initial: true) { _, phase in
            delegate.model.scenePhaseChanged(phase)
        }
    }
}

/// The process's start: the log sink and the app model first, then the
/// background runs' handlers, which iOS requires before the app finishes
/// launching. A launch iOS makes for a background run comes through here
/// too, with no screen.
final class AppDelegate: NSObject, UIApplicationDelegate {
    let model: AppModel

    override init() {
        Log.install(UnifiedLogSink())
        model = AppModel()
        super.init()
    }

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        model.background.register()
        return true
    }
}
