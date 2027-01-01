import SwiftUI

/// The library list, mobile v3 — identical to Android: scope heading
/// + count, sort chips, paper cards (title max 2 lines, metadata 1
/// line), long-press multi-select, Trash actions, and the empty
/// first-launch state with no example papers.
struct LibraryView: View {
    @ObservedObject var store: LibraryStore
    @Binding var scope: Scope
    @Binding var sort: SortMode
    let query: String
    let selectedId: String?
    let onSelectPaper: (String) -> Void
    let onAdd: () -> Void
    let onImport: () -> Void
    let onSync: () -> Void
    /// Papers were moved to Trash; host shows the Undo snackbar.
    let onTrashed: ([String]) -> Void
    /// CI screenshot routing: start with every visible paper ticked.
    var startSelectAll: Bool = false

    @State private var selection: Set<String> = []
    @State private var confirmTrash = false
    @State private var confirmPermanent = false
    @State private var confirmEmptyTrash = false

    private var palette: Palette { store.palette }
    private var papers: [Paper] {
        store.visiblePapers(scope: scope, query: query, sort: sort)
    }
    private var isEmptyLibrary: Bool {
        store.papers.isEmpty && query.isEmpty && scope == .all
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if !selection.isEmpty {
                    selectionBar
                } else {
                    Text("\(scope.label) · \(papers.count) \(papers.count == 1 ? "paper" : "papers")")
                        .font(.system(size: 20, weight: .bold))
                        .foregroundColor(palette.text)
                        .lineLimit(1)
                        .truncationMode(.tail)

                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            Text("Sort")
                                .font(.system(size: 13))
                                .foregroundColor(palette.textFaint)
                                .frame(height: 40)
                            ForEach(SortMode.allCases, id: \.self) { mode in
                                SortChip(palette: palette, title: mode.label,
                                         selected: sort == mode) {
                                    sort = mode
                                }
                            }
                        }
                    }

