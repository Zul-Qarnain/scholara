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
    var onToast: (String) -> Void = { _ in }
    var onSelectionChange: (Bool) -> Void = { _ in }
    /// One-shot (CI routing): select all once, then consumed/reset.
    @Binding var startSelectAll: Bool

    private enum Confirm: Identifiable {
        case trash([String])
        case permanent([String])
        case emptyTrash
        var id: String {
            switch self {
            case .trash(let ids): return "trash-" + ids.sorted().joined()
            case .permanent(let ids): return "perm-" + ids.sorted().joined()
            case .emptyTrash: return "empty"
            }
        }
    }

    @State private var selection: Set<String> = []
    @State private var confirm: Confirm? = nil

    private var palette: Palette { store.palette }
    private var papers: [Paper] {
        store.visiblePapers(scope: scope, query: query, sort: sort)
    }
    private var isEmptyLibrary: Bool {
        store.papers.isEmpty && query.isEmpty && scope == .all
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            // Sticky header: heading / sort / selection actions stay
            // put while the cards scroll underneath.
            VStack(alignment: .leading, spacing: 10) {
                if !selection.isEmpty {
                    selectionBar
                } else {
                    Text("\(scope.label) · \(papers.count) \(papers.count == 1 ? "paper" : "papers")")
                        .font(.app(20, weight: .bold))
                        .foregroundColor(palette.text)
                        .lineLimit(2)

                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            Text("Sort")
                                .font(.app(13))
                                .foregroundColor(palette.textFaint)
                                .frame(minHeight: 48)
                            ForEach(SortMode.allCases, id: \.self) { mode in
                                SortChip(palette: palette, title: mode.label,
                                         selected: sort == mode) {
                                    sort = mode
                                }
                            }
                            BarButton(palette: palette, title: "Select",
                                      enabled: !papers.isEmpty) {
                                if let first = papers.first {
                                    selection = [first.id]
                                }
                            }
                        }
                    }

                    if scope == .trash, !papers.isEmpty {
                        BarButton(palette: palette, title: "Empty Trash",
                                  destructive: true, fullWidth: true) {
                            confirm = .emptyTrash
                        }
                    }
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 14)
            .padding(.bottom, 10)
            .background(palette.appBg)

            ScrollView {
            VStack(alignment: .leading, spacing: 12) {

                if isEmptyLibrary {
                    emptyLibrary
                } else if papers.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(emptyTitle)
                            .font(.app(16, weight: .semibold))
                            .foregroundColor(palette.text)
                        Text(emptyMessage)
                            .font(.app(14))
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
                        // Long-press selects (no context menu racing it);
                        // VoiceOver gets the same actions explicitly.
                        .accessibilityAction(named: "Select") {
                            toggle(paper.id)
                        }
                        .accessibilityAction(
                            named: paper.isTrashed
                                ? "Delete forever" : "Move to Trash") {
                            confirm = paper.isTrashed
                                ? .permanent([paper.id])
                                : .trash([paper.id])
                        }
                    }
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 4)
            .padding(.bottom, 28)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(palette.appBg)
        .onAppear { consumeSelectAll() }
        .onChange(of: startSelectAll) { _ in consumeSelectAll() }
        .onChange(of: scope) { _ in selection = [] }
        .onChange(of: query) { _ in pruneSelection() }
        .onChange(of: papers.map { $0.id }) { _ in pruneSelection() }
        .onChange(of: selection.isEmpty) { empty in
            onSelectionChange(!empty)
        }
        .alert(item: $confirm) { confirm in
            switch confirm {
            case .trash(let ids):
                return Alert(
                    title: Text(ids.count == 1
                        ? "Move \u{201C}\(title(of: ids[0]))\u{201D} to Trash?"
                        : "Move \(ids.count) papers to Trash?"),
                    message: Text("They leave the library but stay in Trash on this device, where they can be restored or deleted forever."),
                    primaryButton: .destructive(Text("Move to Trash")) {
                        store.moveToTrash(ids: ids)
                        selection.subtract(ids)
                        onTrashed(ids)
                    },
                    secondaryButton: .cancel())
            case .permanent(let ids):
                return Alert(
                    title: Text(ids.count == 1
                        ? "Delete \u{201C}\(title(of: ids[0]))\u{201D} forever?"
                        : "Delete \(ids.count) papers forever?"),
                    message: Text("This permanently deletes them from this device's library. This cannot be undone."),
                    primaryButton: .destructive(Text("Delete forever")) {
                        store.deletePermanently(ids: ids)
                        selection.subtract(ids)
                        onToast(ids.count == 1
                            ? "Deleted forever."
                            : "Deleted \(ids.count) papers forever.")
                    },
                    secondaryButton: .cancel())
            case .emptyTrash:
                let count = store.scopedPapers(.trash).count
                return Alert(
                    title: Text("Empty Trash?"),
                    message: Text("All \(count) \(count == 1 ? "paper" : "papers") in Trash will be permanently deleted from this device. This cannot be undone."),
                    primaryButton: .destructive(Text("Empty Trash")) {
                        let removed = store.emptyTrash()
                        selection = []
                        onToast(removed == 0
                            ? "Trash is already empty."
                            : "Permanently deleted \(removed) \(removed == 1 ? "paper" : "papers").")
                    },
                    secondaryButton: .cancel())
            }
        }
    }

    private var selectionBar: some View {
        let allSelected = !papers.isEmpty
            && papers.allSatisfy { selection.contains($0.id) }
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                IconButton(palette: palette, glyph: "✕",
                           label: "Clear selection") {
                    selection = []
                }
                Text("\(selection.count) selected")
                    .font(.app(16, weight: .bold))
                    .foregroundColor(palette.text)
                    .lineLimit(2)
                Spacer(minLength: 0)
            }
            HStack(spacing: 8) {
                BarButton(palette: palette,
                          title: allSelected ? "All selected ✓" : "Select all",
                          fullWidth: true, enabled: !allSelected) {
                    // Union with the current selection, never replace it.
                    selection.formUnion(papers.map { $0.id })
                }
                BarButton(palette: palette, title: "Deselect all",
                          fullWidth: true) {
                    selection = []
                }
            }
            if scope == .trash {
                HStack(spacing: 8) {
                    BarButton(palette: palette, title: "Restore",
                              fullWidth: true) {
                        let ids = Array(selection)
                        store.restore(ids: ids)
                        selection = []
                        onToast(ids.count == 1
                            ? "Restored from Trash."
                            : "Restored \(ids.count) papers from Trash.")
                    }
                    BarButton(palette: palette, title: "Delete forever",
                              destructive: true, fullWidth: true) {
                        confirm = .permanent(Array(selection))
                    }
                }
                BarButton(palette: palette, title: "Empty Trash",
                          destructive: true, fullWidth: true) {
                    confirm = .emptyTrash
                }
            } else {
                BarButton(palette: palette, title: "Move to Trash",
                          destructive: true, fullWidth: true) {
                    confirm = .trash(Array(selection))
                }
            }
        }
    }

    private func title(of id: String) -> String {
        store.paper(id: id)?.title ?? "this paper"
    }

    private func consumeSelectAll() {
        guard startSelectAll else { return }
        startSelectAll = false
        selection = Set(papers.map { $0.id })
    }

    private func pruneSelection() {
        let visible = Set(papers.map { $0.id })
        selection.formIntersection(visible)
    }

    private var emptyLibrary: some View {
        VStack(spacing: 14) {
            LogoBadge(palette: palette, size: 84)
                .padding(.top, 28)
            Text("Your library is empty")
                .font(.app(24, weight: .bold))
                .foregroundColor(palette.text)
                .multilineTextAlignment(.center)
            Text("Scholara is local-first. No account needed — your papers stay on your devices, sync is optional.")
                .font(.app(15))
                .foregroundColor(palette.textMuted)
                .multilineTextAlignment(.center)
            Button(action: onAdd) {
                Text("＋  Add by identifier")
                    .font(.app(16, weight: .semibold))
                    .foregroundColor(palette.onAccent)
                    .frame(maxWidth: .infinity, minHeight: 52)
                    .background(palette.accent)
                    .cornerRadius(10)
            }
            .buttonStyle(.plain)
            .padding(.top, 10)
            Button(action: onImport) {
                Text("Import library (BibTeX / RIS)")
                    .font(.app(16, weight: .semibold))
                    .foregroundColor(palette.text)
                    .frame(maxWidth: .infinity, minHeight: 52)
                    .background(palette.buttonBg)
                    .cornerRadius(10)
            }
            .buttonStyle(.plain)
            Button(action: onSync) {
                Text("Sync (not available yet)")
                    .font(.app(16, weight: .semibold))
                    .foregroundColor(palette.text)
                    .frame(maxWidth: .infinity, minHeight: 52)
                    .background(palette.buttonBg)
                    .cornerRadius(10)
            }
            .buttonStyle(.plain)
            Text("Tap ☰ any time for Collections, Tags and Reading Queue.")
                .font(.app(13))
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
        case .collection(let name):
            return "No papers filed in \u{201C}\(name)\u{201D} yet. Open a paper and use Filed in to add it."
        case .unfiled:
            return "Every paper is filed in a collection. Papers with no collection would appear here."
        case .tag(let name):
            return "No papers carry #\(name) yet."
        case .savedSearch:
            return "This saved search matches nothing right now."
        default:
            return "Add a paper with ＋ and it will appear in this list."
        }
    }
}

