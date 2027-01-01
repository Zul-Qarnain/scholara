import SwiftUI
import UIKit

/// Details, mobile v3 — inspector sections in one scroll view:
/// Details/Edit, star, abstract, reading status + priority, tags,
/// related, citation with copy buttons, notes, attachments, and
/// Delete to Trash / Restore / Delete forever. Same labels as Android.
struct DetailsView: View {
    @ObservedObject var store: LibraryStore
    let paperId: String
    let onBack: () -> Void
    let onSelectPaper: (String) -> Void
    let onAttachPDF: () -> Void
    /// Moved to Trash; host shows the Undo snackbar.
    var onTrashed: ([String]) -> Void = { _ in }
    var onToast: (String) -> Void = { _ in }
    /// One-shot (CI routing): delete confirmation once, then consumed.
    @Binding var startWithDeleteConfirm: Bool

    @State private var editing = false
    @State private var draftTitle = ""
    @State private var draftAuthors = ""
    @State private var draftYear = ""
    @State private var draftVenue = ""
    @State private var draftDOI = ""
    @State private var noteDraft = ""
    @State private var noteSaved = false
    @State private var copiedLabel: String? = nil
    @State private var confirmDelete = false
    @State private var confirmPermanent = false
    @State private var confirmDiscardBack = false
    @State private var pendingRelatedId: String? = nil
    @State private var addingTag = false
    @State private var newTag = ""
    @State private var tagMessage: String? = nil
    @State private var editError: String? = nil
    @State private var showCollections = false
    @ScaledMetric(relativeTo: .body) private var noteHeight: CGFloat = 92

    private var palette: Palette { store.palette }
    private var paper: Paper? { store.paper(id: paperId) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 10) {
                    IconButton(palette: palette, glyph: "‹",
                               label: "Back", action: requestBack)
                    Text("Details")
                        .font(.app(20, weight: .bold))
                        .foregroundColor(palette.text)
                        .lineLimit(2)
                    Spacer(minLength: 0)
                    if paper != nil {
                        if editing {
                            BarButton(palette: palette, title: "Cancel") {
                                loadDrafts()
                                editError = nil
                                editing = false
                            }
                            BarButton(palette: palette, title: "Save") {
                                if saveEdits() { editing = false }
                            }
                        } else {
                            BarButton(palette: palette, title: "Edit") {
                                loadDrafts()
                                editError = nil
                                editing = true
                            }
                        }
                    }
                }

