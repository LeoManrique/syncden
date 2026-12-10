import javax.inject.Inject

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

// Resolved once by settings.gradle.kts.
val rustWorkspaceDir = file(gradle.extra["syncden.rustWorkspace"] as String)
val cargoExecutable = gradle.extra["syncden.cargo"] as String
val appVersion = gradle.extra["syncden.version"] as String

android {
    namespace = "app.syncden"
    // Current androidx releases require compiling against API 37. This only
    // decides which platform APIs the compiler sees; the app still targets and
    // runs on Android 16 (API 36) and newer.
    compileSdk = 37
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "app.syncden"
        minSdk = 36
        targetSdk = 36
        versionName = appVersion
        // Android refuses an update whose code is lower than the installed one,
        // so the code follows the version: 0.7.1 is 701.
        versionCode = appVersion.substringBefore('-').split('.').map(String::toInt)
            .let { (major, minor, patch) -> major * 10_000 + minor * 100 + patch }
        ndk { abiFilters += "arm64-v8a" }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
    }

    // The JVM tests run app code that logs; android.util.Log answers its
    // defaults there instead of throwing.
    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

/** A cargo command run in the Rust workspace, with cargo's own directory on the PATH. */
abstract class CargoTask : DefaultTask() {
    @get:Inject
    protected abstract val exec: ExecOperations

    @get:Input
    abstract val cargo: Property<String>

    @get:Internal
    abstract val workspace: DirectoryProperty

    protected fun runCargo(vararg args: String, env: Map<String, String> = emptyMap()) {
        exec.exec {
            workingDir(workspace.get().asFile)
            environment("PATH", File(cargo.get()).parent + File.pathSeparator + System.getenv("PATH"))
            environment(env)
            commandLine(listOf(cargo.get()) + args)
        }
    }
}

/** The core as `arm64-v8a/libsyncden_uniffi.so` under [outputDir], built by cargo-ndk. */
abstract class CargoNdkBuild : CargoTask() {
    @get:Internal
    abstract val ndkDirectory: DirectoryProperty

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    init {
        doNotTrackState("Gradle cannot see the Rust sources; cargo decides what is stale")
    }

    @TaskAction
    fun build() {
        runCargo(
            "ndk", "--target", "arm64-v8a", "--output-dir", outputDir.get().asFile.absolutePath,
            "build", "--release", "--package", "syncden-uniffi",
            env = mapOf("ANDROID_NDK_HOME" to ndkDirectory.get().asFile.absolutePath),
        )
    }
}

/**
 * The Kotlin bindings of [library], generated from the built library itself so
 * the two always come from the same UniFFI version.
 */
abstract class UniffiBindgen : CargoTask() {
    @get:InputFile
    abstract val library: RegularFileProperty

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @TaskAction
    fun generate() {
        runCargo(
            "run", "--package", "syncden-uniffi", "--features", "cli", "--bin", "uniffi-bindgen", "--",
            "generate", "--language", "kotlin", "--no-format",
            "--out-dir", outputDir.get().asFile.absolutePath, library.get().asFile.absolutePath,
        )
    }
}

androidComponents {
    onVariants { variant ->
        val suffix = variant.name.replaceFirstChar(Char::titlecase)
        val coreLibrary = tasks.register<CargoNdkBuild>("buildRustCore$suffix") {
            cargo.set(cargoExecutable)
            workspace.set(rustWorkspaceDir)
            ndkDirectory.set(androidComponents.sdkComponents.ndkDirectory)
        }
        variant.sources.jniLibs?.addGeneratedSourceDirectory(coreLibrary, CargoNdkBuild::outputDir)

        val coreBindings = tasks.register<UniffiBindgen>("generateCoreBindings$suffix") {
            cargo.set(cargoExecutable)
            workspace.set(rustWorkspaceDir)
            library.set(coreLibrary.flatMap { it.outputDir.file("arm64-v8a/libsyncden_uniffi.so") })
        }
        variant.sources.kotlin?.addGeneratedSourceDirectory(coreBindings, UniffiBindgen::outputDir)
    }
}

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.material3)
    implementation(libs.core.ktx)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.viewmodel.compose)
    implementation(libs.lifecycle.runtime.compose)
    implementation(libs.lifecycle.process)
    implementation(libs.lifecycle.viewmodel.navigation3)
    implementation(libs.navigation3.runtime)
    implementation(libs.navigation3.ui)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.credentials)
    implementation(libs.credentials.play.services.auth)
    implementation(libs.googleid)
    implementation(libs.work.runtime.ktx)
    // JNA's Android build ships its native dispatcher per ABI inside the aar.
    implementation(variantOf(libs.jna) { artifactType("aar") })

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
}
