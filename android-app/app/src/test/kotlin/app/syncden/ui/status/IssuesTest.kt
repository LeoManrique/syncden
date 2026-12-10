package app.syncden.ui.status

import app.syncden.contract.ConfigDamage
import app.syncden.contract.ConfigDamageReason
import app.syncden.contract.FailReason
import app.syncden.contract.FileStatus
import app.syncden.ui.plan.billing
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private val DAMAGE = ConfigDamage(path = "/data/sync-folders.yaml", reason = ConfigDamageReason.Unparseable, detail = "line 3")

class IssuesTest {
    @Test
    fun a_calm_app_has_no_issue() {
        assertEquals(emptyList<Issue>(), rankIssues(calmFacts()))
    }

    @Test
    fun the_issues_rank_damage_first_then_account_then_folders() {
        val facts = calmFacts(
            relayStatus = relay("error", errorCode = "unauthorized"),
            statuses = listOf(watch("tesis", "error", "root missing"), watch("notes", "paused")),
        ).copy(damage = DAMAGE)
        assertEquals(
            listOf(IssueKind.ConfigDamaged, IssueKind.Account, IssueKind.FoldersUnavailable, IssueKind.Paused),
            rankIssues(facts).map { it.kind },
        )
    }

    @Test
    fun offline_counts_every_listed_row_as_waiting() {
        val facts = calmFacts(
            relayStatus = relay("offline", offlineReason = "network"),
            queue = queueOf(uploads = listOf(upload("tesis", "a"), upload("notes", "b", FileStatus.ErrorUpload))),
        )
        val offline = rankIssues(facts).first()
        assertEquals(Issue.Offline(reason = "network", since = null, waiting = 2), offline)
    }

    @Test
    fun offline_does_not_count_a_too_large_file_as_waiting() {
        val facts = calmFacts(
            relayStatus = relay("offline", offlineReason = "network"),
            queue = queueOf(uploads = listOf(upload("tesis", "a"), tooLargeUpload("notes", "b"))),
        )
        val offline = rankIssues(facts).first()
        assertEquals(Issue.Offline(reason = "network", since = null, waiting = 1), offline)
    }

    @Test
    fun failed_files_name_their_folders_in_config_order() {
        val facts = calmFacts(
            queue = queueOf(
                uploads = listOf(upload("notes", "a", FileStatus.ErrorUpload)),
                downloads = listOf(download("tesis", "b", FileStatus.ErrorDownload)),
            ),
        )
        assertEquals(listOf(Issue.Failed(count = 2, folders = listOf("tesis", "notes"))), rankIssues(facts))
    }

    @Test
    fun failed_leaves_out_the_rows_the_storage_refused() {
        val facts = calmFacts(
            queue = queueOf(
                uploads = listOf(
                    upload("tesis", "a", FileStatus.ErrorUpload, FailReason.StorageFull),
                    upload("notes", "b", FileStatus.ErrorUpload, FailReason.Unreadable),
                ),
            ),
        )
        assertEquals(Issue.Failed(count = 1, folders = listOf("notes")), rankIssues(facts).single { it is Issue.Failed })
    }

    @Test
    fun only_storage_full_rows_raise_no_failed_issue() {
        val facts = calmFacts(
            queue = queueOf(uploads = listOf(upload("tesis", "a", FileStatus.ErrorUpload, FailReason.StorageFull))),
        )
        assertEquals(listOf(Issue.StorageFull(1)), rankIssues(facts))
    }

    @Test
    fun too_large_rows_raise_their_own_issue_with_their_folders() {
        val facts = calmFacts(queue = queueOf(uploads = listOf(tooLargeUpload("notes", "a"), tooLargeUpload("tesis", "b"))))
        assertEquals(listOf(Issue.TooLarge(count = 2, folders = listOf("tesis", "notes"))), rankIssues(facts))
    }

