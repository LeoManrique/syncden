/// The phone's own copy, beside the generated `ContractCopy`.
nonisolated enum PhoneCopy {
    static let appName = "Syncden"

    /// A failed sign-in, before Google's reason.
    static let googleSignInFailed = "Google sign-in failed: "

    /// What a failed action was trying to do, for `couldNot`.
    static let signIn = "sign in"
    static let openDashboard = "open dashboard"
    static let addFolder = "add folder"

    /// Why the dashboard did not open.
    static let linkNotOpened = "the link could not be opened"

    /// Add folder's way to a folder no other device syncs.
    static let newFolder = "New folder"

    /// A button while its action is out.
    static let adding = "Adding…"
    static let removing = "Removing…"
    static let signingOut = "Signing out…"

    /// What a screen reader says of a change group that folds.
    static let expanded = "Expanded"
    static let collapsed = "Collapsed"

    /// The notice's way back to Home's card.
    static let show = "Show"

    /// The Home tab's badge while an error needs the user.
    static let errorBadge = "!"

    /// The Account tab's Settings row, under its title.
    static let settingsRowDetail = "Background sync, ignore patterns and connection"

    /// Settings' Connection section before the relay's status was first
    /// read, and its last section, the version.
    static let connectionUnread = "The connection hasn't been read yet."
    static let about = "About"

    /// Settings' first section: whether iOS lets the app sync in the
    /// background, and the way to the app's page in the Settings app.
    static let backgroundSync = "Background sync"
    static let backgroundRefresh = "Background App Refresh"
    static let on = "On"
    static let off = "Off"
    static let refreshOnNote = "iOS syncs your folders in the background now and then, more often once it learns when you use Syncden."
    static let refreshOffNote = "Files sync only while Syncden is open, and for a while after Sync now. Turn on Background App Refresh to let iOS sync them in the background."
    static let refreshRestrictedNote = "Background App Refresh isn't available on this iPhone. Files sync while Syncden is open, and for a while after Sync now."
    static let lowPowerNote = "Low Power Mode is on, so iOS holds background sync back until it is off."
    static let openSettings = "Open Settings"

    /// A folder the phone can no longer reach (the app that owns it was
    /// removed, the phone was restored, or access was taken back), and the
    /// way back to it.
    static let accessLost = "Access to this folder was lost"
    static let accessLostBody = "Pick the folder again in Files to keep syncing it."
    static let pickAgain = "Pick the folder again"

    /// What picking a folder again does with its files, by how many other
    /// devices sync it.
    static let rejoinNoteOthers = "Files missing there come back from your other devices."
    static let rejoinNoteLast = "No other device syncs this folder, so Syncden's copy is replaced by the folder you pick."
    static let rejoinNoteUnknown = "If no other device syncs this folder, Syncden's copy is replaced by the folder you pick."

    /// iOS did not grant the picked folder.
    static let accessNotGranted = "iOS didn't grant access to this folder"

    /// A folder picked again was removed but not added back: the add's own
    /// error, then the way back.
    static func rejoinFailed(_ addError: String?) -> String {
        "\(addError ?? couldNot(addFolder, noAnswer)) Add it again from Add folder."
    }

    /// "Sync now", and its Live Activity while it keeps going in the
    /// background.
    static let syncNow = "Sync now"
    static let syncNowTitle = "Syncing"
    static let syncNowChecking = "Checking folders"
    static func syncNowProgress(done: Int, total: Int) -> String {
        "\(done) of \(total) files"
    }

    /// No reason came back.
    static let noAnswer = "the core did not answer"

    /// "Couldn't sign in: the sync service isn't reachable".
    static func couldNot(_ action: String, _ detail: String) -> String {
        "Couldn't \(action): \(detail)"
    }
}
