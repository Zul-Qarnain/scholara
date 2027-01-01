import SwiftUI
import UIKit

/// The shell, mobile v3 — identical to Android: top bar (☰ + logo +
/// Scholara + icon actions + overflow), bottom navigation
/// (Library / Search / centre ＋ / Queue / Settings), edge-swipe
/// drawer with scrim, empty library on first launch. Tablet widths
/// get a permanent drawer (≥600 wide and tall enough) and a details
/// pane (≥840, beside the Library only) from the same components.
///
/// Safe areas: the shell ignores the container safe area and pads
/// itself with the key window's real insets on all four sides
/// (landscape cutout included), observed on rotation/scene/size
/// changes. The keyboard safe area is *not* ignored, so dialogs and
/// fields stay above the keyboard.
struct ContentView: View {
    @StateObject private var store: LibraryStore

    private enum Screen {
        case library
        case details
        case settings
    }

    private struct UndoItem: Identifiable {
        let id = UUID()
        let ids: [String]
        let message: String
    }

    private enum ShellAlert: Equatable {
        case update
        case info
        case addCollection
        case addSavedSearch
        case renameCollection(String)
        case deleteCollection(String)
        case renameSavedSearch(SavedSearch)
        case deleteSavedSearch(SavedSearch)
    }

    @State private var screen: Screen = .library
    @State private var scope: Scope = .all
    @State private var sort: SortMode = .newest
    @State private var query: String = ""
    @State private var searchActive = false
    @State private var selectedId: String? = nil
    /// Details navigation stack: Back from a related paper returns
    /// to the previous paper, not the library.
    @State private var detailsStack: [String] = []
    @State private var showSidebar = false
    @State private var showAdd = false
    @State private var showImport = false
    @State private var showPalette = false
    @State private var addManuallyFirst = false
    /// One-shot requests, consumed by the receiving screen.
    @State private var settingsRequest: SettingsRequest? = nil
    @State private var deleteConfirmFirst = false
    @State private var selectAllFirst = false
    @State private var doiRoutePending = false
    @State private var undoQueue: [UndoItem] = []
    @State private var toast: String? = nil
    @State private var toastGeneration = 0
    @State private var librarySelecting = false
    @State private var insets: UIEdgeInsets = .zero
    @State private var availableUpdate: ReleaseInfo? = nil
    @Environment(\.scenePhase) private var scenePhase

    // Single alert state (queued, never stacked presentations).
    @State private var activeAlert: ShellAlert? = nil
    @State private var pendingAlerts: [ShellAlert] = []
    @State private var infoTitle = ""
    @State private var infoMessage = ""
    @State private var newCollectionName = ""
    @State private var newSavedSearchName = ""
    @State private var renameText = ""
    @State private var renameQueryText = ""

    init() {
        let store = LibraryStore()
        _store = StateObject(wrappedValue: store)
        #if DEBUG
        // CI screenshot routing is applied at init, not onAppear:
        // onAppear routing proved flaky in the simulator (details /
        // delete shots came back as the library). Debug builds only;
        // normal launches have no SCHOLARA_SCREEN.
        switch DebugRouting.screen {
        case "drawer", "sidebar":
            _showSidebar = State(initialValue: true)
        case "settings":
            _screen = State(initialValue: .settings)
        case "backup":
            _settingsRequest = State(initialValue: .backup)
            _screen = State(initialValue: .settings)
        case "settings-updates":
            _settingsRequest = State(initialValue: .updates)
            _screen = State(initialValue: .settings)
        case "theme-editor":
            _settingsRequest = State(initialValue: .newTheme)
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
        case "details", "delete":
            if let first = store.papers.first(where: { !$0.isTrashed }) {
                _selectedId = State(initialValue: first.id)
                _detailsStack = State(initialValue: [first.id])
                _screen = State(initialValue: .details)
                if DebugRouting.screen == "delete" {
                    _deleteConfirmFirst = State(initialValue: true)
                }
            }
        case "doi":
            if let existing = store.findDuplicate(
                kind: .doi, value: "10.48550/arXiv.1706.03762") {
                _selectedId = State(initialValue: existing.id)
                _detailsStack = State(initialValue: [existing.id])
                _screen = State(initialValue: .details)
            } else {
                _doiRoutePending = State(initialValue: true)
            }
        default:
            break
        }
        #endif
    }

    private var palette: Palette { store.palette }
    private var overlayOpen: Bool { showAdd || showImport || showPalette }

