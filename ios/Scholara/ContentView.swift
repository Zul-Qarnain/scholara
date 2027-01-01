import SwiftUI
import UIKit

/// The shell, mobile v3 — identical to Android: top bar (☰ + logo +
/// Scholara + icon actions + overflow), bottom navigation
/// (Library / Search / centre ＋ / Queue / Settings), edge-swipe
/// drawer with scrim, empty library on first launch. Tablet widths
/// get a permanent drawer (≥600) and a details pane (≥840) from the
/// same components. Safe areas come from the system; the status-bar
/// region is tinted with the bar colour, never a black shade.
struct ContentView: View {
    @StateObject private var store = LibraryStore()

    private enum Screen {
        case library
        case details
        case settings
    }

    @State private var screen: Screen = .library
    @State private var scope: Scope = .all
    @State private var sort: SortMode = .newest
    @State private var query: String = ""
    @State private var searchActive = false
    @State private var selectedId: String? = nil
    @State private var showSidebar = false
    @State private var showAdd = false
    @State private var showImport = false
    @State private var showPalette = false
    @State private var addManuallyFirst = false
    @State private var settingsFocusBackup = false
    @State private var settingsFocusUpdates = false
    @State private var settingsThemeEditor = false
    @State private var deleteConfirmFirst = false
    @State private var selectAllFirst = false
    @State private var undoIds: [String] = []
    @State private var toast: String? = nil
    @State private var availableUpdate: ReleaseInfo? = nil

    // Honest "not wired yet" dialogs (Sync / updates / attach / feed).
    @State private var infoTitle = ""
    @State private var infoMessage = ""
    @State private var showInfo = false

    // Drawer "+" prompts.
    @State private var showAddCollection = false
    @State private var newCollectionName = ""
    @State private var showAddSavedSearch = false
    @State private var newSavedSearchName = ""

    init() {
        // CI screenshot routing is applied at init, not onAppear:
        // onAppear routing proved flaky in the simulator (the routed
        // screen sometimes never replaced the library). Normal
        // launches have no SCHOLARA_SCREEN and start on the library.
        switch DebugRouting.screen {
        case "drawer", "sidebar":
            _showSidebar = State(initialValue: true)
        case "settings":
            _screen = State(initialValue: .settings)
        case "backup":
            _settingsFocusBackup = State(initialValue: true)
            _screen = State(initialValue: .settings)
        case "settings-updates":
            _settingsFocusUpdates = State(initialValue: true)
            _screen = State(initialValue: .settings)
        case "theme-editor":
            _settingsThemeEditor = State(initialValue: true)
            _screen = State(initialValue: .settings)
        case "add":
            _showAdd = State(initialValue: true)
        case "import":
            _showImport = State(initialValue: true)
        case "palette":
            _showPalette = State(initialValue: true)
        case "search":
            _searchActive = State(initialValue: true)
        case "queue":
            _scope = State(initialValue: .readingQueue)
        case "trash":
            _scope = State(initialValue: .trash)
        case "select-all":
            _selectAllFirst = State(initialValue: true)
        default:
            break
        }
    }

    private var palette: Palette { store.palette }

    /// The window's real safe-area insets. GeometryReader under
    /// `.ignoresSafeArea()` reports zero insets, which put the top
    /// bar underneath the status bar / Dynamic Island (alpha.10
    /// simulator screenshots); the window always knows the truth.
    private var windowInsets: UIEdgeInsets {
        UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap { $0.windows }
            .first { $0.isKeyWindow }?.safeAreaInsets ?? .zero
    }

