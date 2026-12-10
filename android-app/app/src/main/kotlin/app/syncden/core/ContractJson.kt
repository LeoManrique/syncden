package app.syncden.core

import kotlinx.serialization.json.Json

/**
 * The JSON of the IPC contract. Unknown keys are skipped, because the wire
 * only ever grows; absent optional fields decode as null and null ones are
 * left out of request bodies.
 */
val contractJson = Json {
    ignoreUnknownKeys = true
    explicitNulls = false
}
