package app.syncden.ui

import app.syncden.contract.ContractCopy

/**
 * The words only the phone shows. Words every client shares come from
 * `ContractCopy`.
 */
object PhoneCopy {
    /** The app's name: Home's title. */
    const val APP_NAME = "Syncden"

    /** The gate before the core starts: All files access, and the way to allow it. */
    const val ALL_FILES_TITLE = "Allow access to all files"
    const val ALL_FILES_BODY =
        "Syncden keeps folders in your phone's storage in sync with your other devices, so it has to read " +
            "and write every file in them. Android allows that only through All files access. Sync stays " +
            "off until it is allowed."
    const val OPEN_SETTINGS = "Open settings"

    /** The core's failure behind the gate's Details, when the core gave no reason. */
    const val CORE_NOT_STARTED = "The core could not start."
    const val CORE_FAILED_ANSWERING = "The core failed answering."
    const val ALL_FILES_MISSING = "All files access is not allowed."

    /** A failed sign-in, before the reason: Google's step, or the core's after it. */
    const val GOOGLE_SIGN_IN_FAILED = "Google sign-in failed: "
    const val SIGN_IN = "sign in"

    /** What a failed open of the web dashboard was trying to do, for [couldNot], and why it fails. */
    const val OPEN_DASHBOARD = "open dashboard"
    const val NO_BROWSER = "no app on this phone opens web links"

    /** The Account tab's Settings row, under its title. */
    const val SETTINGS_ROW_DETAIL = "Background sync, ignore patterns and connection"

    /** Settings' first section: how Android lets the app sync in the background. */
    const val BACKGROUND_SYNC = "Background sync"
    const val BATTERY = "Battery"
    const val BATTERY_UNRESTRICTED = "Unrestricted: files sync in the background on schedule."
    const val BATTERY_OPTIMIZED = "Optimized: Android may hold background sync back for hours while the phone is idle."
    const val ALLOW_BACKGROUND = "Allow background use"
    const val AUTOSTART = "Autostart"
    const val AUTOSTART_NOTE =
        "Xiaomi phones also stop apps from running in the background unless Autostart is on. " +
            "Turn it on in the app's settings, under Autostart."
    const val OPEN_APP_SETTINGS = "Open app settings"

    /** Settings' Connection section before the relay's status was first read. */
    const val CONNECTION_UNREAD = "The connection hasn't been read yet."

    /** Settings' last section: the app's version. */
    const val ABOUT = "About"

    /** Sign Out while the request is out, and what a refused one was trying to do, for [couldNot]. */
    const val SIGNING_OUT = "Signing out…"
    const val SIGN_OUT = "sign out"

    /** The folder picker's title. */
    const val CHOOSE_FOLDER = "Choose a folder"

    /** The picker's question for a new folder; a joined one asks in the contract's words. */
    const val CHOOSE_NEW_FOLDER = "Choose where the new folder lives on this phone"

    /** The picker's top, and the start of the path under it. */
    const val PHONE_STORAGE = "Phone storage"

    const val STORAGE_UNAVAILABLE = "The phone's storage isn't available right now."
    const val FOLDER_UNREADABLE = "This folder can't be read."
    const val NO_SUBFOLDERS = "No folders here."

    /** The picker's way to make a directory on the phone, and its dialog. */
    const val CREATE_FOLDER = "Create folder"
    const val FOLDER_NAME = "Name"
    const val CREATE = "Create"
    const val CREATE_FAILED = "The folder couldn't be created."

    /** The picker's choice of the folder it shows. */
    const val USE_FOLDER = "Use this folder"

    /** Add Folder while the request is out. */
    const val ADDING = "Adding…"

    /** Add folder's way to start a folder no other device has. */
    const val NEW_FOLDER = "New folder"

    /** What a screen reader says of something that folds: a change group, a gate's Details. */
    const val EXPANDED = "Expanded"
    const val COLLAPSED = "Collapsed"

    /** The notice strip's link back to Home's card. */
    const val SHOW = "Show"

    /** What the Home tab's dot says to a screen reader, by its tone. */
    const val DOT_ERROR = "Needs attention"
    const val DOT_WARNING = "Something is waiting"
    const val DOT_BUSY = "Working"

    /** The remove button while the request is out. */
    const val REMOVING = "Removing…"

    /** What a failed folder request was trying to do, for [couldNot]. */
    const val PAUSE_FOLDER = "pause folder"
    const val RESUME_FOLDER = "resume folder"
    const val REMOVE_FOLDER = "remove folder"
    const val SAVE_NAME = "save the name"
    const val ADD_FOLDER = "add folder"

    /** Why a new folder's id was refused before it was sent. */
    const val DUPLICATE_ID = "a folder with this id already exists"

    /** An ignore list's Save; the core's detail names the refused line. */
    const val SAVE_PATTERNS = "save the patterns"

    /** A folder's Options row to its own ignore patterns: "Ignore patterns (3)". */
    fun ignorePatternsRow(count: Int): String = "${ContractCopy.settingsIgnoreTitle} ($count)"

    /** A failed request's reason when the core gave none. */
    const val NO_ANSWER = "the core did not answer"

    /** A failed request: "Couldn't pause folder: {detail}". */
    fun couldNot(action: String, detail: String?): String = "Couldn't $action: ${detail ?: NO_ANSWER}"
}