    /// The key window's real safe-area insets, from the foreground
    /// scene when there is one (multi-window safe). GeometryReader
    /// under `.ignoresSafeArea(.container)` reports zero insets,
    /// which put the top bar under the Dynamic Island.
    private var windowInsets: UIEdgeInsets {
        let scenes = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
        let scene = scenes.first { $0.activationState == .foregroundActive }
            ?? scenes.first
        let window = scene?.windows.first { $0.isKeyWindow }
            ?? scene?.windows.first
        return window?.safeAreaInsets ?? .zero
    }

    private func refreshInsets() {
        let found = windowInsets
        if found != insets { insets = found }
    }

    var body: some View {
        GeometryReader { geometry in
            let width = geometry.size.width
            let height = geometry.size.height
            // Landscape phones are wide but short: no permanent
            // drawer / detail pane there.
            let permanentDrawer = width >= 600 && height >= 480
            let widePanes = width >= 840 && height >= 600
                && screen == .library
            let dialogMaxHeight = max(240, height - 48)

            ZStack(alignment: .bottom) {
                VStack(spacing: 0) {
                    // Safe areas painted the bar colour — never
                    // black, never a hardcoded height.
                    palette.barBg.frame(height: insets.top)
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
                        onBackup: { openSettings(.backup) },
                        onSettings: { openSettings(nil) },
                        onSearch: {
                            screen = .library
                            searchActive = true
                        },
                        drawerEnabled: !permanentDrawer,
                        actionsEnabled: !librarySelecting
                    )
                    .padding(.leading, insets.leading)
                    .padding(.trailing, insets.trailing)

                    if searchActive {
                        HStack(spacing: 6) {
                            StyledTextField(
                                palette: palette,
                                placeholder: "Search in \(scope.label)…",
                                text: $query, autoCapitalize: false,
                                label: "Search in \(scope.label)",
                                autoFocus: true, showClear: true,
                                onSubmit: { screen = .library }
                            )
                            IconButton(palette: palette, glyph: "✕",
                                       label: "Close search") {
                                query = ""
                                searchActive = false
                            }
                        }
                        .padding(.horizontal, 14)
                        .padding(.leading, insets.leading)
                        .padding(.trailing, insets.trailing)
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
                            .frame(maxWidth: .infinity,
                                   maxHeight: .infinity)

                        if widePanes {
                            Divider().background(palette.border)
                            detailPane
                                .frame(width: 320)
                        }
                    }
                    .padding(.leading, insets.leading)
                    .padding(.trailing, insets.trailing)
                    .frame(maxHeight: .infinity)
                    .background(palette.appBg)
                    // Edge swipe that never eats taps or chip scrolls:
                    // a simultaneous drag starting at the left edge.
                    .simultaneousGesture(
                        DragGesture(minimumDistance: 32)
                            .onEnded { value in
                                guard !permanentDrawer, !showSidebar,
                                      !overlayOpen,
                                      value.startLocation.x
                                          < 28 + insets.leading,
                                      value.translation.width > 56,
                                      abs(value.translation.height)
                                          < value.translation.width
                                else { return }
                                withAnimation(.easeInOut(duration: 0.2)) {
                                    showSidebar = true
                                }
                            }
                    )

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
                            query = ""
                            scope = .readingQueue
                            screen = .library
                        },
                        onSettings: { openSettings(nil) }
                    )
                    .padding(.leading, insets.leading)
                    .padding(.trailing, insets.trailing)
                    palette.barBg.frame(height: insets.bottom)
                }
                .frame(width: width, height: height, alignment: .top)
                .background(palette.barBg)
                .accessibilityHidden(overlayOpen || showSidebar)

