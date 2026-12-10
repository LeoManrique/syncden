package app.syncden.ui.status

import app.syncden.contract.ConfigDamage
import app.syncden.contract.ConfigDamageReason
import app.syncden.contract.ContractCopy
import app.syncden.contract.FileStatus
import app.syncden.contract.RelayErrorInfo
import app.syncden.ui.components.AppIcon
import app.syncden.ui.plan.billing
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class StatusCardContentTest {
    @Test
    fun up_to_date_counts_the_folders() {
        val card = statusCard(null, calmFacts())
        assertEquals(ContractCopy.homeUpToDateTitle, card.title)
        assertEquals("Your 2 folders match your other devices.", card.body)
        assertEquals(StatusTone.Fine, card.tone)
    }

    @Test
    fun no_folders_hides_the_facts() {
        val card = statusCard(null, calmFacts(folders = emptyList()))
        assertEquals(ContractCopy.homeNothingYetTitle, card.title)
        assertFalse(card.showsFacts)
    }

    @Test
    fun syncing_says_the_queue_summary_and_shows_progress() {
        val facts = calmFacts(
            queue = queueOf(uploads = listOf(upload("tesis", "a", FileStatus.Uploading), upload("tesis", "b"))),
        )
        val card = statusCard(null, facts)
        assertEquals("Syncing 2 files", card.title)
        assertEquals("1 uploading · 1 pending", card.body)
        assertTrue(card.showsProgress)
    }

    @Test
    fun a_damaged_configuration_shows_its_path_and_no_action() {
        val damage = ConfigDamage(path = "/data/sync-folders.yaml", reason = ConfigDamageReason.Empty, detail = "empty")
        val card = statusCard(Issue.ConfigDamaged(damage), calmFacts())
        assertEquals("/data/sync-folders.yaml\nempty", card.detail)
        assertNull(card.action)
        assertFalse(card.showsFacts)
    }

    @Test
    fun an_expired_session_offers_signing_in_again() {
        val card = statusCard(Issue.Account(RelayErrorInfo("unauthorized", "expired", "")), calmFacts())
        assertEquals(IssueAction.SignInAgain, card.action)
    }

    @Test
    fun the_device_limit_offers_the_dashboard() {
        val card = statusCard(Issue.Account(RelayErrorInfo("device_limit_exceeded", "full", "")), calmFacts())
        assertEquals(IssueAction.ManageDevices, card.action)
    }

    @Test
    fun an_unknown_refusal_shows_the_cores_message() {
        val card = statusCard(Issue.Account(RelayErrorInfo("teapot", "I'm a teapot", "")), calmFacts())
        assertEquals(ContractCopy.relayErrorHeadlineOther, card.title)
        assertEquals("I'm a teapot", card.detail)
    }

    @Test
    fun an_unknown_refusal_offers_the_connection_details() {
        val card = statusCard(Issue.Account(RelayErrorInfo("teapot", "I'm a teapot", "")), calmFacts())
        assertEquals(IssueAction.ShowConnection, card.action)
    }

    @Test
    fun one_unavailable_folder_explains_why_and_shows_its_path() {
        val facts = calmFacts(statuses = listOf(watch("tesis", "error", "root missing"), watch("notes", "watching")))
        val card = statusCard(Issue.FoldersUnavailable(listOf("tesis")), facts)
        assertEquals(ContractCopy.watchExplainRootMissing, card.body)
        assertEquals("/storage/emulated/0/tesis", card.detail)
    }

    @Test
    fun one_unavailable_folder_offers_its_page() {
        val facts = calmFacts(statuses = listOf(watch("tesis", "error", "root missing"), watch("notes", "watching")))
        val card = statusCard(Issue.FoldersUnavailable(listOf("tesis")), facts)
        assertEquals(IssueAction.ShowFolder("tesis"), card.action)
    }

    @Test
    fun several_unavailable_folders_offer_no_one_page() {
        val facts = calmFacts(statuses = listOf(watch("tesis", "error"), watch("notes", "error")))
        val card = statusCard(Issue.FoldersUnavailable(listOf("tesis", "notes")), facts)
        assertEquals(null, card.action)
    }

    @Test
    fun offline_without_a_time_notes_only_what_waits() {
        val card = statusCard(Issue.Offline(reason = "network", since = "not a time", waiting = 3), calmFacts())
        assertEquals(listOf("3 changes waiting"), card.notes)
        assertEquals(AppIcon.Cloud, card.icon)
    }

    @Test
    fun a_relay_outage_reads_as_the_servers() {
        val card = statusCard(Issue.Offline(reason = "server", since = null, waiting = 0), calmFacts())
        assertEquals(ContractCopy.homeOfflineTitleServer, card.title)
        assertEquals(emptyList<String>(), card.notes)
    }

    @Test
    fun failed_files_in_some_folders_say_which() {
        val facts = calmFacts(folders = listOf(folder("tesis"), folder("notes"), folder("music")))
        val card = statusCard(Issue.Failed(count = 1, folders = listOf("tesis", "notes")), facts)
        assertEquals(listOf("Affects tesis and notes"), card.notes)
        assertEquals(IssueAction.ShowFiles(1), card.action)
    }

    @Test
    fun failed_files_in_every_folder_name_none() {
        val card = statusCard(Issue.Failed(count = 2, folders = listOf("tesis", "notes")), calmFacts())
        assertEquals(emptyList<String>(), card.notes)
    }

    @Test
    fun syncing_leaves_too_large_files_out_of_the_title() {
        val facts = calmFacts(
            queue = queueOf(uploads = listOf(upload("tesis", "a", FileStatus.Uploading), tooLargeUpload("tesis", "b"))),
        )
        val card = statusCard(null, facts)
        assertEquals("Syncing 1 file", card.title)
        assertEquals("1 uploading · 1 too large", card.body)
    }

    @Test
    fun storage_full_reads_as_an_error() {
        val card = statusCard(Issue.StorageFull(2), calmFacts())
        assertEquals(ContractCopy.homeStorageFullTitle, card.title)
        assertEquals(StatusTone.Error, card.tone)
    }

    @Test
    fun storage_full_offers_managing_the_plan() {
        assertEquals(IssueAction.ManagePlan, statusCard(Issue.StorageFull(2), calmFacts()).action)
    }

    @Test
    fun storage_almost_full_names_the_share_the_quota_and_the_plan() {
        val facts = calmFacts().copy(plan = billing(planId = "pro", used = 950, quota = 1024L * 1024 * 1024))
        val card = statusCard(Issue.StorageAlmostFull(92), facts)
        assertEquals(ContractCopy.homeStorageTitle, card.title)
        assertEquals("You've used 92% of 1 GB on the Pro plan. New changes stop syncing when it's full.", card.body)
        assertEquals(StatusTone.Warning, card.tone)
    }

    @Test
    fun storage_almost_full_offers_managing_the_plan() {
        val card = statusCard(Issue.StorageAlmostFull(92), calmFacts().copy(plan = billing(used = 950)))
        assertEquals(IssueAction.ManagePlan, card.action)
    }

    @Test
    fun managing_the_plan_reads_manage_plan() {
        assertEquals(ContractCopy.homeManagePlan, IssueAction.ManagePlan.label)
    }

    @Test
    fun too_large_files_name_an_upgrade_when_a_larger_plan_takes_them() {
        val facts = calmFacts(relayStatus = relay("connected").copy(upgrade_raises_max_file_size = true))
        val card = statusCard(Issue.TooLarge(count = 1, folders = listOf("tesis", "notes")), facts)
        assertEquals(ContractCopy.homeTooLargeBodyUpgrade, card.body)
    }

    @Test
    fun too_large_files_name_the_limit_when_known() {
        val facts = calmFacts(relayStatus = relay("connected", maxFileSize = 100L * 1024 * 1024))
        val card = statusCard(Issue.TooLarge(count = 1, folders = listOf("tesis", "notes")), facts)
        assertEquals("${ContractCopy.homeTooLargeBody} Your plan syncs files up to 100 MB.", card.body)
    }

    @Test
    fun too_large_files_leave_the_limit_out_while_unknown() {
        val card = statusCard(Issue.TooLarge(count = 1, folders = listOf("tesis", "notes")), calmFacts())
        assertEquals(ContractCopy.homeTooLargeBody, card.body)
    }

    @Test
    fun too_large_files_read_as_a_warning_titled_like_the_status_line() {
        val card = statusCard(Issue.TooLarge(count = 2, folders = listOf("tesis", "notes")), calmFacts())
        assertEquals("2 files are too large to sync", card.title)
        assertEquals(StatusTone.Warning, card.tone)
    }

    @Test
    fun too_large_files_offer_sync_details() {
        val card = statusCard(Issue.TooLarge(count = 2, folders = listOf("tesis", "notes")), calmFacts())
        assertEquals(IssueAction.ShowFiles(2), card.action)
    }

    @Test
    fun several_paused_folders_are_named_in_the_body_and_resumed_together() {
        val card = statusCard(Issue.Paused(listOf("tesis", "notes")), calmFacts())
        assertEquals("2 folders are paused", card.title)
        assertEquals("Changes in tesis and notes wait on this device until you resume them.", card.body)
        assertEquals(IssueAction.Resume(listOf("tesis", "notes")), card.action)
    }

    @Test
    fun one_file_to_show_reads_singular() {
        assertEquals(ContractCopy.homeShowFile, IssueAction.ShowFiles(1).label)
    }
}