                    if scope == .trash, !papers.isEmpty {
                        HStack {
                            Spacer()
                            BarButton(palette: palette, title: "Empty Trash") {
                                confirmEmptyTrash = true
                            }
                        }
                    }
                }

                if isEmptyLibrary {
                    emptyLibrary
                } else if papers.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(emptyTitle)
                            .font(.system(size: 16, weight: .semibold))
                            .foregroundColor(palette.text)
                        Text(emptyMessage)
                            .font(.system(size: 14))
                            .foregroundColor(palette.textMuted)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                    .background(palette.cardBg)
                    .cornerRadius(10)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10)
                            .stroke(palette.border, lineWidth: 1)
                    )
                } else {
                    ForEach(papers) { paper in
                        PaperCard(
                            palette: palette,
                            paper: paper,
                            selected: paper.id == selectedId,
                            inSelection: selection.contains(paper.id),
                            selecting: !selection.isEmpty,
                            onTap: {
                                if selection.isEmpty {
                                    onSelectPaper(paper.id)
                                } else {
                                    toggle(paper.id)
                                }
                            },
                            onLongPress: { toggle(paper.id) },
                            onStar: {
                                var updated = paper
                                updated.isFavorite.toggle()
                                store.update(updated)
                            }
                        )
                        .contextMenu {
                            Button("Select") { toggle(paper.id) }
                            if paper.isTrashed {
                                Button("Restore from Trash") {
                                    store.restore(ids: [paper.id])
                                }
                                Button("Delete forever", role: .destructive) {
                                    selection = [paper.id]
                                    confirmPermanent = true
                                }
                            } else {
                                Button("Move to Trash", role: .destructive) {
                                    selection = [paper.id]
                                    confirmTrash = true
                                }
                            }
                        }
                    }
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 14)
        }
        .onAppear {
            if startSelectAll && selection.isEmpty {
                selection = Set(papers.map { $0.id })
            }
        }
        .onChange(of: startSelectAll) { wanted in
            // CI routing flips this after the view has appeared.
            if wanted && selection.isEmpty {
                selection = Set(papers.map { $0.id })
            }
        }
        .alert("Move to Trash?", isPresented: $confirmTrash) {
            Button("Cancel", role: .cancel) {}
            Button("Move to Trash", role: .destructive) {
                let ids = Array(selection)
                store.moveToTrash(ids: ids)
                selection = []
                onTrashed(ids)
            }
        } message: {
            Text("They leave the library but stay in Trash on this device, where they can be restored or deleted forever.")
        }
        .alert("Delete forever?", isPresented: $confirmPermanent) {
            Button("Cancel", role: .cancel) {}
            Button("Delete forever", role: .destructive) {
                store.deletePermanently(ids: Array(selection))
                selection = []
            }
        } message: {
            Text("This permanently deletes them from this device's library. This cannot be undone.")
        }
        .alert("Empty Trash?", isPresented: $confirmEmptyTrash) {
            Button("Cancel", role: .cancel) {}
            Button("Empty Trash", role: .destructive) {
                _ = store.emptyTrash()
                selection = []
            }
        } message: {
            Text("Every paper in Trash will be permanently deleted from this device. This cannot be undone.")
        }
    }

    private var selectionBar: some View {
        VStack(alignment: .leading, spacing: 8) {
        HStack(spacing: 8) {
            IconButton(palette: palette, glyph: "✕", label: "Clear selection") {
                selection = []
            }
            Text("\(selection.count) selected")
                .font(.system(size: 16, weight: .bold))
                .foregroundColor(palette.text)
                .lineLimit(1)
            Spacer(minLength: 0)
            if scope == .trash {
                BarButton(palette: palette, title: "Restore") {
                    store.restore(ids: Array(selection))
                    selection = []
                }
                BarButton(palette: palette, title: "Delete forever") {
                    confirmPermanent = true
                }
            } else {
                BarButton(palette: palette, title: "Move to Trash") {
                    confirmTrash = true
                }
            }
        }
        HStack(spacing: 8) {
            BarButton(palette: palette, title: "Select all") {
                selection = Set(papers.map { $0.id })
            }
            BarButton(palette: palette, title: "Deselect all") {
                selection = []
            }
            Spacer(minLength: 0)
        }
        }
    }

    private var emptyLibrary: some View {
        VStack(spacing: 14) {
            LogoBadge(palette: palette, size: 84)
                .padding(.top, 28)
            Text("Your library is empty")
                .font(.system(size: 24, weight: .bold))
                .foregroundColor(palette.text)
                .multilineTextAlignment(.center)
            Text("Scholara is local-first. No account needed — your papers stay on your devices, sync is optional.")
                .font(.system(size: 15))
                .foregroundColor(palette.textMuted)
                .multilineTextAlignment(.center)
            Button(action: onAdd) {
                Text("＋  Add by identifier")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundColor(palette.onAccent)
                    .frame(maxWidth: .infinity, minHeight: 52)
                    .background(palette.accent)
                    .cornerRadius(10)
            }
            .buttonStyle(.plain)
            .padding(.top, 10)
            Button(action: onImport) {
                Text("Import library (BibTeX / RIS)")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundColor(palette.text)
                    .frame(maxWidth: .infinity, minHeight: 52)
                    .background(palette.buttonBg)
                    .cornerRadius(10)
            }
            .buttonStyle(.plain)
            Button(action: onSync) {
                Text("Set up sync")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundColor(palette.text)
                    .frame(maxWidth: .infinity, minHeight: 52)
                    .background(palette.buttonBg)
                    .cornerRadius(10)
            }
            .buttonStyle(.plain)
            Text("Tap ☰ any time for Collections, Tags and Reading Queue.")
                .font(.system(size: 13))
                .foregroundColor(palette.textFaint)
                .multilineTextAlignment(.center)
                .padding(.top, 6)
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 8)
    }

    private func toggle(_ id: String) {
        if selection.contains(id) {
            selection.remove(id)
        } else {
            selection.insert(id)
        }
    }

    private var emptyTitle: String {
        if !query.trimmingCharacters(in: .whitespaces).isEmpty {
            return "No papers match"
        }
        switch scope {
        case .favorites: return "No favorites yet"
        case .trash: return "Trash is empty"
        case .readingQueue: return "Reading queue is clear"
        case .duplicates: return "No duplicates"
        default: return "Nothing here yet"
        }
    }

    private var emptyMessage: String {
        if !query.trimmingCharacters(in: .whitespaces).isEmpty {
            return "No papers match “\(query)” in \(scope.label)."
        }
        switch scope {
        case .favorites:
            return "Tap ☆ on a paper to star it."
        case .trash:
            return "Deleted papers land here and can be restored."
        case .readingQueue:
            return "Everything is read."
        case .duplicates:
            return "Records sharing a DOI would appear here."
        case .collection:
            return "No papers filed here yet."
        case .tag(let name):
            return "No papers carry #\(name) yet."
        case .savedSearch:
            return "This saved search matches nothing right now."
        default:
            return "Add a paper with ＋ and it will appear in this list."
        }
    }
}