    @Test
    fun storage_full_ranks_before_failed_and_too_large_after() {
        val facts = calmFacts(
            queue = queueOf(
                uploads = listOf(
                    tooLargeUpload("tesis", "a"),
                    upload("tesis", "b", FileStatus.ErrorUpload),
                    upload("notes", "c", FileStatus.ErrorUpload, FailReason.StorageFull),
                ),
            ),
            statuses = listOf(watch("tesis", "watching"), watch("notes", "paused")),
        )
        assertEquals(
            listOf(IssueKind.StorageFull, IssueKind.Failed, IssueKind.TooLarge, IssueKind.Paused),
            rankIssues(facts).map { it.kind },
        )
    }

    @Test
    fun storage_full_is_an_error() {
        assertTrue(Issue.StorageFull(1).isError)
    }

    @Test
    fun too_large_files_are_a_warning() {
        assertFalse(Issue.TooLarge(1, listOf("tesis")).isError)
    }

    @Test
    fun too_large_files_touch_their_folders() {
        assertEquals(listOf("tesis"), Issue.TooLarge(1, listOf("tesis")).folderIds)
    }

    @Test
    fun several_too_large_files_are_counted() {
        assertEquals("3 files are too large to sync", Issue.TooLarge(3, listOf("tesis")).short(calmFacts()))
    }

    @Test
    fun a_folder_issue_touches_its_folders() {
        assertEquals(listOf("tesis"), Issue.Paused(listOf("tesis")).folderIds)
    }

    @Test
    fun an_app_wide_issue_touches_no_folder_in_particular() {
        assertNull(Issue.Offline(reason = null, since = null, waiting = 0).folderIds)
    }

    @Test
    fun one_paused_folder_is_named() {
        val facts = calmFacts(folders = listOf(folder("tesis", description = "Thesis")))
        assertEquals("Thesis paused", Issue.Paused(listOf("tesis")).short(facts))
    }

    @Test
    fun several_unavailable_folders_are_counted() {
        assertEquals("2 folders aren't syncing", Issue.FoldersUnavailable(listOf("tesis", "notes")).short(calmFacts()))
    }

    @Test
    fun no_folders_is_the_first_calm_state() {
        assertEquals(CalmState.NoFolders, calmState(calmFacts(folders = emptyList(), relayStatus = relay("offline"))))
    }

    @Test
    fun syncing_leaves_out_the_retrying_rows() {
        val facts = calmFacts(
            queue = queueOf(
                uploads = listOf(upload("tesis", "a", FileStatus.Uploading), upload("tesis", "b", FileStatus.ErrorUpload)),
                downloads = listOf(download("notes", "c")),
            ),
        )
        assertEquals(CalmState.Syncing(2), calmState(facts))
    }

    @Test
    fun syncing_leaves_out_the_too_large_rows() {
        val facts = calmFacts(
            queue = queueOf(uploads = listOf(upload("tesis", "a", FileStatus.Uploading), tooLargeUpload("tesis", "b"))),
        )
        assertEquals(CalmState.Syncing(1), calmState(facts))
    }

    @Test
    fun only_too_large_rows_leave_the_app_up_to_date() {
        val facts = calmFacts(queue = queueOf(uploads = listOf(tooLargeUpload("tesis", "a"))))
        assertEquals(CalmState.UpToDate, calmState(facts))
    }

    @Test
    fun an_unread_relay_is_disconnected() {
        assertEquals(CalmState.Disconnected, calmState(calmFacts(relayStatus = null)))
    }

    @Test
    fun the_home_dot_takes_the_top_issues_tone() {
        assertEquals(StatusTone.Error, homeDot(listOf(Issue.Failed(1, listOf("tesis"))), CalmState.UpToDate, "connected"))
    }

    @Test
    fun the_home_dot_turns_busy_while_files_move() {
        assertEquals(StatusTone.Busy, homeDot(emptyList(), CalmState.Syncing(3), "connected"))
    }

