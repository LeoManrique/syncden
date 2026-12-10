package app.syncden.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.core.net.toUri
import app.syncden.contract.ContractPolicy

/** A web dashboard page the app links to. */
enum class DashboardPage(val path: String) {
    /** "Manage devices": the device-limit sign-in card, the Devices page, the device-limit issue. */
    Devices(ContractPolicy.dashboardDevicesPath),

    /** "Manage plan": the Account tab's plan card, the storage issues. */
    Plan(ContractPolicy.dashboardPlanPath),
}

/**
 * [page] under [relayUrl], the relay the core is pinned to (`dashboard_url`),
 * or under the managed relay when the URL is empty. Every trailing slash on
 * the base is absorbed.
 */
fun dashboardUrl(relayUrl: String, page: DashboardPage): String {
    val base = relayUrl.ifEmpty { ContractPolicy.managedRelayUrl }
    return base.trimEnd('/') + page.path
}

/**
 * Open [url] in the browser: `null` once it opened, or why it could not,
 * which is also logged. With no browser installed there is nothing to open
 * it in.
 */
fun Context.openInBrowser(url: String): String? =
    try {
        startActivity(Intent(Intent.ACTION_VIEW, url.toUri()))
        null
    } catch (e: ActivityNotFoundException) {
        Log.w("SyncdenLinks", "no app opens $url: ${e.message}")
        PhoneCopy.NO_BROWSER
    }
