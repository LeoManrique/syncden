package app.syncden.ui.shell

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.union
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.NavBackStack
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberDecoratedNavEntries
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import androidx.navigation3.ui.NavDisplay
import app.syncden.contract.ContractCopy
import app.syncden.contract.SyncStats
import app.syncden.ui.AccountScreen
import app.syncden.ui.AccountState
import app.syncden.ui.ActionProgress
import app.syncden.ui.ActivityScreen
import app.syncden.ui.AlsoItem
import app.syncden.ui.DashboardPage
import app.syncden.ui.FolderActions
import app.syncden.ui.FolderListViewModel
import app.syncden.ui.FolderNameViewModel
import app.syncden.ui.FolderOptionsScreen
import app.syncden.ui.FolderPauseViewModel
import app.syncden.ui.FolderScreen
import app.syncden.ui.HomeScreen
import app.syncden.ui.HomeState
import app.syncden.ui.FolderRules
import app.syncden.ui.IgnoreListWords
import app.syncden.ui.IgnorePatternsScreen
import app.syncden.ui.IgnorePatternsViewModel
import app.syncden.ui.PauseState
import app.syncden.ui.PhoneCopy
import app.syncden.ui.QueueViewModel
import app.syncden.ui.RelayViewModel
import app.syncden.ui.SummaryViewModel
import app.syncden.ui.SyncDetailsScreen
import app.syncden.ui.addfolder.AddFolderFormScreen
import app.syncden.ui.addfolder.AddSource
import app.syncden.ui.addfolder.FolderAddViewModel
import app.syncden.ui.addfolder.JoinedRulesViewModel
import app.syncden.ui.addfolder.AddFolderScreen
import app.syncden.ui.addfolder.FolderPickerScreen
import app.syncden.ui.changes.ChangeFeedViewModel
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.BannerKind
import app.syncden.ui.dashboardUrl
import app.syncden.ui.devices.DevicesScreen
import app.syncden.ui.devices.DevicesViewModel
import app.syncden.ui.devices.WatchDevices
import app.syncden.ui.devices.deviceName
import app.syncden.ui.fileCount
import app.syncden.ui.files.FileRef
import app.syncden.ui.files.FilesScreen
import app.syncden.ui.files.FilesViewModel
import app.syncden.ui.folderCount
import app.syncden.ui.formatSize
import app.syncden.ui.globalPatternsNote
import app.syncden.ui.openInBrowser
import app.syncden.ui.plan.PlanViewModel
import app.syncden.ui.plan.WatchPlan
import app.syncden.ui.rules
import app.syncden.ui.settings.SettingsScreen
import app.syncden.ui.status.Issue
import app.syncden.ui.status.IssueAction
import app.syncden.ui.status.IssueKind
import app.syncden.ui.status.SyncFacts
import app.syncden.ui.status.calmState
import app.syncden.ui.status.focusedIssue
import app.syncden.ui.status.folderIds
import app.syncden.ui.status.homeDot
import app.syncden.ui.status.isError
import app.syncden.ui.status.noticeIssue
import app.syncden.ui.status.rankIssues
import app.syncden.ui.status.short
import app.syncden.ui.status.statusCard
import app.syncden.ui.summaryTotals
import app.syncden.ui.theme.LocalTokens
import kotlinx.serialization.Serializable

// The pages, as back-stack keys. They are saved with the back stacks, so each
// is @Serializable, and a data object or class so its saved state and
// ViewModel are found again after the process is recreated.

/** The status and the folder list: the Home tab's root. */
@Serializable
data object HomeRoot : NavKey

/** Every file the folders sync: the Files tab's root. */
@Serializable
data object FilesRoot : NavKey

/** The file changes, local and remote: the Activity tab's root. */
@Serializable
data object ActivityRoot : NavKey

/** Who is signed in, Settings and Sign Out: the Account tab's root. */
@Serializable
data object AccountRoot : NavKey

/** Join one of the account's folders, or start a new one. */
@Serializable
data object AddFolder : NavKey

/** Choose where a folder lives: [folderId] when joining one, `null` for a new one. */
@Serializable
data class PickFolder(val folderId: String?) : NavKey

/** Add the folder picked at [path]: [folderId]'s when joining one, `null` for a new one. */
@Serializable
data class AddFolderForm(val folderId: String?, val path: String) : NavKey

/** The transfers retrying, moving or waiting. */
@Serializable
data object SyncDetails : NavKey