    @Test
    fun the_home_dot_is_off_when_up_to_date() {
        assertNull(homeDot(emptyList(), CalmState.UpToDate, "connected"))
    }

    @Test
    fun the_home_dot_turns_busy_while_connecting_with_no_folders() {
        assertEquals(StatusTone.Busy, homeDot(emptyList(), CalmState.NoFolders, "connecting"))
    }

    @Test
    fun the_notice_skips_a_folders_own_issue() {
        val issues = listOf(Issue.Failed(1, listOf("tesis")), Issue.Offline(reason = null, since = null, waiting = 1))
        assertEquals(IssueKind.Offline, noticeIssue(issues)?.kind)
    }

    @Test
    fun the_notice_is_off_with_only_folder_issues() {
        assertNull(noticeIssue(listOf(Issue.Paused(listOf("tesis")))))
    }

    @Test
    fun a_picked_issue_takes_the_card_while_it_lasts() {
        val issues = listOf(Issue.Failed(1, listOf("tesis")), Issue.Paused(listOf("notes")))
        assertEquals(IssueKind.Paused, focusedIssue(issues, IssueKind.Paused)?.kind)
    }

    @Test
    fun a_cleared_pick_falls_back_to_the_most_urgent() {
        val issues = listOf(Issue.Failed(1, listOf("tesis")))
        assertEquals(IssueKind.Failed, focusedIssue(issues, IssueKind.Paused)?.kind)
    }

    @Test
    fun an_error_issue_stops_syncing() {
        assertTrue(Issue.FoldersUnavailable(listOf("tesis")).isError)
    }

    @Test
    fun storage_almost_full_is_raised_on_a_paid_plan() {
        val facts = calmFacts().copy(plan = billing(planId = "pro", used = 912))
        assertEquals(listOf(Issue.StorageAlmostFull(91)), rankIssues(facts))
    }

    @Test
    fun storage_almost_full_is_raised_on_the_free_plan() {
        val facts = calmFacts().copy(plan = billing(used = 950))
        assertEquals(listOf(Issue.StorageAlmostFull(95)), rankIssues(facts))
    }

    @Test
    fun storage_almost_full_rounds_its_percent() {
        val facts = calmFacts().copy(plan = billing(used = 906))
        assertEquals(listOf(Issue.StorageAlmostFull(91)), rankIssues(facts))
    }

    @Test
    fun storage_almost_full_says_how_full_in_a_few_words() {
        assertEquals("Storage 92% full", Issue.StorageAlmostFull(92).short(calmFacts()))
    }

    @Test
    fun storage_almost_full_waits_for_the_plan() {
        assertEquals(emptyList<Issue>(), rankIssues(calmFacts()))
    }

    @Test
    fun storage_almost_full_is_not_raised_below_the_warning() {
        assertEquals(emptyList<Issue>(), rankIssues(calmFacts().copy(plan = billing(used = 899))))
    }

    @Test
    fun a_full_storage_says_it_instead_of_almost_full() {
        val facts = calmFacts(
            queue = queueOf(uploads = listOf(upload("tesis", "a", FileStatus.ErrorUpload, FailReason.StorageFull))),
        ).copy(plan = billing(used = 1000))
        assertEquals(listOf(Issue.StorageFull(1)), rankIssues(facts))
    }

    @Test
    fun storage_almost_full_ranks_after_paused_folders() {
        val facts = calmFacts(statuses = listOf(watch("tesis", "paused"), watch("notes", "watching")))
            .copy(plan = billing(used = 990))
        assertEquals(listOf(IssueKind.Paused, IssueKind.StorageAlmostFull), rankIssues(facts).map { it.kind })
    }

    @Test
    fun storage_almost_full_is_a_warning() {
        assertFalse(Issue.StorageAlmostFull(92).isError)
    }

    @Test
    fun storage_almost_full_shows_on_home_only() {
        assertNull(noticeIssue(listOf(Issue.StorageAlmostFull(92))))
    }
}