                if showSidebar, !permanentDrawer {
                    HStack(spacing: 0) {
                        sidebar(showClose: true,
                                topInset: insets.top,
                                bottomInset: insets.bottom)
                            .frame(width: min(width * 0.85, 320))
                            .frame(maxHeight: .infinity)
                            .padding(.leading, insets.leading)
                            .background(palette.panelBg)
                            .clipShape(UnevenRoundedRectangle(
                                topLeadingRadius: 0, bottomLeadingRadius: 0,
                                bottomTrailingRadius: 16,
                                topTrailingRadius: 16))
                            .shadow(color: Color.black.opacity(0.35),
                                    radius: 18, x: 6, y: 0)
                            .transition(.move(edge: .leading))
                            .simultaneousGesture(
                                DragGesture(minimumDistance: 32)
                                    .onEnded { value in
                                        if value.translation.width < -56,
                                           abs(value.translation.height)
                                               < -value.translation.width {
                                            withAnimation(
                                                .easeInOut(duration: 0.2)) {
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
                            .accessibilityLabel("Close drawer")
                    }
                    .ignoresSafeArea(.container)
                    .accessibilityAddTraits(.isModal)
                }

                if showAdd {
                    dimmedOverlay(onDismiss: { showAdd = false }) {
                        AddView(
                            store: store,
                            prefill: "",
                            startManually: addManuallyFirst,
                            maxHeight: dialogMaxHeight,
                            onClose: { showAdd = false },
                            onAdded: { id in
                                showAdd = false
                                scope = .all
                                query = ""
                                searchActive = false
                                selectedId = id
                                detailsStack = [id]
                                screen = .library
                            }
                        )
                    }
                }

                if showImport {
                    dimmedOverlay(onDismiss: { showImport = false }) {
                        ImportView(store: store,
                                   maxHeight: dialogMaxHeight,
                                   onClose: { showImport = false }) {
                            added, skipped in
                            showImport = false
                            scope = .all
                            query = ""
                            searchActive = false
                            screen = .library
                            var text = "Imported \(added) "
                                + (added == 1 ? "paper" : "papers") + "."
                            if skipped > 0 {
                                text += " Skipped \(skipped) duplicate"
                                    + (skipped == 1 ? "." : "s.")
                            }
                            showToast(text)
                        }
                    }
                }

                if showPalette {
                    dimmedOverlay(onDismiss: { showPalette = false }) {
                        PaletteView(
                            store: store,
                            prefill: "",
                            maxHeight: dialogMaxHeight,
                            onClose: { showPalette = false },
                            onOpenPaper: { id in
                                showPalette = false
                                openDetails(id)
                            },
                            onCommand: { command in
                                showPalette = false
                                run(command)
                            }
                        )
                    }
                }

                // Undo + toast: bottom, above the bottom nav, each
                // expiring after 5 seconds. Toast sits above undo,
                // never stale behind it.
                if !overlayOpen, toast != nil || !undoQueue.isEmpty {
                    VStack(spacing: 8) {
                        if let toast = toast {
                            Text(toast)
                                .font(.app(14))
                                .foregroundColor(palette.text)
                                .lineLimit(3)
                                .padding(.horizontal, 16)
                                .padding(.vertical, 8)
                                .frame(minHeight: 48)
                                .background(palette.cardActiveBg)
                                .cornerRadius(10)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 10)
                                        .stroke(palette.border, lineWidth: 1)
                                )
                                .onTapGesture { self.toast = nil }
                                .accessibilityLabel(toast)
                        }
                        if let item = undoQueue.first {
                            UndoSnackbar(
                                palette: palette,
                                message: item.message,
                                onDismiss: { removeUndo(item.id) }
                            ) {
                                performUndo(item)
                            }
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.leading, insets.leading)
                    .padding(.trailing, insets.trailing)
                    .padding(.bottom, insets.bottom + 76)
                }
            }
            .onChange(of: geometry.size) { _ in
                DispatchQueue.main.async { refreshInsets() }
            }
        }
        // Container safe area is padded manually (all four sides);
        // the keyboard safe area still applies.
        .ignoresSafeArea(.container)
        .preferredColorScheme(palette.isDark ? .dark : .light)
        .onAppear {
            refreshInsets()
            // First-frame guard: the key window may not exist yet
            // on the very first body pass.
            DispatchQueue.main.async { refreshInsets() }
            Task {
                try? await Task.sleep(nanoseconds: 300_000_000)
                refreshInsets()
            }
            #if DEBUG
            if doiRoutePending {
                doiRoutePending = false
                fetchDoiForScreenshot()
            }
            #endif
            UpdateChecker.autoCheck { release in
                availableUpdate = release
                presentAlert(.update)
            }
        }
        .onChange(of: scenePhase) { phase in
            // Debounced persist must not lose the last mutation when
            // the app leaves the foreground.
            if phase != .active { store.flushPersist() }
            DispatchQueue.main.async { refreshInsets() }
        }
        .onReceive(NotificationCenter.default.publisher(
            for: UIDevice.orientationDidChangeNotification)) { _ in
            DispatchQueue.main.async { refreshInsets() }
        }
        .onChange(of: overlayOpen) { open in
            if !open, activeAlert == nil, !pendingAlerts.isEmpty {
                let next = pendingAlerts.removeFirst()
                DispatchQueue.main.async { activeAlert = next }
            }
        }
        .onChange(of: activeAlert) { current in
            if current == nil, !overlayOpen, !pendingAlerts.isEmpty {
                let next = pendingAlerts.removeFirst()
                DispatchQueue.main.async { activeAlert = next }
            }
        }
        .alert(Text(alertTitle),
               isPresented: Binding(
                   get: { activeAlert != nil },
                   set: { if !$0 { activeAlert = nil } }),
               presenting: activeAlert) { alert in
            alertButtons(alert)
        } message: { alert in
            Text(alertMessage(alert))
        }
    }

