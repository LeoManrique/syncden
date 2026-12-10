/// A file's status in words, as its Files row and its details say it.
/// Exhaustive over the contract's `FileStatus`, so a new core status is a
/// compile error here rather than a silent "Unknown"; statuses that look
/// alike still read their own words. The colours are each app's own.
public enum FileStatusCopy {
    public static func label(_ status: FileStatus) -> String {
        switch status {
        case .synced: ContractCopy.fileStatusSynced
        case .pending: ContractCopy.fileStatusPending
        case .pendingDelete: ContractCopy.fileStatusPendingDelete
        case .uploading: ContractCopy.fileStatusUploading
        case .downloading: ContractCopy.fileStatusDownloading
        case .errorUpload: ContractCopy.fileStatusErrorUpload
        case .errorDownload: ContractCopy.fileStatusErrorDownload
        case .errorSave: ContractCopy.fileStatusErrorSave
        case .ignored: ContractCopy.fileStatusIgnored
        }
    }

    /// A parked too-large upload reads "Too large", since it waits for a
    /// larger plan rather than failing; every other file reads its status.
    public static func label(_ status: FileStatus, reason: FailReason?) -> String {
        isTooLarge(status: status, reason: reason) ? ContractCopy.tooLarge : label(status)
    }
}
