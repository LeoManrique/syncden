package app.syncden.ui

import app.syncden.core.CoreException
import app.syncden.core.InternalException
import app.syncden.core.IpcException

/**
 * Runs one request to the core and says how it failed: the core's reason
 * (or [PhoneCopy.NO_ANSWER] with none), or `null` when it succeeded. For a
 * control that shows its own failure next to itself.
 */
suspend fun failureOf(request: suspend () -> Unit): String? =
    try {
        request()
        null
    } catch (e: IpcException) {
        e.message ?: PhoneCopy.NO_ANSWER
    } catch (e: CoreException) {
        e.message ?: PhoneCopy.NO_ANSWER
    } catch (e: InternalException) {
        e.message ?: PhoneCopy.NO_ANSWER
    }