/// One paper card. The card body is a real button with a combined
/// VoiceOver label; the star is a separate sibling button so the two
/// never race. Long-press (only) starts/toggles multi-selection.
struct PaperCard: View {
    let palette: Palette
    let paper: Paper
    let selected: Bool
    let inSelection: Bool
    let selecting: Bool
    let onTap: () -> Void
    let onLongPress: () -> Void
    let onStar: () -> Void

    private var priorityLabel: String {
        paper.priority > 0
            ? "\(paper.readingStatus.label) · P\(paper.priority)"
            : paper.readingStatus.label
    }

    var body: some View {
        HStack(alignment: .top, spacing: 4) {
            Button(action: onTap) {
                VStack(alignment: .leading, spacing: 5) {
                    HStack(alignment: .top, spacing: 6) {
                        if selecting {
                            Text(inSelection ? "☑" : "☐")
                                .font(.app(24))
                                .foregroundColor(inSelection
                                                 ? palette.accent
                                                 : palette.textFaint)
                                .accessibilityHidden(true)
                        }
                        Text(paper.title)
                            .font(.app(16, weight: .bold))
                            .foregroundColor(palette.text)
                            .multilineTextAlignment(.leading)
                            .lineLimit(2)
                            .truncationMode(.tail)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if !paper.metaLine.isEmpty {
                        Text(paper.metaLine)
                            .font(.app(13))
                            .foregroundColor(palette.textMuted)
                            .lineLimit(2)
                            .truncationMode(.tail)
                    }
                    if !paper.venue.isEmpty {
                        Text(paper.venue)
                            .font(.app(13))
                            .foregroundColor(palette.textFaint)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                    HStack(spacing: 8) {
                        if !paper.tags.isEmpty {
                            ScrollView(.horizontal, showsIndicators: false) {
                                HStack(spacing: 6) {
                                    ForEach(paper.tags, id: \.self) { tag in
                                        TagPill(palette: palette,
                                                title: "#\(tag)")
                                    }
                                }
                            }
                        }
                        Spacer(minLength: 0)
                        Text(priorityLabel)
                            .font(.app(12))
                            .foregroundColor(paper.readingStatus == .read
                                             ? palette.textFaint
                                             : palette.tagText)
                            .lineLimit(2)
                            .multilineTextAlignment(.trailing)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(accessibilityText)
            .accessibilityAddTraits(inSelection ? [.isSelected] : [])
            .accessibilityHint(selecting
                ? "Double tap to toggle selection"
                : "Double tap to open details. Long press to select.")

            Button(action: onStar) {
                Text(paper.isFavorite ? "★" : "☆")
                    .font(.app(24))
                    .foregroundColor(paper.isFavorite
                                     ? palette.accent : palette.textFaint)
                    .frame(minWidth: 48, minHeight: 48)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(paper.isFavorite
                                ? "Unstar \(paper.title)"
                                : "Star \(paper.title)")
            .accessibilityAddTraits(paper.isFavorite ? [.isSelected] : [])
        }
        .padding(.leading, 14)
        .padding(.trailing, 4)
        .padding(.vertical, 10)
        .background(inSelection || selected ? palette.cardActiveBg : palette.cardBg)
        .cornerRadius(10)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(inSelection || selected ? palette.accent : palette.border,
                        lineWidth: inSelection || selected ? 1.5 : 1)
        )
        .contentShape(Rectangle())
        .simultaneousGesture(
            LongPressGesture(minimumDuration: 0.45)
                .onEnded { _ in onLongPress() }
        )
    }

    private var accessibilityText: String {
        var parts = [paper.title]
        if !paper.authorsLine.isEmpty { parts.append(paper.authorsLine) }
        if paper.year > 0 { parts.append(String(paper.year)) }
        if !paper.type.isEmpty { parts.append(paper.type) }
        if !paper.venue.isEmpty { parts.append(paper.venue) }
        parts.append(priorityLabel)
        if paper.isFavorite { parts.append("Starred") }
        if !paper.tags.isEmpty {
            parts.append("Tags: " + paper.tags.joined(separator: ", "))
        }
        return parts.joined(separator: ". ")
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
    var onSelectScope: (Scope) -> Void = { _ in }
    let onSync: () -> Void
    let onAddFeed: () -> Void
    let onAddCollection: () -> Void
    let onAddSavedSearch: () -> Void
    let onSettings: () -> Void
    var onRenameCollection: (String) -> Void = { _ in }
    var onDeleteCollection: (String) -> Void = { _ in }
    var onRenameSavedSearch: (SavedSearch) -> Void = { _ in }
    var onDeleteSavedSearch: (SavedSearch) -> Void = { _ in }

    private var palette: Palette { store.palette }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                HStack(spacing: 10) {
                    LogoBadge(palette: palette, size: 38)
                    VStack(alignment: .leading, spacing: 1) {
                        Text("Scholara")
                            .font(.app(17, weight: .bold))
                            .foregroundColor(palette.text)
                            .lineLimit(1)
                        Text("My Library · local-first")
                            .font(.app(12))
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
                        row(icon: "folder", title: name,
                            target: .collection(name),
                            count: countText(.collection(name)))
                            .contextMenu {
                                Button("Rename collection…") {
                                    onRenameCollection(name)
                                }
                                Button("Delete collection",
                                       role: .destructive) {
                                    onDeleteCollection(name)
                                }
                            }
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
                            .contextMenu {
                                Button("Rename saved search…") {
                                    onRenameSavedSearch(search)
                                }
                                Button("Delete saved search",
                                       role: .destructive) {
                                    onDeleteSavedSearch(search)
                                }
                            }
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
                                        onSelectScope(.tag(tag))
                                    } label: {
                                        TagPill(palette: palette, title: "#\(tag)")
                                            .frame(minHeight: 48)
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .accessibilityAddTraits(
                                        scope == .tag(tag) ? [.isSelected] : [])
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
                                .font(.app(15, weight: .semibold))
                                .foregroundColor(palette.text)
                            Text("Sync (not available yet) — use Backup to move your library")
                                .font(.app(13))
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
                        Image(systemName: "gearshape")
                            .font(.app(19))
                            .foregroundColor(palette.text)
                        Text("Settings")
                            .font(.app(15))
                            .foregroundColor(palette.text)
                        Spacer(minLength: 0)
                        Text("v\(ScholaraVersion.current)")
                            .font(.app(12))
                            .foregroundColor(palette.textFaint)
                    }
                    .frame(minHeight: 52)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 16)
            .padding(.top, topInset + 14)
            .padding(.bottom, bottomInset + 28)
        }
        .background(palette.panelBg)
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.app(14))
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
            onSelectScope(target)
        } label: {
            HStack(spacing: 10) {
                Image(systemName: icon)
                    .font(.app(20))
                    .foregroundColor(selected ? palette.text : palette.textMuted)
                    .frame(width: 28, height: 28)
                Text(title)
                    .font(.app(15, weight: selected ? .bold : .regular))
                    .foregroundColor(selected ? palette.text : palette.textMuted)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                if let count = count {
                    Text(count)
                        .font(.app(13))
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
        .accessibilityLabel(count.map { "\(title), \($0) papers" } ?? title)
        .accessibilityAddTraits(selected ? [.isSelected] : [])
    }
}
