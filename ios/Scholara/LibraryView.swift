import SwiftUI

/// Screen 1: the library list, identical to desktop/Android — scope chip,
/// "Library · N papers", sort chips, and desktop cards (selected card gets
/// the accent border).
struct LibraryView: View {
    @ObservedObject var store: LibraryStore
    @Binding var scope: Scope
    @Binding var sort: SortMode
    let query: String
    let selectedId: String?
    let onOpenSidebar: () -> Void
    let onSelectPaper: (String) -> Void

    private var palette: Palette { store.palette }
    private var papers: [Paper] {
        store.visiblePapers(scope: scope, query: query, sort: sort)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                // Scope chip; tapping it opens the sidebar drawer.
                Button(action: onOpenSidebar) {
                    Text(scope.label)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(palette.text)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 7)
                        .background(palette.buttonBg)
                        .cornerRadius(8)
                }
                .buttonStyle(.plain)

                // Header + sort, horizontally scrollable on narrow phones
                // exactly as the design clips/scrolls the last chip.
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        Text("\(scope.label) · \(papers.count) \(papers.count == 1 ? "paper" : "papers")")
                            .font(.system(size: 19, weight: .bold))
                            .foregroundColor(palette.text)
                            .fixedSize()
                        Text("Sort")
                            .font(.system(size: 13))
                            .foregroundColor(palette.textFaint)
                        ForEach(SortMode.allCases, id: \.self) { mode in
                            Button {
                                sort = mode
                            } label: {
                                Text(mode.label)
                                    .font(.system(size: 13, weight: .semibold))
                                    .foregroundColor(palette.text)
                                    .fixedSize()
                                    .padding(.horizontal, 11)
                                    .padding(.vertical, 7)
                                    .background(sort == mode ? palette.cardActiveBg
                                                              : palette.buttonBg)
                                    .cornerRadius(8)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }

                if papers.isEmpty {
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
                        Button {
                            onSelectPaper(paper.id)
                        } label: {
                            PaperCard(palette: palette, paper: paper,
                                      selected: paper.id == selectedId)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 14)
        }
    }

    private var emptyTitle: String {
        if !query.trimmingCharacters(in: .whitespaces).isEmpty {
            return "No papers match"
        }
        switch scope {
        case .favorites: return "No favorites yet"
        case .trash: return "Trash is empty"
        case .readingQueue: return "Reading queue is empty"
        case .duplicates: return "No duplicates"
        default: return "Nothing here yet"
        }
    }

    private var emptyMessage: String {
        if !query.trimmingCharacters(in: .whitespaces).isEmpty {
            return "Try a different search — titles, authors and tags are searched."
        }
        switch scope {
        case .favorites:
            return "Star a paper in its details and it will show up here."
        case .trash:
            return "Deleted papers land here and can be restored."
        case .readingQueue:
            return "Papers marked Reading in their details queue up here."
        case .duplicates:
            return "Papers sharing a DOI would be listed here for merging."
        default:
            return "Add a paper with + Add and it will appear in this list."
        }
    }
}

/// One desktop library card.
struct PaperCard: View {
    let palette: Palette
    let paper: Paper
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .top, spacing: 6) {
                Text(paper.title)
                    .font(.system(size: 16, weight: .bold))
                    .foregroundColor(palette.text)
                    .multilineTextAlignment(.leading)
                if paper.isFavorite {
                    Text("★")
                        .font(.system(size: 14))
                        .foregroundColor(palette.accent)
                }
            }
            Text(paper.metaLine)
                .font(.system(size: 13))
                .foregroundColor(palette.textMuted)
                .multilineTextAlignment(.leading)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .background(selected ? palette.cardActiveBg.opacity(0.45) : palette.cardBg)
        .cornerRadius(10)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(selected ? palette.accent : palette.border,
                        lineWidth: selected ? 1.5 : 1)
        )
    }
}

// MARK: - Sidebar drawer (screen 2)

