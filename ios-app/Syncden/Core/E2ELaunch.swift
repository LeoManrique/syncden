#if E2E
import Foundation
import SyncdenKit

/// Test hook: inert unless the app is built with `E2E`. Before the core boots it
/// resets and seeds the config dir, only when the `SYNCDEN_E2E_*` variables are set.
enum E2ELaunch {
    /// When `1`, the core's state and the test folders are emptied before the core boots.
    private static let resetKey = "SYNCDEN_E2E_RESET"
    /// A JSON object of config file names to their base64 content, written
    /// into the config dir before the core boots.
    private static let seedKey = "SYNCDEN_E2E_SEED"
    /// A JSON array of the directories the seeded folders live at, made
    /// before the core boots.
    private static let directoriesKey = "SYNCDEN_E2E_DIRECTORIES"
    /// Stands for the container's resolved path in seeded files and directories.
    private static let homeToken = "@HOME@"

    /// Reset and seed the config dir as the launch environment asks.
    static func prepare(configDir: URL) {
        let environment = ProcessInfo.processInfo.environment
        if environment[resetKey] == "1" {
            reset(configDir: configDir)
        }
        if let seed = environment[seedKey] {
            write(seed: seed, into: configDir)
        }
        if let directories = environment[directoriesKey] {
            make(directories: directories)
        }
    }

    /// Whether `path` lies inside the app's container, where test folders
    /// need no grant.
    static func inContainer(_ path: String) -> Bool {
        path.hasPrefix(home + "/")
    }

    /// The container's path with its links resolved by `realpath`, the form
    /// the core's e2e arm reports and compares paths in (`/private/var/...`,
    /// no trailing slash). `resolvingSymlinksInPath` would strip `/private`.
    private static var home: String {
        let path = URL.homeDirectory.path(percentEncoded: false)
        guard let resolved = realpath(path, nil) else { return path }
        defer { free(resolved) }
        return String(cString: resolved)
    }

    /// Documents/e2e, under which test folders live.
    private static var harnessFolders: URL {
        URL.documentsDirectory.appending(path: "e2e", directoryHint: .isDirectory)
    }

    /// Empty `configDir` and the test folders. The directory itself stays,
    /// with its backup exclusion.
    private static func reset(configDir: URL) {
        let files = FileManager.default
        let entries = (try? files.contentsOfDirectory(at: configDir, includingPropertiesForKeys: nil)) ?? []
        for entry in entries + [harnessFolders] {
            do {
                try files.removeItem(at: entry)
            } catch CocoaError.fileNoSuchFile {
                continue
            } catch {
                Log.error("e2e reset \(entry.path(percentEncoded: false)): \(error)")
            }
        }
        Log.info("e2e reset: the core's state and the test folders are empty")
    }

    /// Make each directory, which must lie inside the container.
    private static func make(directories: String) {
        guard let paths = try? JSONDecoder().decode([String].self, from: Data(directories.utf8)) else {
            Log.error("e2e directories are not a JSON array of paths")
            return
        }
        for path in paths.map({ $0.replacingOccurrences(of: homeToken, with: home) }) {
            guard inContainer(path), !path.split(separator: "/").contains("..") else {
                Log.error("e2e directory \(path) is outside the container; skipped")
                continue
            }
            do {
                try FileManager.default.createDirectory(atPath: path, withIntermediateDirectories: true)
            } catch {
                Log.error("e2e directory \(path): \(error)")
            }
        }
    }

    private static func write(seed: String, into configDir: URL) {
        guard let files = try? JSONDecoder().decode([String: String].self, from: Data(seed.utf8)) else {
            Log.error("e2e seed is not a JSON object of names to base64 content")
            return
        }
        for (name, encoded) in files {
            // A plain name only: the seed reaches nothing outside the config dir.
            guard !name.isEmpty, !name.contains("/"), name != ".", name != "..",
                  let data = Data(base64Encoded: encoded) else {
                Log.error("e2e seed: \(name) skipped")
                continue
            }
            let content = String(data: data, encoding: .utf8)
                .map { Data($0.replacingOccurrences(of: homeToken, with: home).utf8) } ?? data
            do {
                try content.write(to: configDir.appending(path: name), options: .atomic)
            } catch {
                Log.error("e2e seed \(name): \(error)")
            }
        }
        Log.info("e2e seed: wrote \(files.keys.sorted().joined(separator: ", "))")
    }
}
#endif