/** Background sync, the patterns every folder ignores, the connection and the version. */
@Serializable
data object Settings : NavKey

/** Every device on the account, under Account. */
@Serializable
data object DeviceList : NavKey

/** One folder's state and latest changes. */
@Serializable
data class FolderPage(val folderId: String) : NavKey

/** One folder's name, devices, ignore patterns entry and removal. */
@Serializable
data class FolderOptions(val folderId: String) : NavKey

/** [folderId]'s own ignore patterns, or every folder's with `null`. */
@Serializable
data class IgnorePatterns(val folderId: String?) : NavKey

/** The folder a page belongs to, for the pages that go with their folder. */
private val NavKey.folderId: String?
    get() =
        when (this) {
            is FolderPage -> folderId
            is FolderOptions -> folderId
            is IgnorePatterns -> folderId
            else -> null
        }

/** The bottom tabs, each with its own back stack. */
enum class Tab(val root: NavKey, val title: String, val icon: AppIcon) {
    Home(HomeRoot, ContractCopy.shellPageHome, AppIcon.Home),
    Files(FilesRoot, ContractCopy.shellPageFiles, AppIcon.File),
    Activity(ActivityRoot, ContractCopy.shellPageActivity, AppIcon.Activity),
    Account(AccountRoot, ContractCopy.shellPageAccount, AppIcon.Account),
}

/**
 * The signed-in app: the current tab's pages over the tab bar, each tab with
 * its own back stack. State several pages read is held once here and judged
 * into the issues that Home's card, the tab dot and the notice strip show.
 */
