// Declared once here so every module resolves the same plugin versions. The
// Compose and serialization plugins carry the Kotlin Gradle plugin version the
// build compiles with (AGP's built-in Kotlin takes the highest one declared).
plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.compose) apply false
    alias(libs.plugins.kotlin.serialization) apply false
}
