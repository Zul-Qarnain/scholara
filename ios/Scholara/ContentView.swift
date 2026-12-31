import SwiftUI

/// The shell: top bar + search always visible (as on desktop/Android), one
/// of Library / Details / Settings below, and the sidebar drawer, Add card
/// and command palette as overlays. No bottom tab bar, no FAB.
struct ContentView: View {
    @StateObject private var store = LibraryStore()

    private enum Screen {
        case library
        case details
        case settings
    }

    @State private var screen: Screen
    @State private var scope: Scope = .all
    @State private var sort: SortMode = .newest
    @State private var query: String = ""
    @State private var selectedId: String? = "example-alpha"
    @State private var showSidebar: Bool
    @State private var showAdd: Bool
    @State private var showPalette: Bool
    @State private var addPrefill: String
    @State private var palettePrefill: String

    // Honest "not wired yet" dialogs (Import / Sync / updates / attach / feed).
    @State private var infoTitle = ""
    @State private var infoMessage = ""
    @State private var showInfo = false

    // Sidebar "+" prompts.
    @State private var showAddCollection = false
    @State private var newCollectionName = ""
    @State private var showAddSavedSearch = false
    @State private var newSavedSearchName = ""

    init() {
        // Screenshot routing for CI (SCHOLARA_SCREEN); defaults to library.
        switch DebugRouting.screen {
        case "sidebar":
            _screen = State(initialValue: .library)
            _showSidebar = State(initialValue: true)
            _showAdd = State(initialValue: false)
            _showPalette = State(initialValue: false)
            _addPrefill = State(initialValue: "")
            _palettePrefill = State(initialValue: "")
        case "details":
            _screen = State(initialValue: .details)
            _showSidebar = State(initialValue: false)
            _showAdd = State(initialValue: false)
            _showPalette = State(initialValue: false)
            _addPrefill = State(initialValue: "")
            _palettePrefill = State(initialValue: "")
        case "add":
            _screen = State(initialValue: .library)
            _showSidebar = State(initialValue: false)
            _showAdd = State(initialValue: true)
            _showPalette = State(initialValue: false)
            _addPrefill = State(initialValue: "10.0000/example.alpha")
            _palettePrefill = State(initialValue: "")
        case "palette":
            _screen = State(initialValue: .library)
            _showSidebar = State(initialValue: false)
            _showAdd = State(initialValue: false)
            _showPalette = State(initialValue: true)
            _addPrefill = State(initialValue: "")
            _palettePrefill = State(initialValue: "local-first")
        case "settings":
            _screen = State(initialValue: .settings)
            _showSidebar = State(initialValue: false)
            _showAdd = State(initialValue: false)
            _showPalette = State(initialValue: false)
            _addPrefill = State(initialValue: "")
            _palettePrefill = State(initialValue: "")
        default:
            _screen = State(initialValue: .library)
            _showSidebar = State(initialValue: false)
            _showAdd = State(initialValue: false)
            _showPalette = State(initialValue: false)
            _addPrefill = State(initialValue: "")
            _palettePrefill = State(initialValue: "")
        }
    }

    private var palette: Palette { store.palette }

    var body: some View {
        ZStack {
            palette.appBg.ignoresSafeArea()

            VStack(spacing: 0) {
                TopBar(
                    palette: palette,
                    themeLabel: store.themeId.label,
                    onLogo: { withAnimation(.easeInOut(duration: 0.2)) { showSidebar = true } },
                    onPalette: { palettePrefill = ""; showPalette = true },
                    onAdd: { addPrefill = ""; showAdd = true },
                    onImport: { showImportInfo() },
                    onSync: { showSyncInfo() },
                    onSettings: { screen = .settings }
                )

                StyledTextField(palette: palette,
                                placeholder: "Search all papers, authors, tags...",
                                text: $query, autoCapitalize: false,
                                onSubmit: { screen = .library })
                    .padding(.horizontal, 12)
                    .padding(.bottom, 10)
                    .background(palette.barBg)

                Divider().background(palette.border)

                switch screen {
                case .library:
                    LibraryView(
                        store: store,
                        scope: $scope,
                        sort: $sort,
                        query: query,
                        selectedId: selectedId,
                        onOpenSidebar: {
                            withAnimation(.easeInOut(duration: 0.2)) { showSidebar = true }
                        },
                        onSelectPaper: { id in
                            selectedId = id
                            screen = .details
                        }
                    )
                case .details:
                    DetailsView(
                        store: store,
                        paperId: selectedId ?? "",
                        onBack: { screen = .library },
                        onSelectPaper: { id in selectedId = id },
                        onAttachPDF: { showAttachInfo() }
                    )
                    .id(selectedId ?? "none")
                case .settings:
                    SettingsView(
                        store: store,
                        onBack: { screen = .library },
                        onCheckUpdates: { showUpdatesInfo() }
                    )
                }
            }

            if showSidebar {
                HStack(spacing: 0) {
                    SidebarView(
                        store: store,
                        scope: $scope,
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
                        onAddSavedSearch: { showAddSavedSearch = true }
                    )
                    .frame(width: 320)
                    .transition(.move(edge: .leading))

                    Color.black.opacity(0.45)
                        .onTapGesture {
                            withAnimation(.easeInOut(duration: 0.2)) { showSidebar = false }
                        }
                }
                .ignoresSafeArea()
            }

            if showAdd {
                dimmedOverlay(onDismiss: { showAdd = false }) {
                    AddView(
                        store: store,
                        prefill: addPrefill,
                        onClose: { showAdd = false },
                        onAdded: { id in
                            showAdd = false
                            scope = .all
                            query = ""
                            selectedId = id
                            screen = .library
                        }
                    )
                }
            }

            if showPalette {
                dimmedOverlay(onDismiss: { showPalette = false }) {
                    PaletteView(
                        store: store,
                        prefill: palettePrefill,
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
        }
        .preferredColorScheme(palette.isDark ? .dark : .light)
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
            Text("Saves the current search text so it can be reopened from the sidebar.")
        }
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

    private func run(_ command: PaletteCommand) {
        switch command {
        case .addByIdentifier:
            addPrefill = ""
            showAdd = true
        case .importLibrary:
            showImportInfo()
        case .syncNow:
            showSyncInfo()
        case .settings:
            screen = .settings
        case .theme(let theme):
            store.themeId = theme
        }
    }

    // MARK: Honest dialogs
    //
    // Import, sync, feeds, PDF attachments and update checks all need the
    // Rust core (or a signed distribution channel) that iOS does not have
    // yet. These say so plainly instead of pretending to work.

    private func presentInfo(_ title: String, _ message: String) {
        infoTitle = title
        infoMessage = message
        showInfo = true
    }

    private func showImportInfo() {
        presentInfo(
            "Import isn't wired on iOS yet",
            "Importing BibTeX, RIS or a folder of PDFs runs in Scholara's Rust core, which the iOS app doesn't link yet. Nothing was imported. You can add papers one by one with + Add in the meantime."
        )
    }

    private func showSyncInfo() {
        presentInfo(
            "Sync isn't set up",
            "Group sync runs in Scholara's Rust core, which the iOS app doesn't link yet. Your library stays on this device and no account is needed. Nothing was synced."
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
            "Subscribing to a journal feed needs Scholara's Rust ingest core, which the iOS app doesn't link yet. The example feed lists journal articles already in the library."
        )
    }

    private func showUpdatesInfo() {
        presentInfo(
            "No update channel for this build",
            "This is an unsigned simulator build, so it cannot check for or install updates. New versions are published with the other Scholara releases on GitHub."
        )
    }
}