@Composable
fun SyncdenShell(account: AccountState.SignedIn, onSignOut: () -> Unit) {
    val relayModel: RelayViewModel = viewModel(factory = RelayViewModel.Factory)
    val folderModel: FolderListViewModel = viewModel(factory = FolderListViewModel.Factory)
    val queueModel: QueueViewModel = viewModel(factory = QueueViewModel.Factory)
    val summaryModel: SummaryViewModel = viewModel(factory = SummaryViewModel.Factory)
    val pauseModel: FolderPauseViewModel = viewModel(factory = FolderPauseViewModel.Factory)
    val devicesModel: DevicesViewModel = viewModel(factory = DevicesViewModel.Factory)
    val addModel: FolderAddViewModel = viewModel(factory = FolderAddViewModel.Factory)
    val planModel: PlanViewModel = viewModel(factory = PlanViewModel.Factory)

    val relay by relayModel.state.collectAsStateWithLifecycle()
    val relayUnread by relayModel.unreadReason.collectAsStateWithLifecycle()
    val folderList by folderModel.state.collectAsStateWithLifecycle()
    val queue by queueModel.state.collectAsStateWithLifecycle()
    val summaries by summaryModel.state.collectAsStateWithLifecycle()
    val pause by pauseModel.state.collectAsStateWithLifecycle()
    val devices by devicesModel.state.collectAsStateWithLifecycle()
    val folderAdd by addModel.state.collectAsStateWithLifecycle()
    val plan by planModel.state.collectAsStateWithLifecycle()

    // The plan is read while the app is in front, for the Account tab's card
    // and for Home's storage warning.
    WatchPlan(planModel)

    val facts = remember(folderList, relay, queue.lists, plan.me) {
        SyncFacts(folderList.folders, folderList.damage, folderList.statuses, relay, queue.lists, plan.me)
    }
    val issues = remember(facts) { rankIssues(facts) }
    val ready = folderList.loaded && relay != null

    val folderIds = folderList.folders.map { it.id }
    val pausedIds = facts.folderIdsWatching("paused").toSet()
    LaunchedEffect(folderIds) { summaryModel.follow(folderIds) }
    LaunchedEffect(folderIds, pausedIds) { pauseModel.follow(folderIds, pausedIds) }

    // Signing out ends what belonged to the account: a remove dialog left
    // open does not come back with a later sign-in, nor do its devices, its
    // plan or what its last add left. A rotation keeps them.
    val activity = LocalActivity.current
    DisposableEffect(folderModel, devicesModel, addModel, planModel) {
        onDispose {
            if (activity?.isChangingConfigurations != true) {
                folderModel.cancelRemove()
                devicesModel.forget()
                addModel.forget()
                planModel.forget()
            }
        }
    }

    // The issue picked from the card's "Also" line or the notice strip; the
    // pick is dropped once that issue clears.
    var picked by rememberSaveable { mutableStateOf<IssueKind?>(null) }
    LaunchedEffect(ready, issues, picked) {
        if (ready && picked != null && issues.none { it.kind == picked }) picked = null
    }
    val focused = focusedIssue(issues, picked)

    var current by rememberSaveable { mutableStateOf(Tab.Home) }
    // Keyed by tab, so each tab's remembered state has its own identity.
    val stacks = Tab.entries.associateWith { tab -> key(tab) { rememberNavBackStack(tab.root) } }

    // The folder Activity shows, `null` for every folder; a folder's page
    // opens Activity on its own.
    var activityFilter by rememberSaveable { mutableStateOf<String?>(null) }

    // The file whose details the Files tab shows; Show in Files and Show
    // file open the tab on one.
    var filesPick by rememberSaveable(stateSaver = FileRef.Saver) { mutableStateOf<FileRef?>(null) }

    // A folder just added, whose page opens in place of the add flow once
    // the configuration lists it.
    var openingId by rememberSaveable { mutableStateOf<String?>(null) }

    // A folder no longer configured takes its pages, and everything pushed
    // over them, off every stack; Activity's filter falls back to every
    // folder, and a file of it picked on the Files tab is dropped.
    LaunchedEffect(folderList.loaded, folderIds) {
        if (!folderList.loaded) return@LaunchedEffect
        for (stack in stacks.values) {
            val gone = stack.indexOfFirst { page -> page.folderId?.let { it !in folderIds } ?: false }
            if (gone > 0) while (stack.size > gone) stack.removeAt(stack.lastIndex)
        }
        if (activityFilter != null && activityFilter !in folderIds) activityFilter = null
        if (filesPick?.let { it.folderId !in folderIds } == true) filesPick = null
    }

    // A finished add opens its folder's page only while its form is still on Home's stack.
    LaunchedEffect(folderAdd) {
        val add = folderAdd ?: return@LaunchedEffect
        val added = add.added ?: return@LaunchedEffect
        val formShown = stacks.getValue(Tab.Home).any { it is AddFolderForm && AddSource(it.folderId, it.path) == add.source }
        if (formShown) openingId = added.id
        addModel.handedOff()
    }

    // Home's stack becomes the folder's page once the configuration lists
    // it, on whichever tab is shown.
    LaunchedEffect(openingId, folderIds) {
        val id = openingId ?: return@LaunchedEffect
        if (id !in folderIds) return@LaunchedEffect
        val home = stacks.getValue(Tab.Home)
        home.popToRoot()
        home.add(FolderPage(id))
        openingId = null
    }

    /**
     * Push [key] on [tab]'s stack: not again over itself (a double tap), and
     * not for a folder the configuration no longer lists.
     */
    fun pushOn(tab: Tab, key: NavKey) {
        val stack = stacks.getValue(tab)
        if (stack.lastOrNull() == key) return
        if (key.folderId?.let { it !in folderIds } == true) return
        stack.add(key)
    }

    fun push(key: NavKey) {
        pushOn(current, key)
    }

    fun pop() {
        val stack = stacks.getValue(current)
        if (stack.size > 1) stack.removeAt(stack.lastIndex) else current = Tab.Home
    }

    // A picked issue does not outlive the visit: a tab tapped drops it.
    fun select(tab: Tab) {
        picked = null
        if (tab == current) stacks.getValue(tab).popToRoot() else current = tab
    }

    /**
     * The title a page goes by in the back link of the page above it: a
     * tab's root by the tab's name, a folder's page by the folder's.
     */
    fun titleOf(page: NavKey): String =
        when (page) {
            HomeRoot -> ContractCopy.shellPageHome
            FilesRoot -> ContractCopy.shellPageFiles
            ActivityRoot -> ContractCopy.shellPageActivity
            AccountRoot -> ContractCopy.shellPageAccount
            AddFolder, is AddFolderForm -> ContractCopy.addFolderTitle
            is PickFolder -> PhoneCopy.CHOOSE_FOLDER
            SyncDetails -> ContractCopy.shellPageSyncDetails
            Settings -> ContractCopy.shellPageSettings
            DeviceList -> ContractCopy.accountDevices
            is FolderPage -> facts.nameOf(page.folderId)
            is FolderOptions -> ContractCopy.folderPageTabOptions
            is IgnorePatterns -> if (page.folderId == null) ContractCopy.settingsIgnoreTitle else ContractCopy.folderPageIgnoreTitle
            else -> ""
        }

    /** [page]'s back link: to the page under it on its stack, the current tab's first. */
    fun backOf(page: NavKey): Back {
        val stack = stacks.getValue(current).takeIf { page in it } ?: stacks.values.firstOrNull { page in it }
        val under = stack?.getOrNull(stack.lastIndexOf(page) - 1)
        return Back(under?.let(::titleOf).orEmpty(), ::pop)
    }

    /** Activity, showing [folderId]'s changes. */
    fun showActivity(folderId: String) {
        activityFilter = folderId
        current = Tab.Activity
        stacks.getValue(Tab.Activity).popToRoot()
    }

    /** The Files tab, showing [file]'s details. */
    fun showFile(file: FileRef) {
        filesPick = file
        current = Tab.Files
        stacks.getValue(Tab.Files).popToRoot()
    }

    /** Home's card, showing [issue]. */
    fun showOnHome(issue: Issue) {
        picked = issue.kind
        current = Tab.Home
        stacks.getValue(Tab.Home).popToRoot()
    }

    val context = LocalContext.current

    fun perform(action: IssueAction) {
        when (action) {
            IssueAction.SignInAgain -> onSignOut()
            IssueAction.ManageDevices -> context.openInBrowser(dashboardUrl(relay?.relay_url.orEmpty(), DashboardPage.Devices))
            IssueAction.ManagePlan -> context.openInBrowser(dashboardUrl(relay?.relay_url.orEmpty(), DashboardPage.Plan))
            is IssueAction.ShowFiles -> pushOn(Tab.Home, SyncDetails)
            is IssueAction.Resume -> pauseModel.setPaused(action.ids, paused = false)
            is IssueAction.ShowFolder -> pushOn(Tab.Home, FolderPage(action.id))
            IssueAction.ShowConnection -> pushOn(Tab.Home, Settings)
        }
    }

    val card = statusCard(focused, facts)
    val home = HomeState(
        ready = ready,
        loadError = folderList.error.takeUnless { folderList.loaded } ?: relayUnread,
        facts = facts,
        card = card,
        factsLine = factsLine(facts, summaries),
        also = issues.filter { it != focused }.map { AlsoItem(it.kind, it.short(facts)) },
        progress = actionProgress(card.action, account, pause),
        fadedExcept = focused?.folderIds,
        summaries = summaries,
    )
    val noticed = noticeIssue(issues)
    val notice = remember(noticed, facts) {
        noticed?.let { issue ->
            val words = statusCard(issue, facts)
            Notice(
                kind = if (issue.isError) BannerKind.Error else BannerKind.Warning,
                icon = words.icon,
                message = words.title,
                onShow = { showOnHome(issue) },
            )
        }
    }

    // A page's entry is built once and kept while it is on its stack, so
    // what it shows is read through these, never captured.
    val currentAccount by rememberUpdatedState(account)
    val currentHome by rememberUpdatedState(home)
    val currentQueue by rememberUpdatedState(queue)
    val currentFacts by rememberUpdatedState(facts)
    val currentFolderList by rememberUpdatedState(folderList)
    val currentSummaries by rememberUpdatedState(summaries)
    val currentPause by rememberUpdatedState(pause)
    val currentDevices by rememberUpdatedState(devices)
    val currentPlan by rememberUpdatedState(plan)
    val currentActivityFilter by rememberUpdatedState(activityFilter)
    val currentFilesPick by rememberUpdatedState(filesPick)
    val currentRelay by rememberUpdatedState(relay)
    val currentFolderAdd by rememberUpdatedState(folderAdd)
    val relayUrl by rememberUpdatedState(relay?.relay_url.orEmpty())

    val provider = entryProvider {
        entry<HomeRoot> {
            // Home shows the issues itself, in its card.
            CompositionLocalProvider(LocalNotice provides null) {
                HomeScreen(
                    state = currentHome,
                    onAction = ::perform,
                    onPick = { picked = it },
                    onDetails = { pushOn(Tab.Home, SyncDetails) },
                    onOpenFolder = { push(FolderPage(it)) },
                    onAddFolder = { push(AddFolder) },
                )
            }
        }
        entry<FilesRoot> {
            // The delete's question counts the folder's devices.
            WatchDevices(devicesModel)
            FilesScreen(
                model = viewModel(factory = FilesViewModel.Factory),
                folders = currentFolderList.folders,
                foldersLoaded = currentFolderList.loaded,
                devices = currentDevices,
                maxFileSize = currentRelay?.max_file_size,
                pick = currentFilesPick,
                onPick = { filesPick = it },
                // An accepted delete closes the sheet only while it still shows that file.
                onDeleted = { ref -> if (filesPick == ref) filesPick = null },
                onShowFolder = { push(FolderPage(it)) },
            )
        }
        entry<ActivityRoot> {
            WatchDevices(devicesModel)
            ActivityScreen(
                model = viewModel(factory = ChangeFeedViewModel.factory(currentActivityFilter)),
                filter = currentActivityFilter,
                onFilter = { activityFilter = it },
                folders = currentFolderList.folders,
                devices = currentDevices,
                onShowFile = ::showFile,
            )
        }
        entry<AccountRoot> {
            WatchDevices(devicesModel)
            AccountScreen(
                currentAccount,
                plan = currentPlan,
                devices = currentDevices,
                onSignOut = onSignOut,
                onManagePlan = { context.openInBrowser(dashboardUrl(relayUrl, DashboardPage.Plan)) },
                onDevices = { push(DeviceList) },
                onSettings = { push(Settings) },
            )
        }
        entry<DeviceList> { key ->
            WatchDevices(devicesModel)
            DevicesScreen(backOf(key), currentDevices, relayUrl, nameOf = currentFacts::nameOf)
        }
        entry<FolderPage> { key ->
            WatchDevices(devicesModel)
            val id = key.folderId
            FolderScreen(
                back = backOf(key),
                folder = currentFolderList.folders.firstOrNull { it.id == id },
                facts = currentFacts,
                summary = currentSummaries[id],
                pause = currentPause,
                devices = currentDevices,
                changes = viewModel(factory = ChangeFeedViewModel.factory(id)),
                actions = FolderActions(
                    setPaused = { paused -> pauseModel.setPaused(listOf(id), paused) },
                    onOptions = { push(FolderOptions(id)) },
                    onSeeAll = { showActivity(id) },
                    onSyncDetails = { push(SyncDetails) },
                    onShowFile = ::showFile,
                ),
            )
        }
        entry<FolderOptions> { key ->
            WatchDevices(devicesModel)
            FolderOptionsScreen(
                back = backOf(key),
                folder = currentFolderList.folders.firstOrNull { it.id == key.folderId },
                devices = currentDevices,
                names = viewModel(factory = FolderNameViewModel.factory(key.folderId)),
                folders = folderModel,
                onIgnorePatterns = { push(IgnorePatterns(key.folderId)) },
            )
        }
        entry<IgnorePatterns> { key ->
            val list = currentFolderList
            val folderId = key.folderId
            val words = if (folderId == null) {
                IgnoreListWords(
                    title = ContractCopy.settingsIgnoreTitle,
                    subtitle = ContractCopy.settingsIgnoreSubtitle,
                    note = ContractCopy.settingsIgnoreFolderNote,
                )
            } else {
                IgnoreListWords(
                    title = ContractCopy.folderPageIgnoreTitle,
                    subtitle = ContractCopy.folderPageIgnoreSubtitle,
                    onlyTitle = ContractCopy.folderPageOnlyTitle,
                    onlySubtitle = ContractCopy.folderPageOnlySubtitle,
                    note = globalPatternsNote(list.globalIgnore.size),
                    noteLink = ContractCopy.folderPageEdit,
                    onNoteLink = { push(IgnorePatterns(folderId = null)) },
                )
            }
            IgnorePatternsScreen(
                back = backOf(key),
                rules = if (folderId == null) {
                    FolderRules(ignore = list.globalIgnore)
                } else {
                    list.folders.firstOrNull { it.id == folderId }?.rules ?: FolderRules()
                },
                chooseMode = folderId != null,
                words = words,
                model = viewModel(factory = IgnorePatternsViewModel.factory(folderId)),
            )
        }
        entry<SyncDetails> { key ->
            SyncDetailsScreen(back = backOf(key), queue = currentQueue, facts = currentFacts, onShowFile = ::showFile)
        }
        entry<Settings> { key ->
            SettingsScreen(
                back = backOf(key),
                relay = currentRelay,
                deviceName = currentDevices.thisDevice?.let(::deviceName),
                globalPatterns = currentFolderList.globalIgnore.size,
                onIgnorePatterns = { push(IgnorePatterns(folderId = null)) },
            )
        }
        entry<AddFolder> { key ->
            WatchDevices(devicesModel)
            AddFolderScreen(
                back = backOf(key),
                devices = currentDevices,
                localIds = currentFolderList.folders.mapTo(HashSet()) { it.id },
                onJoin = { folderId -> push(PickFolder(folderId)) },
                onNewFolder = { push(PickFolder(folderId = null)) },
            )
        }
        entry<PickFolder> { key ->
            FolderPickerScreen(
                folderId = key.folderId,
                back = backOf(key),
                onUse = { path -> push(AddFolderForm(key.folderId, path)) },
            )
        }
        entry<AddFolderForm> { key ->
            val source = AddSource(key.folderId, key.path)
            val stored = key.folderId?.let { folderId ->
                val joined: JoinedRulesViewModel = viewModel(factory = JoinedRulesViewModel.factory(folderId))
                joined.state.collectAsStateWithLifecycle().value
            }
            AddFolderFormScreen(
                back = backOf(key),
                source = source,
                stored = stored,
                add = currentFolderAdd,
                onSubmit = { id, name, rules ->
                    addModel.submit(source, id, name, rules, localIds = currentFolderList.folders.mapTo(HashSet()) { it.id })
                },
            )
        }
    }

    // Each tab's entries are decorated on their own, so a tab that is not
    // shown keeps its pages' state and ViewModels.
    val entries = Tab.entries.associateWith { tab ->
        key(tab) {
            rememberDecoratedNavEntries(
                backStack = stacks.getValue(tab),
                // The saveable-state decorator goes first: the ViewModel one needs it.
                entryDecorators = listOf(
                    rememberSaveableStateHolderNavEntryDecorator(),
                    rememberViewModelStoreNavEntryDecorator(),
                ),
                entryProvider = provider,
            )
        }
    }
    // Home stays under every other tab, so back from a tab's root lands on it.
    val shown = entries.getValue(Tab.Home) + if (current == Tab.Home) emptyList() else entries.getValue(current)

    Column(Modifier.fillMaxSize().background(LocalTokens.current.bgPrimary)) {
        // The tab bar pads the navigation bar's bottom, and covers that much
        // of an open keyboard; a side bar in landscape is still the pages' to
        // pad. A union, so the bar's height before it is measured costs nothing.
        var tabBarHeight by remember { mutableIntStateOf(0) }
        val tabBarInsets = WindowInsets.navigationBars.only(WindowInsetsSides.Bottom)
            .union(WindowInsets(bottom = tabBarHeight))
        Box(Modifier.weight(1f).fillMaxWidth().consumeWindowInsets(tabBarInsets)) {
            CompositionLocalProvider(LocalNotice provides notice) {
                NavDisplay(entries = shown, onBack = ::pop)
            }
        }
        TabBar(
            current,
            homeDot = homeDot(issues, calmState(facts), relay?.status),
            onSelect = ::select,
            modifier = Modifier.onSizeChanged { tabBarHeight = it.height },
        )
    }
}