/// The desktop sidebar as a drawer over the library: LIBRARY scopes with
/// counts, COLLECTIONS, SAVED SEARCHES, FEEDS, TAGS and GROUP.
struct SidebarView: View {
    @ObservedObject var store: LibraryStore
    @Binding var scope: Scope
    let onClose: () -> Void
    let onSync: () -> Void
    let onAddFeed: () -> Void
    let onAddCollection: () -> Void
    let onAddSavedSearch: () -> Void

    private var palette: Palette { store.palette }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                HStack(spacing: 10) {
                    LogoBadge(palette: palette, size: 34)
                    VStack(alignment: .leading, spacing: 1) {
                        Text("Scholara")
                            .font(.system(size: 16, weight: .bold))
                            .foregroundColor(palette.text)
                        Text("v0.1.0-alpha.8 · local-first · \(store.themeId.label)")
                            .font(.system(size: 10))
                            .foregroundColor(palette.textMuted)
                    }
                    Spacer()
                }

                VStack(alignment: .leading, spacing: 4) {
                    SectionLabel(palette: palette, title: "LIBRARY")
                    row(icon: "books.vertical", title: "All Papers", target: .all,
                        count: countText(.all))
                    row(icon: "star", title: "Favorites", target: .favorites,
                        count: countText(.favorites))
                    row(icon: "tray", title: "Unfiled", target: .unfiled,
                        count: countText(.unfiled))
                    row(icon: "trash", title: "Trash", target: .trash,
                        count: countText(.trash))
                    row(icon: "list.bullet", title: "Reading Queue", target: .readingQueue,
                        count: countText(.readingQueue))
                    row(icon: "doc.on.doc", title: "Duplicates", target: .duplicates,
                        count: store.scopedPapers(.duplicates).isEmpty
                            ? "—" : countText(.duplicates))
                }

                VStack(alignment: .leading, spacing: 4) {
                    sectionHeader("COLLECTIONS", action: onAddCollection)
                    ForEach(store.collections, id: \.self) { name in
                        row(icon: "chevron.right", title: name, target: .collection(name),
                            count: countText(.collection(name)))
                    }
                }

                VStack(alignment: .leading, spacing: 4) {
                    sectionHeader("SAVED SEARCHES", action: onAddSavedSearch)
                    ForEach(store.savedSearches) { search in
                        row(icon: "magnifyingglass", title: search.name,
                            target: .savedSearch(search.name),
                            count: countText(.savedSearch(search.name)))
                    }
                }

                VStack(alignment: .leading, spacing: 4) {
                    sectionHeader("FEEDS", action: onAddFeed)
                    row(icon: "antenna.radiowaves.left.and.right", title: "Example Journal Feed", target: .feed,
                        count: nil)
                }

                VStack(alignment: .leading, spacing: 8) {
                    SectionLabel(palette: palette, title: "TAGS")
                    // Simple wrapping row of tag pills (few tags by design).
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
                        .frame(maxWidth: .infinity, alignment: .leading)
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
            }
            .padding(16)
            .padding(.top, 44)
        }
        .background(palette.panelBg)
    }

    private func countText(_ target: Scope) -> String {
        String(store.scopedPapers(target).count)
    }

    private func sectionHeader(_ title: String, action: @escaping () -> Void) -> some View {
        HStack {
            SectionLabel(palette: palette, title: title)
            Spacer()
            Button(action: action) {
                Text("+")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundColor(palette.textMuted)
                    .padding(.horizontal, 6)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Add to \(title.lowercased())")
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
                    .font(.system(size: 13))
                    .foregroundColor(palette.textMuted)
                    .frame(width: 18)
                Text(title)
                    .font(.system(size: 15, weight: selected ? .bold : .regular))
                    .foregroundColor(selected ? palette.text : palette.textMuted)
                Spacer()
                if let count = count {
                    Text(count)
                        .font(.system(size: 13))
                        .foregroundColor(palette.textFaint)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(selected ? palette.cardActiveBg : Color.clear)
            .cornerRadius(8)
        }
        .buttonStyle(.plain)
    }
}