    private var activeTab: String {
        if screen == .settings { return "settings" }
        if searchActive { return "search" }
        if scope == .readingQueue { return "queue" }
        return "library"
    }

    private func openSettings(_ request: SettingsRequest?) {
        searchActive = false
        query = ""
        if let request = request { settingsRequest = request }
        screen = .settings
    }

    private func openDetails(_ id: String) {
        selectedId = id
        detailsStack = [id]
        screen = .details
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
                    detailsStack = [id]
                    if !widePanes {
                        screen = .details
                    }
                },
                onAdd: { addManuallyFirst = false; showAdd = true },
                onImport: { showImport = true },
                onSync: { showSyncInfo() },
                onTrashed: { ids in enqueueUndo(ids) },
                onToast: { showToast($0) },
                onSelectionChange: { librarySelecting = $0 },
                startSelectAll: $selectAllFirst
            )
        case .details:
            DetailsView(
                store: store,
                paperId: selectedId ?? "",
                onBack: {
                    if detailsStack.count > 1 {
                        detailsStack.removeLast()
                        selectedId = detailsStack.last
                    } else {
                        screen = .library
                    }
                },
                onSelectPaper: { id in
                    detailsStack.append(id)
                    selectedId = id
                },
                onAttachPDF: { showAttachInfo() },
                onTrashed: { ids in enqueueUndo(ids) },
                onToast: { showToast($0) },
                startWithDeleteConfirm: $deleteConfirmFirst
            )
            .id(selectedId ?? "none")
        case .settings:
            SettingsView(
                store: store,
                onBack: { screen = .library },
                request: $settingsRequest
            )
        }
    }

    private var detailPane: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                SectionLabel(palette: palette, title: "DETAILS")
                if let paper = store.paper(id: selectedId) {
                    Text(paper.title)
                        .font(.app(18, weight: .bold))
                        .foregroundColor(palette.text)
                    Text(paper.metaLine)
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                    SectionLabel(palette: palette, title: "ABSTRACT")
                        .padding(.top, 8)
                    Text(paper.abstractText.isEmpty
                         ? "No abstract recorded." : paper.abstractText)
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                    BarButton(palette: palette, title: "Open details") {
                        openDetails(paper.id)
                    }
                    .padding(.top, 8)
                } else {
                    Text("Select a paper to see its details here.")
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
            .padding(.bottom, 24)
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
                // ✕ only closes; it never resets the screen.
                withAnimation(.easeInOut(duration: 0.2)) {
                    showSidebar = false
                }
            },
            onSelectScope: { target in
                scope = target
                query = ""
                searchActive = false
                screen = .library
                withAnimation(.easeInOut(duration: 0.2)) {
                    showSidebar = false
                }
            },
            onSync: {
                showSidebar = false
                showSyncInfo()
            },
            onAddFeed: {
                showSidebar = false
                showFeedInfo()
            },
            onAddCollection: {
                newCollectionName = ""
                presentAlert(.addCollection)
            },
            onAddSavedSearch: {
                newSavedSearchName = ""
                presentAlert(.addSavedSearch)
            },
            onSettings: {
                showSidebar = false
                openSettings(nil)
            },
            onRenameCollection: { name in
                renameText = name
                presentAlert(.renameCollection(name))
            },
            onDeleteCollection: { name in
                presentAlert(.deleteCollection(name))
            },
            onRenameSavedSearch: { search in
                renameText = search.name
                renameQueryText = search.query
                presentAlert(.renameSavedSearch(search))
            },
            onDeleteSavedSearch: { search in
                presentAlert(.deleteSavedSearch(search))
            }
        )
    }

    private func dimmedOverlay<Content: View>(
        onDismiss: @escaping () -> Void,
        @ViewBuilder content: () -> Content
    ) -> some View {
        ZStack {
            Color.black.opacity(0.55)
                .ignoresSafeArea(.container)
                .onTapGesture { onDismiss() }
                .accessibilityLabel("Close dialog")
            content()
                .padding(.leading, insets.leading)
                .padding(.trailing, insets.trailing)
        }
        .accessibilityAddTraits(.isModal)
    }

    // MARK: Undo / toast

    private func enqueueUndo(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        let item = UndoItem(
            ids: ids,
            message: ids.count == 1
                ? "Moved to Trash."
                : "Moved \(ids.count) papers to Trash.")
        undoQueue.append(item)
        Task {
            try? await Task.sleep(nanoseconds: 5_000_000_000)
            removeUndo(item.id)
        }
    }

    private func removeUndo(_ id: UUID) {
        undoQueue.removeAll { $0.id == id }
    }

    private func performUndo(_ item: UndoItem) {
        removeUndo(item.id)
        let restorable = item.ids.filter {
            store.paper(id: $0)?.isTrashed == true
        }
        guard !restorable.isEmpty else {
            showToast("Those papers are no longer in Trash.")
            return
        }
        store.restore(ids: restorable)
        showToast(restorable.count == 1
                  ? "Restored."
                  : "Restored \(restorable.count) papers.")
    }

    private func showToast(_ text: String) {
        toast = text
        toastGeneration += 1
        let generation = toastGeneration
        Task {
            try? await Task.sleep(nanoseconds: 5_000_000_000)
            if toastGeneration == generation { toast = nil }
        }
    }

    // MARK: Alerts (single state, queued)

    private func presentAlert(_ alert: ShellAlert) {
        if activeAlert == nil, !overlayOpen {
            activeAlert = alert
        } else if activeAlert != alert, !pendingAlerts.contains(alert) {
            pendingAlerts.append(alert)
        }
    }

    private var alertTitle: String {
        switch activeAlert {
        case .update: return "Update available"
        case .info: return infoTitle
        case .addCollection: return "New collection"
        case .addSavedSearch: return "Save search"
        case .renameCollection(let name):
            return "Rename collection \u{201C}\(name)\u{201D}"
        case .deleteCollection(let name):
            return "Delete collection \u{201C}\(name)\u{201D}?"
        case .renameSavedSearch(let search):
            return "Rename saved search \u{201C}\(search.name)\u{201D}"
        case .deleteSavedSearch(let search):
            return "Delete saved search \u{201C}\(search.name)\u{201D}?"
        case nil: return ""
        }
    }

    private func alertMessage(_ alert: ShellAlert) -> String {
        switch alert {
        case .update:
            guard let release = availableUpdate else { return "" }
            return "\(release.name.isEmpty ? "Scholara v" + release.version : release.name) is available (you have v\(ScholaraVersion.current)). Do you want to update? iOS cannot install it for you — View release opens the download page."
        case .info:
            return infoMessage
        case .addCollection:
            return "Collections are stored on this device."
        case .addSavedSearch:
            return query.trimmingCharacters(in: .whitespaces).isEmpty
                ? "Saves a search you can reopen from the drawer. The name is used as the search text when no search is typed."
                : "Saves the current search text so it can be reopened from the drawer."
        case .renameCollection:
            return "Papers filed in it move to the new name."
        case .deleteCollection:
            return "Papers in it are not deleted; they become Unfiled."
        case .renameSavedSearch:
            return "Edit the name and the search text."
        case .deleteSavedSearch:
            return "The saved search is removed; no papers are deleted."
        }
    }

    @ViewBuilder
    private func alertButtons(_ alert: ShellAlert) -> some View {
        switch alert {
        case .update:
            Button("Later", role: .cancel) { availableUpdate = nil }
            Button("View release") {
                if let release = availableUpdate,
                   let url = URL(string: release.htmlUrl.isEmpty
                        ? ScholaraVersion.releasesPage : release.htmlUrl) {
                    UIApplication.shared.open(url)
                }
                availableUpdate = nil
            }
        case .info:
            Button("OK", role: .cancel) {}
        case .addCollection:
            TextField("Collection name", text: $newCollectionName)
            Button("Cancel", role: .cancel) { newCollectionName = "" }
            Button("Add") {
                let name = newCollectionName
                    .trimmingCharacters(in: .whitespaces)
                newCollectionName = ""
                guard !name.isEmpty else {
                    showToast("Enter a collection name first.")
                    return
                }
                guard !store.collectionNames.contains(where: {
                    $0.lowercased() == name.lowercased()
                }) else {
                    showToast("\u{201C}\(name)\u{201D} already exists.")
                    return
                }
                store.addCollection(named: name)
                showToast("Created collection \u{201C}\(name)\u{201D}.")
            }
        case .addSavedSearch:
            TextField("Search name", text: $newSavedSearchName)
            Button("Cancel", role: .cancel) { newSavedSearchName = "" }
            Button("Save") {
                let name = newSavedSearchName
                    .trimmingCharacters(in: .whitespaces)
                newSavedSearchName = ""
                guard !name.isEmpty else {
                    showToast("Enter a search name first.")
                    return
                }
                guard !store.savedSearches.contains(where: {
                    $0.name.lowercased() == name.lowercased()
                }) else {
                    showToast("\u{201C}\(name)\u{201D} already exists.")
                    return
                }
                let searchQuery = query
                    .trimmingCharacters(in: .whitespaces)
                store.addSavedSearch(
                    named: name,
                    query: searchQuery.isEmpty ? name : searchQuery)
                showToast("Saved search \u{201C}\(name)\u{201D}.")
            }
        case .renameCollection(let old):
            TextField("Collection name", text: $renameText)
            Button("Cancel", role: .cancel) {}
            Button("Rename") {
                let name = renameText.trimmingCharacters(in: .whitespaces)
                guard !name.isEmpty else {
                    showToast("Enter a collection name first.")
                    return
                }
                guard !store.collectionNames.contains(where: {
                    $0.lowercased() == name.lowercased() && $0 != old
                }) else {
                    showToast("\u{201C}\(name)\u{201D} already exists.")
                    return
                }
                store.renameCollection(from: old, to: name)
                if scope == .collection(old) { scope = .collection(name) }
                showToast("Renamed collection to \u{201C}\(name)\u{201D}.")
            }
        case .deleteCollection(let name):
            Button("Cancel", role: .cancel) {}
            Button("Delete collection", role: .destructive) {
                store.deleteCollection(name: name)
                if scope == .collection(name) { scope = .all }
                showToast("Deleted collection \u{201C}\(name)\u{201D}.")
            }
        case .renameSavedSearch(let search):
            TextField("Search name", text: $renameText)
            TextField("Search text", text: $renameQueryText)
            Button("Cancel", role: .cancel) {}
            Button("Save") {
                let name = renameText.trimmingCharacters(in: .whitespaces)
                let text = renameQueryText
                    .trimmingCharacters(in: .whitespaces)
                guard !name.isEmpty else {
                    showToast("Enter a search name first.")
                    return
                }
                guard !store.savedSearches.contains(where: {
                    $0.name.lowercased() == name.lowercased()
                        && $0.id != search.id
                }) else {
                    showToast("\u{201C}\(name)\u{201D} already exists.")
                    return
                }
                store.renameSavedSearch(
                    id: search.id, name: name,
                    query: text.isEmpty ? name : text)
                if scope == .savedSearch(search.name) {
                    scope = .savedSearch(name)
                }
                showToast("Saved search \u{201C}\(name)\u{201D}.")
            }
        case .deleteSavedSearch(let search):
            Button("Cancel", role: .cancel) {}
            Button("Delete saved search", role: .destructive) {
                store.deleteSavedSearch(id: search.id)
                if scope == .savedSearch(search.name) { scope = .all }
                showToast("Deleted saved search \u{201C}\(search.name)\u{201D}.")
            }
        }
    }

    #if DEBUG
    /// CI screenshot routing only: really fetch the Attention Is All
    /// You Need DOI through the same MetadataFetcher path the Add
    /// sheet uses, insert it (or open the existing copy), and show
    /// its details.
    private func fetchDoiForScreenshot() {
        let doi = "10.48550/arXiv.1706.03762"
        MetadataFetcher.fetch(kind: .doi, value: doi) { result in
            if case .success(let paper) = result {
                let added = store.addFetched(paper)
                openDetails(added.id)
            }
        }
    }
    #endif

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
            openSettings(.backup)
        case .syncNow:
            showSyncInfo()
        case .settings:
            openSettings(nil)
        case .newCustomTheme:
            openSettings(.newTheme)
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
        presentAlert(.info)
    }

    private func showSyncInfo() {
        presentInfo(
            "Sync (not available yet)",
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