/// One paper card; long-press starts multi-select.
struct PaperCard: View {
    let palette: Palette
    let paper: Paper
    let selected: Bool
    let inSelection: Bool
    let selecting: Bool
    let onTap: () -> Void
    let onLongPress: () -> Void
    let onStar: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .top, spacing: 6) {
                if selecting {
                    Text(inSelection ? "☑" : "☐")
                        .font(.system(size: 24))
                        .foregroundColor(inSelection ? palette.accent : palette.textFaint)
                }
                Text(paper.title)
                    .font(.system(size: 16, weight: .bold))
                    .foregroundColor(palette.text)
                    .multilineTextAlignment(.leading)
                    .lineLimit(2)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button(action: onStar) {
                    Text(paper.isFavorite ? "★" : "☆")
                        .font(.system(size: 24))
                        .foregroundColor(paper.isFavorite
                                         ? palette.accent : palette.textFaint)
                        .frame(width: 48, height: 48)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(paper.isFavorite ? "Unstar" : "Star")
            }
            Text(paper.metaLine)
                .font(.system(size: 13))
                .foregroundColor(palette.textMuted)
                .lineLimit(1)
                .truncationMode(.tail)
            if !paper.venue.isEmpty {
                Text(paper.venue)
                    .font(.system(size: 13))
                    .foregroundColor(palette.textFaint)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            HStack(spacing: 8) {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(paper.tags, id: \.self) { tag in
                            TagPill(palette: palette, title: "#\(tag)")
                        }
                    }
                }
                Spacer(minLength: 0)
                Text(paper.priority > 0
                     ? "\(paper.readingStatus.label) · P\(paper.priority)"
                     : paper.readingStatus.label)
                    .font(.system(size: 12))
                    .foregroundColor(paper.readingStatus == .read
                                     ? palette.textFaint : palette.tagText)
                    .lineLimit(1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .background(inSelection || selected ? palette.cardActiveBg : palette.cardBg)
        .cornerRadius(10)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(inSelection || selected ? palette.accent : palette.border,
                        lineWidth: inSelection || selected ? 1.5 : 1)
        )
        .contentShape(Rectangle())
        .onTapGesture { onTap() }
        .onLongPressGesture { onLongPress() }
    }
}

// MARK: - Drawer

/// The navigation drawer: header (library switcher), LIBRARY scopes
/// with counts, COLLECTIONS, SAVED SEARCHES, FEEDS, TAGS, GROUP, and
/// a Settings + version footer. Same order and labels as Android.
struct SidebarView: View {
    @ObservedObject var store: LibraryStore
    @Binding var scope: Scope
    let showClose: Bool
    /// Safe-area insets the full-height drawer must clear.
    var topInset: CGFloat = 0
    var bottomInset: CGFloat = 0
    let onClose: () -> Void
    let onSync: () -> Void
    let onAddFeed: () -> Void
    let onAddCollection: () -> Void
    let onAddSavedSearch: () -> Void
    let onSettings: () -> Void

    private var palette: Palette { store.palette }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                HStack(spacing: 10) {
                    LogoBadge(palette: palette, size: 38)
                    VStack(alignment: .leading, spacing: 1) {
                        Text("Scholara")
                            .font(.system(size: 17, weight: .bold))
                            .foregroundColor(palette.text)
                            .lineLimit(1)
                        Text("My Library · local-first")
                            .font(.system(size: 12))
                            .foregroundColor(palette.textMuted)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 0)
                    if showClose {
                        IconButton(palette: palette, glyph: "✕",
                                   label: "Close drawer", action: onClose)
                    }
                }

                VStack(alignment: .leading, spacing: 4) {
                    SectionLabel(palette: palette, title: "LIBRARY")
                    row(icon: "books.vertical", title: "All Papers", target: .all,
                        count: countText(.all))
                    row(icon: "star", title: "Favorites", target: .favorites,
                        count: countText(.favorites))
                    row(icon: "tray", title: "Unfiled", target: .unfiled,
                        count: countText(.unfiled))
                    row(icon: "list.bullet", title: "Reading Queue",
                        target: .readingQueue, count: countText(.readingQueue))
                    row(icon: "trash", title: "Trash", target: .trash,
                        count: countText(.trash))
                    row(icon: "doc.on.doc", title: "Duplicates",
                        target: .duplicates,
                        count: store.scopedPapers(.duplicates).isEmpty
                            ? "—" : countText(.duplicates))
                }

