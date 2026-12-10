package app.syncden.ui.files

import app.syncden.contract.ContractCopy
import app.syncden.contract.FailReason
import app.syncden.contract.FileStatus
import app.syncden.ui.BadgeKind
import app.syncden.ui.StatusBadge
import app.syncden.ui.fillCopy
import app.syncden.ui.isTooLarge

/**
 * A file's status as its row and its details show it: a parked too-large
 * upload reads "Too large" in the warning colours, since it waits rather than
 * fails; every other row reads its status. Exhaustive, with no fallback.
 */
fun fileBadge(status: FileStatus, reason: FailReason?): StatusBadge =
    if (isTooLarge(status, reason)) {
        StatusBadge(ContractCopy.tooLarge, BadgeKind.Warning)
    } else {
        when (status) {
            FileStatus.Synced -> StatusBadge(ContractCopy.fileStatusSynced, BadgeKind.Success)
            FileStatus.Pending -> StatusBadge(ContractCopy.fileStatusPending, BadgeKind.Warning)
            FileStatus.PendingDelete -> StatusBadge(ContractCopy.fileStatusPendingDelete, BadgeKind.Warning)
            FileStatus.Uploading -> StatusBadge(ContractCopy.fileStatusUploading, BadgeKind.Info)
            FileStatus.Downloading -> StatusBadge(ContractCopy.fileStatusDownloading, BadgeKind.Download)
            FileStatus.ErrorUpload -> StatusBadge(ContractCopy.fileStatusErrorUpload, BadgeKind.Error)
            FileStatus.ErrorDownload -> StatusBadge(ContractCopy.fileStatusErrorDownload, BadgeKind.Error)
            FileStatus.ErrorSave -> StatusBadge(ContractCopy.fileStatusErrorSave, BadgeKind.Error)
            FileStatus.Ignored -> StatusBadge(ContractCopy.fileStatusIgnored, BadgeKind.Neutral)
        }
    }

/**
 * The delete's question, naming how many [devices] sync the folder; `null`
 * (the list is not read yet, or does not hold the folder) asks about every
 * device rather than a number nobody verified.
 */
fun deleteQuestion(name: String, devices: Int?): String =
    when {
        devices == null -> fillCopy(ContractCopy.filesDeleteQuestion, "name" to name)
        devices <= 1 -> fillCopy(ContractCopy.filesDeleteQuestionOne, "name" to name)
        else -> fillCopy(ContractCopy.filesDeleteQuestionMany, "name" to name, "count" to devices)
    }
