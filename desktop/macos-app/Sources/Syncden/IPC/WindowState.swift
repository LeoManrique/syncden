import Foundation
import SyncdenKit

/// Window geometry persisted to `<configdir>/window-state.yaml`, a flat
/// four-key file hand-parsed to avoid a YAML dependency. The default and
/// minimum sizes come from `ContractLayout`.
struct WindowState {
    var x: Int = -1
    var y: Int = -1
    var width: Int = Int(ContractLayout.windowDefaultWidth)
    var height: Int = Int(ContractLayout.windowDefaultHeight)

    /// A real saved position should be restored; a default (-1) means "center".
    var hasPosition: Bool { x >= 0 && y >= 0 }

    /// Loads geometry, falling back to defaults on any error, clamping the size
    /// to the window minimum so a corrupt file cannot produce a window smaller
    /// than it could be dragged to. A missing file is the first launch; any
    /// other read failure is logged.
    static func load() -> WindowState {
        let text: String
        do {
            text = try String(contentsOf: Paths.windowState(), encoding: .utf8)
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            return WindowState()
        } catch {
            Log.warn("window state read: \(error)")
            return WindowState()
        }
        var state = WindowState()
        for line in text.split(whereSeparator: \.isNewline) {
            let parts = line.split(separator: ":", maxSplits: 1)
            guard parts.count == 2, let value = Int(parts[1].trimmingCharacters(in: .whitespaces)) else {
                continue
            }
            switch parts[0].trimmingCharacters(in: .whitespaces) {
            case "x": state.x = value
            case "y": state.y = value
            case "width": state.width = value
            case "height": state.height = value
            default: break
            }
        }
        state.width = max(state.width, Int(ContractLayout.windowMinWidth))
        state.height = max(state.height, Int(ContractLayout.windowMinHeight))
        return state
    }

    /// Persists geometry, creating the config dir if needed. A failure is
    /// logged: the next launch would silently open at the default geometry.
    func save() {
        let yaml = "x: \(x)\ny: \(y)\nwidth: \(width)\nheight: \(height)\n"
        do {
            try FileManager.default.createDirectory(at: Paths.configDir(), withIntermediateDirectories: true)
            try yaml.write(to: Paths.windowState(), atomically: true, encoding: .utf8)
        } catch {
            Log.warn("window state save: \(error)")
        }
    }
}