                if let paper = paper {
                    content(paper)
                } else {
                    Text("This paper is no longer in the library.")
                        .foregroundColor(palette.textMuted)
                }
            }
            .padding(.horizontal, 14)
            .padding(.top, 14)
            .padding(.bottom, 32)
        }
        .scrollDismissesKeyboard(.interactively)
        .onAppear {
            loadDrafts()
            if startWithDeleteConfirm {
                startWithDeleteConfirm = false
                if paper?.isTrashed == false { confirmDelete = true }
            }
        }
        .onChange(of: noteDraft) { value in
            if value != paper?.note { noteSaved = false }
        }
        .alert("Move \u{201C}\(paper?.title ?? "this paper")\u{201D} to Trash?",
               isPresented: $confirmDelete) {
            Button("Cancel", role: .cancel) {}
            Button("Move to Trash", role: .destructive) { deletePaper() }
        } message: {
            Text("It leaves the library but stays in Trash on this device, where it can be restored or deleted forever.")
        }
        .alert("Delete \u{201C}\(paper?.title ?? "this paper")\u{201D} forever?",
               isPresented: $confirmPermanent) {
            Button("Cancel", role: .cancel) {}
            Button("Delete forever", role: .destructive) {
                let title = paper?.title ?? "Paper"
                store.deletePermanently(ids: [paperId])
                onToast("Deleted \u{201C}\(title)\u{201D} forever.")
                onBack()
            }
        } message: {
            Text("This permanently deletes it from this device's library. This cannot be undone.")
        }
        .alert("Discard unsaved changes?", isPresented: $confirmDiscardBack) {
            Button("Keep editing", role: .cancel) { pendingRelatedId = nil }
            Button("Discard changes", role: .destructive) {
                if let related = pendingRelatedId {
                    pendingRelatedId = nil
                    onSelectPaper(related)
                } else {
                    onBack()
                }
            }
        } message: {
            Text("You have unsaved edits or note changes for \u{201C}\(paper?.title ?? "this paper")\u{201D}.")
        }
        .sheet(isPresented: $showCollections) {
            CollectionsSheet(store: store, paperId: paperId) {
                showCollections = false
            }
        }
        .alert("Add tag", isPresented: $addingTag) {
            TextField("tag name", text: $newTag)
            Button("Cancel", role: .cancel) { newTag = "" }
            Button("Add") { addTag() }
        } message: {
            Text("Tags are stored with the paper on this device.")
        }
    }

    @ViewBuilder
    private func content(_ paper: Paper) -> some View {
        if editing {
            VStack(alignment: .leading, spacing: 10) {
                SectionLabel(palette: palette, title: "TITLE")
                StyledTextField(palette: palette, placeholder: "Title (required)",
                                text: $draftTitle, label: "Title")
                SectionLabel(palette: palette, title: "AUTHORS (SEMICOLON SEPARATED)")
                StyledTextField(palette: palette,
                                placeholder: "Example, Ada; Sample, Alan",
                                text: $draftAuthors, label: "Authors")
                HStack(alignment: .top, spacing: 10) {
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel(palette: palette, title: "YEAR")
                        StyledTextField(palette: palette, placeholder: "Blank if unknown",
                                        text: $draftYear, autoCapitalize: false,
                                        label: "Year", keyboard: .numberPad)
                    }
                    .frame(minWidth: 110, maxWidth: 150)
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel(palette: palette, title: "VENUE")
                        StyledTextField(palette: palette, placeholder: "Journal / publisher",
                                        text: $draftVenue, label: "Venue")
                    }
                }
                SectionLabel(palette: palette, title: "DOI")
                StyledTextField(palette: palette, placeholder: "10.0000/example",
                                text: $draftDOI, mono: true, autoCapitalize: false,
                                label: "DOI", keyboard: .URL)
                if let editError = editError {
                    Text(editError)
                        .font(.app(13, weight: .semibold))
                        .foregroundColor(Color(hex: 0xf87171))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        } else {
            VStack(alignment: .leading, spacing: 5) {
                Text(paper.title)
                    .font(.app(19, weight: .bold))
                    .foregroundColor(palette.text)
                if !paper.authorsLine.isEmpty {
                    Text(paper.authorsLine)
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                }
                Text(venueLine(paper))
                    .font(.app(14))
                    .foregroundColor(palette.textMuted)
                if paper.isTrashed {
                    Text("In Trash")
                        .font(.app(13, weight: .bold))
                        .foregroundColor(Color(hex: 0xf87171))
                }
                if !paper.doi.isEmpty {
                    Text("DOI: \(paper.doi)")
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                        .textSelection(.enabled)
                }
                if let arxiv = arxivId(paper) {
                    Text("arXiv: \(arxiv)")
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                        .textSelection(.enabled)
                }
                if let isbn = isbn(paper) {
                    Text("ISBN: \(isbn)")
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                        .textSelection(.enabled)
                }
                if let pmid = pmid(paper) {
                    Text("PMID: \(pmid)")
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                        .textSelection(.enabled)
                }
            }
        }

        // Star toggle.
        Button {
            var updated = paper
            updated.isFavorite.toggle()
            store.update(updated)
        } label: {
            Text(paper.isFavorite ? "★ Starred" : "☆ Star")
                .font(.app(14, weight: .semibold))
                .foregroundColor(paper.isFavorite ? palette.accent : palette.text)
                .padding(.horizontal, 14)
                .frame(minHeight: 48)
                .background(palette.buttonBg)
                .cornerRadius(8)
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(paper.isFavorite ? [.isSelected] : [])

        VStack(alignment: .leading, spacing: 6) {
            SectionLabel(palette: palette, title: "ABSTRACT")
            Text(paper.abstractText.isEmpty
                 ? "No abstract recorded." : paper.abstractText)
                .font(.app(14))
                .foregroundColor(paper.abstractText.isEmpty
                                 ? palette.textFaint : palette.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }

        // Reading status + priority.
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "READING")
            ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(ReadingStatus.allCases, id: \.self) { status in
                    Button {
                        var updated = paper
                        updated.readingStatus = status
                        store.update(updated)
                    } label: {
                        Text(status.label)
                            .font(.app(14, weight: .semibold))
                            .foregroundColor(palette.text)
                            .padding(.horizontal, 14)
                            .padding(.vertical, 6)
                            .frame(minHeight: 48)
                            .background(paper.readingStatus == status
                                        ? palette.cardActiveBg : palette.buttonBg)
                            .cornerRadius(8)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(
                        paper.readingStatus == status ? [.isSelected] : [])
                }
                Menu {
                    Button {
                        var updated = paper
                        updated.priority = 0
                        store.update(updated)
                    } label: {
                        Label("No priority (clear)",
                              systemImage: paper.priority == 0
                                  ? "checkmark" : "circle")
                    }
                    ForEach(1...3, id: \.self) { level in
                        Button {
                            var updated = paper
                            updated.priority = level
                            store.update(updated)
                        } label: {
                            Label("Priority \(level)",
                                  systemImage: paper.priority == level
                                      ? "checkmark" : "circle")
                        }
                    }
                } label: {
                    Text(paper.priority > 0
                         ? "Priority P\(paper.priority)" : "Priority: none")
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .frame(minHeight: 48)
                        .background(palette.buttonBg)
                        .cornerRadius(8)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel("Priority")
            }
            }
        }

        // Filed in (collections assignment).
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "FILED IN")
            if paper.collections.isEmpty {
                Text("Not filed in any collection (Unfiled).")
                    .font(.app(14))
                    .foregroundColor(palette.textMuted)
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(paper.collections, id: \.self) { name in
                            HStack(spacing: 2) {
                                Text(name)
                                    .font(.app(13, weight: .medium))
                                    .foregroundColor(palette.tagText)
                                    .lineLimit(2)
                                Button {
                                    store.setPaperCollections(
                                        id: paper.id,
                                        collections: paper.collections
                                            .filter { $0 != name })
                                } label: {
                                    Text("✕")
                                        .font(.app(14, weight: .bold))
                                        .foregroundColor(palette.tagText)
                                        .frame(minWidth: 48, minHeight: 48)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel(
                                    "Remove from collection \(name)")
                            }
                            .padding(.leading, 12)
                            .background(palette.tagBg)
                            .cornerRadius(999)
                        }
                    }
                }
            }
            BarButton(palette: palette, title: "Add to collection…") {
                showCollections = true
            }
        }

        // Tags.
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "TAGS")
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(paper.tags, id: \.self) { tag in
                        HStack(spacing: 2) {
                            Text("#\(tag)")
                                .font(.app(13, weight: .medium))
                                .foregroundColor(palette.tagText)
                                .lineLimit(2)
                            Button {
                                var updated = paper
                                updated.tags.removeAll { $0 == tag }
                                store.update(updated)
                            } label: {
                                Text("✕")
                                    .font(.app(14, weight: .bold))
                                    .foregroundColor(palette.tagText)
                                    .frame(minWidth: 48, minHeight: 48)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Remove tag \(tag)")
                        }
                        .padding(.leading, 12)
                        .background(palette.tagBg)
                        .cornerRadius(999)
                    }
                    Button {
                        addingTag = true
                    } label: {
                        Text("+ Add tag")
                            .font(.app(13, weight: .medium))
                            .foregroundColor(palette.tagText)
                            .padding(.horizontal, 14)
                            .frame(minHeight: 48)
                            .background(palette.tagBg)
                            .cornerRadius(999)
                    }
                    .buttonStyle(.plain)
                }
            }
            if let tagMessage = tagMessage {
                Text(tagMessage)
                    .font(.app(13))
                    .foregroundColor(Color(hex: 0xf87171))
            }
        }

        // Related (shared tags).
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "RELATED")
            let related = Array(store.relatedPapers(to: paper).prefix(10))
            if related.isEmpty {
                Text("No related papers yet")
                    .font(.app(14))
                    .foregroundColor(palette.textMuted)
            } else {
                ForEach(related) { other in
                    Button {
                        requestRelated(other.id)
                    } label: {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(other.title)
                                .font(.app(14, weight: .semibold))
                                .foregroundColor(palette.accent)
                                .multilineTextAlignment(.leading)
                            Text([other.authorsLine,
                                  other.year > 0 ? String(other.year) : ""]
                                    .filter { !$0.isEmpty }
                                    .joined(separator: " · "))
                                .font(.app(13))
                                .foregroundColor(palette.textMuted)
                                .multilineTextAlignment(.leading)
                        }
                        .frame(maxWidth: .infinity, minHeight: 48,
                               alignment: .leading)
                        .padding(.vertical, 6)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        }

        // Citation.
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "CITATION")
            Text(paper.biblatex)
                .font(.app(13, design: .monospaced))
                .foregroundColor(palette.text)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
                .background(palette.codeBg)
                .cornerRadius(10)
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .stroke(palette.border, lineWidth: 1)
                )
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    copyButton("Copy citation", feedback: "Citation",
                               value: paper.citationText)
                    copyButton("Copy bibliography", feedback: "Bibliography",
                               value: paper.bibliographyText)
                    copyButton("Copy BibLaTeX", feedback: "BibLaTeX",
                               value: paper.biblatex)
                }
            }
            if let copiedLabel = copiedLabel {
                Text("\(copiedLabel) copied to the clipboard.")
                    .font(.app(13))
                    .foregroundColor(palette.accent)
            }
        }

        // Notes.
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "NOTES")
            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 10)
                    .fill(palette.codeBg)
                TextEditor(text: $noteDraft)
                    .font(.app(14))
                    .foregroundColor(palette.text)
                    .scrollContentBackground(.hidden)
                    .padding(6)
                    .accessibilityLabel("Note")
            }
            .frame(minHeight: noteHeight)
            .overlay(
                RoundedRectangle(cornerRadius: 10)
                    .stroke(palette.border, lineWidth: 1)
            )
            HStack {
                if noteSaved {
                    Text("Note saved on this device.")
                        .font(.app(13))
                        .foregroundColor(palette.accent)
                }
                Spacer()
                BarButton(palette: palette, title: "Save note") {
                    var updated = paper
                    updated.note = noteDraft
                    store.update(updated)
                    noteSaved = true
                }
            }
        }

        // Attachments + delete/restore, on their own row so they never
        // overlap the notes above (the design mock overlapped here).
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "ATTACHMENTS")
            Text("No attachments yet")
                .font(.app(14))
                .foregroundColor(palette.textMuted)
            VStack(alignment: .leading, spacing: 10) {
                if paper.isTrashed {
                    BarButton(palette: palette, title: "Restore from Trash",
                              fullWidth: true) {
                        store.restore(ids: [paper.id])
                        onToast("Restored \u{201C}\(paper.title)\u{201D} from Trash.")
                        onBack()
                    }
                    BarButton(palette: palette, title: "Delete forever",
                              destructive: true, fullWidth: true) {
                        confirmPermanent = true
                    }
                } else {
                    BarButton(palette: palette, title: "Delete",
                              destructive: true, fullWidth: true) {
                        confirmDelete = true
                    }
                }
                BarButton(palette: palette,
                          title: "Attach PDF (not available yet)",
                          fullWidth: true, action: onAttachPDF)
            }
            .padding(.top, 4)
        }
    }

    private func venueLine(_ paper: Paper) -> String {
        let parts = [paper.year > 0 ? String(paper.year) : "", paper.venue,
                     paper.type].filter { !$0.isEmpty }
        return parts.joined(separator: " · ")
    }

    private func copyButton(_ title: String, feedback: String,
                            value: String) -> some View {
        Button {
            UIPasteboard.general.string = value
            copiedLabel = feedback
        } label: {
            Text(title)
                .font(.app(13, weight: .semibold))
                .foregroundColor(palette.text)
                .fixedSize()
                .padding(.horizontal, 14)
                .frame(minHeight: 48)
                .background(palette.buttonBg)
                .cornerRadius(8)
        }
        .buttonStyle(.plain)
    }

    private func loadDrafts() {
        guard let paper = paper else { return }
        draftTitle = paper.title
        draftAuthors = paper.authors.joined(separator: "; ")
        draftYear = paper.year > 0 ? String(paper.year) : ""
        draftVenue = paper.venue
        draftDOI = paper.doi
        noteDraft = paper.note
        noteSaved = false
        copiedLabel = nil
    }

    private var isDirty: Bool {
        guard let paper = paper else { return false }
        if noteDraft != paper.note { return true }
        guard editing else { return false }
        return draftTitle != paper.title
            || draftAuthors != paper.authors.joined(separator: "; ")
            || draftYear != (paper.year > 0 ? String(paper.year) : "")
            || draftVenue != paper.venue
            || draftDOI != paper.doi
    }

    private func requestBack() {
        if isDirty {
            pendingRelatedId = nil
            confirmDiscardBack = true
        } else {
            onBack()
        }
    }

    private func requestRelated(_ id: String) {
        if isDirty {
            pendingRelatedId = id
            confirmDiscardBack = true
        } else {
            onSelectPaper(id)
        }
    }

    private func arxivId(_ paper: Paper) -> String? {
        if let id = IdentifierValidator.arxivId(fromDoi: paper.doi) {
            return id
        }
        if let range = paper.url.range(of: "arxiv.org/abs/") {
            let id = String(paper.url[range.upperBound...])
            return id.isEmpty ? nil : id
        }
        return nil
    }

    private func isbn(_ paper: Paper) -> String? {
        for marker in ["openlibrary.org/isbn/", "isbn/"] {
            if let range = paper.url.range(of: marker) {
                let value = String(paper.url[range.upperBound...])
                    .split(separator: "/").first.map(String.init) ?? ""
                if !value.isEmpty { return value }
            }
        }
        return nil
    }

    private func pmid(_ paper: Paper) -> String? {
        guard let range = paper.url.range(of: "pubmed.ncbi.nlm.nih.gov/")
        else { return nil }
        let value = String(paper.url[range.upperBound...])
            .filter { $0.isNumber }
        return value.isEmpty ? nil : value
    }

    @discardableResult
    private func saveEdits() -> Bool {
        guard var updated = paper else { return false }
        let title = draftTitle.trimmingCharacters(in: .whitespaces)
        guard !title.isEmpty else {
            editError = "A title is required — the paper was not changed."
            return false
        }
        let yearText = draftYear.trimmingCharacters(in: .whitespaces)
        var yearValue = 0
        if !yearText.isEmpty {
            guard let parsed = Int(yearText), (1000...2100).contains(parsed)
            else {
                editError = "Year must be blank (unknown) or a year like 2024."
                return false
            }
            yearValue = parsed
        }
        let doiText = IdentifierValidator.normalised(draftDOI)
        if !doiText.isEmpty {
            guard IdentifierValidator.kind(of: doiText) == .doi else {
                editError = "That DOI doesn't look valid (expected 10.xxxx/…)."
                return false
            }
            if let duplicate = store.findDuplicate(kind: .doi, value: doiText),
               duplicate.id != paperId {
                editError = "Already in your library: \u{201C}\(duplicate.title)\u{201D}. No change was saved."
                return false
            }
        }
        editError = nil
        updated.title = title
        updated.authors = draftAuthors
            .split(separator: ";")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        updated.year = yearValue
        updated.venue = draftVenue.trimmingCharacters(in: .whitespaces)
        // Keep the canonical URL in step with the DOI, without
        // destroying an ISBN/PMID URL when only the DOI is cleared.
        let urlWasDoiDerived = updated.url.contains("doi.org/")
            || updated.url.contains("arxiv.org/")
        if doiText.isEmpty {
            if urlWasDoiDerived { updated.url = "" }
        } else if updated.url.isEmpty || urlWasDoiDerived
                    || doiText != updated.doi {
            updated.url = "https://doi.org/\(doiText)"
        }
        updated.doi = doiText
        store.update(updated)
        return true
    }

    static func normalisedTag(_ raw: String) -> String {
        var tag = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        while tag.hasPrefix("#") { tag.removeFirst() }
        return tag.trimmingCharacters(in: .whitespaces).lowercased()
    }

    private func addTag() {
        let tag = Self.normalisedTag(newTag)
        newTag = ""
        guard var updated = paper else { return }
        guard !tag.isEmpty else {
            tagMessage = "Enter a tag name first."
            return
        }
        guard !updated.tags.contains(where: {
            $0.lowercased() == tag
        }) else {
            tagMessage = "#\(tag) is already on this paper."
            return
        }
        tagMessage = nil
        updated.tags.append(tag)
        store.update(updated)
    }

    private func deletePaper() {
        store.moveToTrash(ids: [paperId])
        onTrashed([paperId])
        onBack()
    }
}

