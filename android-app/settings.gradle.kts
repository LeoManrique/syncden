import groovy.json.JsonSlurper

pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

// The Rust workspace the app's native library is built from, and the cargo that
// builds it. The rustup proxy in ~/.cargo/bin honours the workspace's
// `rust-toolchain.toml`; `-Psyncden.cargo=<path>` (or the same key in
// ~/.gradle/gradle.properties) points at another one.
val rustWorkspace = file("../desktop")
val cargo = providers.gradleProperty("syncden.cargo")
    .orElse(providers.systemProperty("user.home").map { "$it/.cargo/bin/cargo" })
    .get()

// The app's version: the Rust workspace's single version, read from the
// workspace's own packages in `cargo metadata`.
@Suppress("UNCHECKED_CAST")
val rustPackages = JsonSlurper().parseText(
    providers.exec {
        workingDir = rustWorkspace
        commandLine(
            cargo, "metadata", "--format-version", "1", "--no-deps",
            "--manifest-path", "daemon/uniffi/Cargo.toml",
        )
    }.standardOutput.asText.get()
).let { (it as Map<String, Any>)["packages"] as List<Map<String, Any>> }

gradle.extra["syncden.rustWorkspace"] = rustWorkspace.absolutePath
gradle.extra["syncden.cargo"] = cargo
gradle.extra["syncden.version"] = rustPackages.single { it["name"] == "syncden-uniffi" }["version"] as String

dependencyResolutionManagement {
    repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "syncden-android"
include(":app")