    var body: some View {
        GeometryReader { geometry in
            let width = geometry.size.width
            let permanentDrawer = width >= 600
            let widePanes = width >= 840

            ZStack(alignment: .top) {
                VStack(spacing: 0) {
                    // Safe areas painted the bar colour, top and
                    // bottom — never black, never a hardcoded height.
                    palette.barBg.frame(height: windowInsets.top)
                    TopBar(
                        palette: palette,
                        width: width,
                        onDrawer: {
                            if !permanentDrawer {
                                withAnimation(.easeInOut(duration: 0.2)) {
                                    showSidebar = true
                                }
                            }
                        },
                        onPalette: { showPalette = true },
                        onAdd: { addManuallyFirst = false; showAdd = true },
                        onImport: { showImport = true },
                        onSync: { showSyncInfo() },
                        onBackup: {
                            settingsFocusBackup = true
                            screen = .settings
                        },
                        onSettings: { screen = .settings },
                        onSearch: {
                            screen = .library
                            searchActive = true
                        }
                    )

                    if searchActive {
                        StyledTextField(
                            palette: palette,
                            placeholder: "Search all papers, authors, tags...",
                            text: $query, autoCapitalize: false,
                            onSubmit: { screen = .library }
                        )
                        .padding(.horizontal, 14)
                        .padding(.bottom, 10)
                        .background(palette.barBg)
                    }

                    Divider().background(palette.border)

                    HStack(spacing: 0) {
                        if permanentDrawer {
                            sidebar(showClose: false)
                                .frame(width: 240)
                            Divider().background(palette.border)
                        }

                        mainContent(widePanes: widePanes)
                            .frame(maxWidth: .infinity, maxHeight: .infinity)

                        if widePanes {
                            Divider().background(palette.border)
                            detailPane
                                .frame(width: 320)
                        }
                    }
                    .frame(maxHeight: .infinity)
                    .background(palette.appBg)

                    Divider().background(palette.border)
                    BottomNav(
                        palette: palette,
                        active: activeTab,
                        onLibrary: {
                            searchActive = false
                            query = ""
                            scope = .all
                            screen = .library
                        },
                        onSearch: {
                            screen = .library
                            searchActive = true
                        },
                        onAdd: { addManuallyFirst = false; showAdd = true },
                        onQueue: {
                            searchActive = false
                            scope = .readingQueue
                            screen = .library
                        },
                        onSettings: { screen = .settings }
                    )
                    palette.barBg.frame(height: windowInsets.bottom)
                }
                .frame(width: geometry.size.width, height: geometry.size.height, alignment: .top)
                .background(palette.barBg)

                // Edge-swipe affordance (left 24pt strip).
                if !permanentDrawer, !showSidebar {
                    HStack(spacing: 0) {
                        Color.clear
                            .frame(width: 24)
                            .contentShape(Rectangle())
                            .gesture(
                                DragGesture(minimumDistance: 24)
                                    .onEnded { value in
                                        if value.translation.width > 56,
                                           abs(value.translation.height)
                                               < value.translation.width {
                                            withAnimation(.easeInOut(duration: 0.2)) {
                                                showSidebar = true
                                            }
                                        }
                                    }
                            )
                        Spacer()
                    }
                }

                if showSidebar, !permanentDrawer {
                    HStack(spacing: 0) {
                        sidebar(showClose: true,
                                topInset: windowInsets.top,
                                bottomInset: windowInsets.bottom)
                            .frame(width: min(width * 0.85, 320))
                            .frame(maxHeight: .infinity)
                            .background(palette.panelBg)
                            .clipShape(UnevenRoundedRectangle(
                                topLeadingRadius: 0, bottomLeadingRadius: 0,
                                bottomTrailingRadius: 16,
                                topTrailingRadius: 16))
                            .shadow(color: Color.black.opacity(0.35),
                                    radius: 18, x: 6, y: 0)
                            .transition(.move(edge: .leading))
                            .gesture(
                                DragGesture(minimumDistance: 24)
                                    .onEnded { value in
                                        if value.translation.width < -56 {
                                            withAnimation(.easeInOut(duration: 0.2)) {
                                                showSidebar = false
                                            }
                                        }
                                    }
                            )
                        Color.black.opacity(0.55)
                            .onTapGesture {
                                withAnimation(.easeInOut(duration: 0.2)) {
                                    showSidebar = false
                                }
                            }
                    }
                    .ignoresSafeArea()
                }

                if showAdd {
                    dimmedOverlay(onDismiss: { showAdd = false }) {
                        AddView(
                            store: store,
                            prefill: "",
                            startManually: addManuallyFirst,
                            onClose: { showAdd = false },
                            onAdded: { id in
                                showAdd = false
                                scope = .all
                                query = ""
                                searchActive = false
                                selectedId = id
                                screen = .library
                            }
                        )
                    }
                }

                if showImport {
                    dimmedOverlay(onDismiss: { showImport = false }) {
                        ImportView(store: store, onClose: { showImport = false }) { added in
                            showImport = false
                            scope = .all
                            screen = .library
                            toast = "Imported \(added) \(added == 1 ? "paper" : "papers")."
                        }
                    }
                }

                if showPalette {
                    dimmedOverlay(onDismiss: { showPalette = false }) {
                        PaletteView(
                            store: store,
                            prefill: "",
                            onClose: { showPalette = false },
                            onOpenPaper: { id in
                                showPalette = false
                                selectedId = id
                                screen = .details
                            },
                            onCommand: { command in
                                showPalette = false
                                run(command)
                            }
                        )
                    }
                }

                if !undoIds.isEmpty {
                    UndoSnackbar(palette: palette, message: "Moved to Trash.") {
                        store.restore(ids: undoIds)
                        undoIds = []
                        toast = "Restored."
                    }
                    .padding(.bottom, 84)
                } else if let toast = toast {
                    Text(toast)
                        .font(.system(size: 14))
                        .foregroundColor(palette.text)
                        .padding(.horizontal, 16)
                        .frame(minHeight: 48)
                        .background(palette.cardActiveBg)
                        .cornerRadius(10)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10)
                                .stroke(palette.border, lineWidth: 1)
                        )
                        .padding(.horizontal, 14)
                        .padding(.bottom, 84)
                        .onTapGesture { self.toast = nil }
                }
            }
        }
        // The shell pads itself with geometry.safeAreaInsets (status
        // bar tinted barBg, gesture bar below the bottom nav).
        .ignoresSafeArea()
        .preferredColorScheme(palette.isDark ? .dark : .light)
        .onAppear {
            routeScreen()
            UpdateChecker.autoCheck { release in
                availableUpdate = release
            }
        }
        .alert("Update available", isPresented: Binding(
            get: { availableUpdate != nil },
            set: { if !$0 { availableUpdate = nil } })) {
            Button("Later", role: .cancel) { availableUpdate = nil }
            Button("View release") {
                if let release = availableUpdate,
                   let url = URL(string: release.htmlUrl.isEmpty
                        ? ScholaraVersion.releasesPage : release.htmlUrl) {
                    UIApplication.shared.open(url)
                }
                availableUpdate = nil
            }
        } message: {
            if let release = availableUpdate {
                Text("\(release.name.isEmpty ? "Scholara v" + release.version : release.name) is available (you have v\(ScholaraVersion.current)). Do you want to update? iOS cannot install it for you — View release opens the download page.")
            }
        }
        .alert(infoTitle, isPresented: $showInfo) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(infoMessage)
        }
        .alert("New collection", isPresented: $showAddCollection) {
            TextField("Collection name", text: $newCollectionName)
            Button("Cancel", role: .cancel) { newCollectionName = "" }
            Button("Add") {
                store.addCollection(named: newCollectionName)
                newCollectionName = ""
            }
        } message: {
            Text("Collections are stored on this device.")
        }
        .alert("Save search", isPresented: $showAddSavedSearch) {
            TextField("Search name", text: $newSavedSearchName)
            Button("Cancel", role: .cancel) { newSavedSearchName = "" }
            Button("Save") {
                let name = newSavedSearchName.trimmingCharacters(in: .whitespaces)
                let searchQuery = query.trimmingCharacters(in: .whitespaces)
                store.addSavedSearch(named: name,
                                     query: searchQuery.isEmpty ? name : searchQuery)
                newSavedSearchName = ""
            }
        } message: {
            Text("Saves the current search text so it can be reopened from the drawer.")
        }
    }

    private var activeTab: String {
        if screen == .settings { return "settings" }
        if searchActive { return "search" }
        if scope == .readingQueue { return "queue" }
        if scope == .all { return "library" }
        return ""
    }

    @ViewBuilder
    private func mainContent(widePanes: Bool) -> some View {
        switch screen {
        case .library:
            LibraryView(
                store: store,
                scope: $scope,
                sort: $sort,
                query: query,
                selectedId: selectedId,
                onSelectPaper: { id in
                    selectedId = id
                    if !widePanes {
                        screen = .details
                    }
                },
                onAdd: { addManuallyFirst = false; showAdd = true },
                onImport: { showImport = true },
                onSync: { showSyncInfo() },
                onTrashed: { ids in undoIds = ids },
                startSelectAll: selectAllFirst
            )
        case .details:
            DetailsView(
                store: store,
                paperId: selectedId ?? "",
                onBack: { screen = .library },
                onSelectPaper: { id in selectedId = id },
                onAttachPDF: { showAttachInfo() },
                onTrashed: { ids in undoIds = ids },
                startWithDeleteConfirm: deleteConfirmFirst
            )
            .id(selectedId ?? "none")
        case .settings:
            SettingsView(
                store: store,
                onBack: { screen = .library },
                startWithThemeEditor: settingsThemeEditor,
                focusBackup: settingsFocusBackup,
                focusUpdates: settingsFocusUpdates
            )
        }
    }

    private var detailPane: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                SectionLabel(palette: palette, title: "DETAILS")
                if let paper = store.paper(id: selectedId) {
                    Text(paper.title)
                        .font(.system(size: 18, weight: .bold))
                        .foregroundColor(palette.text)
                    Text(paper.metaLine)
                        .font(.system(size: 14))
                        .foregroundColor(palette.textMuted)
                    SectionLabel(palette: palette, title: "ABSTRACT")
                        .padding(.top, 8)
                    Text(paper.abstractText.isEmpty
                         ? "No abstract recorded." : paper.abstractText)
                        .font(.system(size: 14))
                        .foregroundColor(palette.textMuted)
                    BarButton(palette: palette, title: "Open details") {
                        screen = .details
                    }
                    .padding(.top, 8)
                } else {
                    Text("Select a paper to see its details here.")
                        .font(.system(size: 14))
                        .foregroundColor(palette.textMuted)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
        }
        .background(palette.panelBg)
    }

    private func sidebar(showClose: Bool, topInset: CGFloat = 0,
                         bottomInset: CGFloat = 0) -> some View {
        SidebarView(
            store: store,
            scope: $scope,
            showClose: showClose,
            topInset: topInset,
            bottomInset: bottomInset,
            onClose: {
                withAnimation(.easeInOut(duration: 0.2)) { showSidebar = false }
                screen = .library
            },
            onSync: {
                showSidebar = false
                showSyncInfo()
            },
            onAddFeed: {
                showSidebar = false
                showFeedInfo()
            },
            onAddCollection: { showAddCollection = true },
            onAddSavedSearch: { showAddSavedSearch = true },
            onSettings: {
                showSidebar = false
                screen = .settings
            }
        )
    }

    private func dimmedOverlay<Content: View>(
        onDismiss: @escaping () -> Void,
        @ViewBuilder content: () -> Content
    ) -> some View {
        ZStack {
            Color.black.opacity(0.55)
                .ignoresSafeArea()
                .onTapGesture { onDismiss() }
            content()
        }
    }

    /// CI screenshot routing (SCHOLARA_SCREEN); defaults to the empty
    /// library. Harmless in normal use.
    private func routeScreen() {
        switch DebugRouting.screen {
        case "drawer", "sidebar":
            showSidebar = true
        case "details":
            if let first = store.papers.first(where: { !$0.isTrashed }) {
                selectedId = first.id
                screen = .details
            }
        case "delete":
            if let first = store.papers.first(where: { !$0.isTrashed }) {
                selectedId = first.id
                deleteConfirmFirst = true
                screen = .details
            }
        case "add":
            showAdd = true
        case "import":
            showImport = true
        case "palette":
            showPalette = true
        case "settings":
            screen = .settings
        case "backup":
            settingsFocusBackup = true
            screen = .settings
        case "settings-updates":
            settingsFocusUpdates = true
            screen = .settings
        case "theme-editor":
            settingsThemeEditor = true
            screen = .settings
        case "search":
            searchActive = true
        case "queue":
            scope = .readingQueue
        case "trash":
            scope = .trash
        case "select-all":
            selectAllFirst = true
        case "doi":
            fetchDoiForScreenshot()
        default:
            break
        }
    }

    /// CI screenshot routing only: really fetch the Attention Is All
    /// You Need DOI through the same MetadataFetcher path the Add
    /// sheet uses, insert it (or open the existing copy), and show
    /// its details.
    private func fetchDoiForScreenshot() {
        let doi = "10.48550/arXiv.1706.03762"
        if let existing = store.findDuplicate(kind: .doi, value: doi) {
            selectedId = existing.id
            screen = .details
            return
        }
        MetadataFetcher.fetch(kind: .doi, value: doi) { result in
            if case .success(let paper) = result {
                let added = store.addFetched(paper)
                selectedId = added.id
                screen = .details
            }
        }
    }

    private func run(_ command: PaletteCommand) {
        switch command {
        case .addByIdentifier:
            addManuallyFirst = false
            showAdd = true
        case .addManually:
            addManuallyFirst = true
            showAdd = true
        case .importLibrary:
            showImport = true
        case .backup:
            settingsFocusBackup = true
            screen = .settings
        case .syncNow:
            showSyncInfo()
        case .settings:
            screen = .settings
        case .newCustomTheme:
            settingsThemeEditor = true
            screen = .settings
        case .theme(let id):
            store.selectedTheme = id
        }
    }

    // MARK: Honest dialogs
    //
    // Sync, feeds and PDF attachments need the desktop core that
    // iOS does not have yet. These say so plainly instead of
    // pretending to work. (Metadata fetch and update checks are
    // real now — see Network.swift.)

    private func presentInfo(_ title: String, _ message: String) {
        infoTitle = title
        infoMessage = message
        showInfo = true
    }

    private func showSyncInfo() {
        presentInfo(
            "Sync",
            "Desktop Scholara syncs a group library through a shared operation log over file, folder, Git, WebDAV or S3 transports — no account, the group is the shared location.\n\nThis phone build cannot join a group or sync yet: your library lives on this device (use Backup to move it), and nothing here pretends otherwise. Open Sync on desktop to set a group up."
        )
    }

    private func showAttachInfo() {
        presentInfo(
            "Attachments aren't wired on iOS yet",
            "Storing PDFs with a paper needs Scholara's Rust core and library folder, which the iOS app doesn't link yet. No file was attached."
        )
    }

    private func showFeedInfo() {
        presentInfo(
            "Feeds aren't wired on iOS yet",
            "Subscribing to a feed needs the desktop core and network access, which this phone build does not bundle yet."
        )
    }

}
