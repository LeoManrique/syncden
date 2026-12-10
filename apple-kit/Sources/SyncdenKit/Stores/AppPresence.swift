/// Whether the app is in front of the user: the gate for the polls that read
/// the relay (billing, the account's devices), which pause while nobody can
/// see what they would show. Each app implements it its own way.
@MainActor
public protocol AppPresence: AnyObject {
    /// Whether one of the app's windows can be seen.
    var visible: Bool { get }

    /// Called after every change of `visible`.
    func onChange(_ observer: @escaping @MainActor () -> Void)

    /// Called when the app comes back to the front: the moment a change made
    /// in the browser (a checkout, a device removed) lands.
    func onActivate(_ observer: @escaping @MainActor () -> Void)
}
