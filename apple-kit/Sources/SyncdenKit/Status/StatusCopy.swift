import Foundation

/// Relay connectivity copy for the status line, the status card and the
/// Settings connection box, keyed on the daemon's stable `code` and `reason`.
/// Unknown codes get the general words.
public enum RelayCopy {
    /// Settings' connection pill: the relay's status in a word and its tone.
    /// Signed out, or before the first status, it reads Disconnected.
    public static func pill(_ status: RelayStatusInfo?) -> (label: String, tone: StatusTone) {
        switch status?.status {
        case "connected": return (ContractCopy.relayPillConnected, .fine)
        case "connecting": return (ContractCopy.relayPillConnecting, .busy)
        case "offline": return (offlinePillLabel(status?.offline_reason), .warning)
        case "error": return (errorPillLabel(status?.error?.code), .error)
        default: return (ContractCopy.relayPillDisconnected, .quiet)
        }
    }

    /// Short pill label for the offline state (network vs. server outage).
    public static func offlinePillLabel(_ reason: String?) -> String {
        reason == "server" ? ContractCopy.relayOfflinePillServer : ContractCopy.relayOfflinePillOther
    }

    /// The time the relay went offline, as Home's card and Settings say it
    /// ("4:05 PM"); nil when it is not known.
    public static func offlineSince(_ since: String?) -> String? {
        guard let since, let date = parseISODate(since) else { return nil }
        return date.formatted(date: .omitted, time: .shortened)
    }

    /// Settings-box body for the offline state.
    public static func offlineBody(_ reason: String?) -> String {
        reason == "server" ? ContractCopy.relayOfflineBodyServer : ContractCopy.relayOfflineBodyOther
    }

    /// Short pill label for a terminal error code.
    public static func errorPillLabel(_ code: String?) -> String {
        switch code {
        case "unauthorized": return ContractCopy.relayErrorPillUnauthorized
        case "device_limit_exceeded": return ContractCopy.relayErrorPillDeviceLimit
        default: return ContractCopy.relayErrorPillOther
        }
    }

    /// Settings-box headline for a terminal error code. An unknown code gets
    /// the general headline, the daemon's own message going under it, as on
    /// Home's status card.
    public static func errorHeadline(_ code: String?) -> String {
        switch code {
        case "unauthorized": return ContractCopy.relayErrorHeadlineUnauthorized
        case "device_limit_exceeded": return ContractCopy.relayErrorHeadlineDeviceLimit
        default: return ContractCopy.relayErrorHeadlineOther
        }
    }
}

/// Why a row failed, in a few words: Sync details' rows and the Files
/// inspector's box. Exhaustive over the contract's `FailReason`.
public enum FailReasonCopy {
    /// `limit` is the relay's per-file limit when one is known
    /// (`RelayStore.maxFileSize`); the too-large reason then names it.
    public static func label(_ reason: FailReason, limit: Int64?) -> String {
        switch reason {
        case .fileTooLarge:
            guard let limit else { return ContractCopy.failReasonFileTooLarge }
            return fillCopy(ContractCopy.tooLargeForLimit, ["size": formatSize(limit)])
        case .storageFull: return ContractCopy.failReasonStorageFull
        case .relayRejected: return ContractCopy.failReasonRelayRejected
        case .unreadable: return ContractCopy.failReasonUnreadable
        case .relayUnavailable: return ContractCopy.failReasonRelayUnavailable
        case .downloadFailed: return ContractCopy.failReasonDownloadFailed
        }
    }
}

/// The damaged configuration's copy: the daemon found `sync-folders.yaml`,
/// could not use it, and left it untouched. `body` is exhaustive over the
/// contract's `ConfigDamageReason`.
public enum ConfigDamageCopy {
    public static let headline = ContractCopy.configDamageHeadline

    /// Says that the file was kept as it is, with the folders and this
    /// device's identity still in it.
    public static let preserved = ContractCopy.configDamagePreserved

    public static let cta = ContractCopy.configDamageCta

    public static func body(_ reason: ConfigDamageReason) -> String {
        switch reason {
        case .unreadable: return ContractCopy.configDamageBodyUnreadable
        case .unparseable: return ContractCopy.configDamageBodyUnparseable
        case .empty: return ContractCopy.configDamageBodyEmpty
        }
    }
}