                VStack(alignment: .leading, spacing: 4) {
                    sectionHeader("COLLECTIONS", action: onAddCollection)
                    if store.collectionNames.isEmpty {
                        note("No collections yet.")
                    }
                    ForEach(store.collectionNames, id: \.self) { name in
                        row(icon: "chevron.right", title: name,
                            target: .collection(name),
                            count: countText(.collection(name)))
                    }
                }

                VStack(alignment: .leading, spacing: 4) {
                    sectionHeader("SAVED SEARCHES", action: onAddSavedSearch)
                    if store.savedSearches.isEmpty {
                        note("No saved searches yet.")
                    }
                    ForEach(store.savedSearches) { search in
                        row(icon: "magnifyingglass", title: search.name,
                            target: .savedSearch(search.name),
                            count: countText(.savedSearch(search.name)))
                    }
                }

                VStack(alignment: .leading, spacing: 4) {
                    sectionHeader("FEEDS", action: onAddFeed)
                    note("No feeds yet.")
                }

                VStack(alignment: .leading, spacing: 8) {
                    SectionLabel(palette: palette, title: "TAGS")
                    if store.allTags.isEmpty {
                        note("No tags yet.")
                    } else {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 8) {
                                ForEach(store.allTags, id: \.self) { tag in
                                    Button {
                                        scope = .tag(tag)
                                        onClose()
                                    } label: {
                                        TagPill(palette: palette, title: "#\(tag)")
                                    }
                                    .buttonStyle(.plain)
                                }
                            }
                        }
                    }
                }

                VStack(alignment: .leading, spacing: 8) {
                    SectionLabel(palette: palette, title: "GROUP")
                    Button(action: onSync) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text("Not set up")
                                .font(.system(size: 15, weight: .semibold))
                                .foregroundColor(palette.text)
                            Text("Open Sync to join a group")
                                .font(.system(size: 13))
                                .foregroundColor(palette.textMuted)
                        }
                        .frame(maxWidth: .infinity, minHeight: 48,
                               alignment: .leading)
                        .padding(12)
                        .background(palette.cardBg)
                        .cornerRadius(10)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10)
                                .stroke(palette.border, lineWidth: 1)
                        )
                    }
                    .buttonStyle(.plain)
                }

                Button(action: onSettings) {
                    HStack(spacing: 8) {
                        Text("⚙  Settings")
                            .font(.system(size: 15))
                            .foregroundColor(palette.text)
                        Spacer(minLength: 0)
                        Text("v\(ScholaraVersion.current)")
                            .font(.system(size: 12))
                            .foregroundColor(palette.textFaint)
                    }
                    .frame(minHeight: 52)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 16)
            .padding(.top, topInset + 14)
            .padding(.bottom, bottomInset + 20)
        }
        .background(palette.panelBg)
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 14))
            .foregroundColor(palette.textFaint)
            .padding(.vertical, 4)
    }

    private func countText(_ target: Scope) -> String {
        String(store.scopedPapers(target).count)
    }

    private func sectionHeader(_ title: String,
                               action: @escaping () -> Void) -> some View {
        HStack(spacing: 4) {
            SectionLabel(palette: palette, title: title)
            Spacer(minLength: 0)
            IconButton(palette: palette, glyph: "＋",
                       label: "Add to \(title.lowercased())", action: action)
        }
    }

    private func row(icon: String, title: String, target: Scope,
                     count: String?) -> some View {
        let selected = scope == target
        return Button {
            scope = target
            onClose()
        } label: {
            HStack(spacing: 10) {
                Image(systemName: icon)
                    .font(.system(size: 20))
                    .foregroundColor(selected ? palette.text : palette.textMuted)
                    .frame(width: 28, height: 28)
                Text(title)
                    .font(.system(size: 15, weight: selected ? .bold : .regular))
                    .foregroundColor(selected ? palette.text : palette.textMuted)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 0)
                if let count = count {
                    Text(count)
                        .font(.system(size: 13))
                        .foregroundColor(palette.textFaint)
                }
            }
            .padding(.horizontal, 10)
            .frame(minHeight: 52)
            .background(selected ? palette.cardActiveBg : Color.clear)
            .cornerRadius(8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}