/// Toggle this paper's collections, or create one and file it there.
struct CollectionsSheet: View {
    @ObservedObject var store: LibraryStore
    let paperId: String
    let onClose: () -> Void

    @State private var newName = ""
    @State private var message: String? = nil

    private var palette: Palette { store.palette }
    private var paper: Paper? { store.paper(id: paperId) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 6) {
                    Text("Filed in")
                        .font(.app(19, weight: .bold))
                        .foregroundColor(palette.text)
                    Spacer(minLength: 0)
                    IconButton(palette: palette, glyph: "✕",
                               label: "Close", action: onClose)
                }
                if let paper = paper {
                    Text(paper.title)
                        .font(.app(14))
                        .foregroundColor(palette.textMuted)
                    if store.collectionNames.isEmpty {
                        Text("No collections yet — create one below.")
                            .font(.app(14))
                            .foregroundColor(palette.textMuted)
                    }
                    ForEach(store.collectionNames, id: \.self) { name in
                        let filed = paper.collections.contains(name)
                        Button {
                            var next = paper.collections
                            if filed {
                                next.removeAll { $0 == name }
                            } else {
                                next.append(name)
                            }
                            store.setPaperCollections(id: paper.id,
                                                      collections: next)
                        } label: {
                            HStack(spacing: 10) {
                                Text(filed ? "☑" : "☐")
                                    .font(.app(22))
                                    .foregroundColor(filed
                                                     ? palette.accent
                                                     : palette.textFaint)
                                Text(name)
                                    .font(.app(15,
                                               weight: filed ? .bold : .regular))
                                    .foregroundColor(palette.text)
                                    .lineLimit(2)
                                    .multilineTextAlignment(.leading)
                                Spacer(minLength: 0)
                            }
                            .frame(maxWidth: .infinity, minHeight: 52)
                            .padding(.horizontal, 12)
                            .background(filed ? palette.cardActiveBg
                                              : palette.cardBg)
                            .cornerRadius(10)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(filed ? [.isSelected] : [])
                    }
                }
                SectionLabel(palette: palette, title: "NEW COLLECTION")
                StyledTextField(palette: palette,
                                placeholder: "Collection name",
                                text: $newName, label: "New collection name")
                if let message = message {
                    Text(message)
                        .font(.app(13))
                        .foregroundColor(Color(hex: 0xf87171))
                }
                AccentButton(palette: palette,
                             title: "Create and file here",
                             fullWidth: true) {
                    let name = newName.trimmingCharacters(in: .whitespaces)
                    guard !name.isEmpty else {
                        message = "Enter a collection name first."
                        return
                    }
                    guard !store.collectionNames.contains(where: {
                        $0.lowercased() == name.lowercased()
                    }) else {
                        message = "\u{201C}\(name)\u{201D} already exists — tick it above."
                        return
                    }
                    store.addCollection(named: name)
                    if let paper = paper {
                        store.setPaperCollections(
                            id: paper.id,
                            collections: paper.collections + [name])
                    }
                    newName = ""
                    message = nil
                }
                BarButton(palette: palette, title: "Done", fullWidth: true,
                          action: onClose)
            }
            .padding(16)
            .padding(.bottom, 24)
        }
        .background(palette.appBg)
        .scrollDismissesKeyboard(.interactively)
    }
}