/** "4 folders · 319 files · 283.5 MB": the folders, and their files and bytes once each has its summary. */
private fun factsLine(facts: SyncFacts, summaries: Map<String, SyncStats>): String {
    val parts = mutableListOf(folderCount(facts.folders.size))
    summaryTotals(facts.folders.map { it.id }, summaries)?.let { totals ->
        parts += fileCount(totals.files)
        parts += formatSize(totals.size)
    }
    return parts.joinToString(" · ")
}

/**
 * How the card's [action] is going: a sign-out's progress and failure, or
 * each folder's resume; the actions that only move or open something have
 * none.
 */
private fun actionProgress(action: IssueAction?, account: AccountState.SignedIn, pause: PauseState): ActionProgress =
    when (action) {
        IssueAction.SignInAgain -> ActionProgress(account.signOut.inFlight, listOfNotNull(account.signOut.error))
        is IssueAction.Resume -> ActionProgress(
            busy = action.ids.any { it in pause.busy },
            errors = action.ids.mapNotNull { pause.errors[it]?.message },
        )
        IssueAction.ManageDevices, IssueAction.ManagePlan, is IssueAction.ShowFiles, is IssueAction.ShowFolder,
        IssueAction.ShowConnection, null,
        -> ActionProgress()
    }

/** Back to the stack's root. A stack is never emptied: [NavDisplay] requires an entry. */
private fun NavBackStack<NavKey>.popToRoot() {
    while (size > 1) removeAt(lastIndex)
}
