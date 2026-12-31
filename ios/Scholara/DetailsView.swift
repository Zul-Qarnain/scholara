import SwiftUI
import UIKit

/// Screen 3: the desktop inspector as a full screen — Details/Edit, star,
/// abstract, reading status + priority, tags, related, citation with copy
/// buttons, notes, attachments, delete. Everything stacks in one scroll
/// view so nothing overlaps on a phone.
struct DetailsView: View {
    @ObservedObject var store: LibraryStore
    let paperId: String
    let onBack: () -> Void
    let onSelectPaper: (String) -> Void
    let onAttachPDF: () -> Void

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
    @State private var addingTag = false
    @State private var newTag = ""

    private var palette: Palette { store.palette }
    private var paper: Paper? { store.paper(id: paperId) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 10) {
                    Button(action: onBack) {
                        Text("‹")
                            .font(.system(size: 22, weight: .semibold))
                            .foregroundColor(palette.textMuted)
                            .padding(.horizontal, 4)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Back to library")
                    Text("Details")
                        .font(.system(size: 20, weight: .bold))
                        .foregroundColor(palette.text)
                    Spacer()
                    if paper != nil {
                        BarButton(palette: palette,
                                  title: editing ? "Done" : "Edit") {
                            if editing { saveEdits() }
                            editing.toggle()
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
            .padding(.vertical, 14)
        }
        .onAppear { loadDrafts() }
        .alert("Delete this paper?", isPresented: $confirmDelete) {
            Button("Cancel", role: .cancel) {}
            Button("Delete", role: .destructive) { deletePaper() }
        } message: {
            Text("It moves to Trash on this device and can be restored from there.")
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
                StyledTextField(palette: palette, placeholder: "Title",
                                text: $draftTitle)
                SectionLabel(palette: palette, title: "AUTHORS (SEMICOLON SEPARATED)")
                StyledTextField(palette: palette,
                                placeholder: "Example, Ada; Sample, Alan",
                                text: $draftAuthors)
                HStack(spacing: 10) {
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel(palette: palette, title: "YEAR")
                        StyledTextField(palette: palette, placeholder: "2024",
                                        text: $draftYear, autoCapitalize: false)
                    }
                    .frame(width: 100)
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel(palette: palette, title: "VENUE")
                        StyledTextField(palette: palette, placeholder: "Journal / publisher",
                                        text: $draftVenue)
                    }
                }
                SectionLabel(palette: palette, title: "DOI")
                StyledTextField(palette: palette, placeholder: "10.0000/example",
                                text: $draftDOI, mono: true, autoCapitalize: false)
            }
        } else {
            VStack(alignment: .leading, spacing: 5) {
                Text(paper.title)
                    .font(.system(size: 19, weight: .bold))
                    .foregroundColor(palette.text)
                if !paper.authorsLine.isEmpty {
                    Text(paper.authorsLine)
                        .font(.system(size: 14))
                        .foregroundColor(palette.textMuted)
                }
                Text(venueLine(paper))
                    .font(.system(size: 14))
                    .foregroundColor(palette.textMuted)
                if !paper.doi.isEmpty {
                    Text("DOI: \(paper.doi)")
                        .font(.system(size: 14))
                        .foregroundColor(palette.textMuted)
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
                .font(.system(size: 14, weight: .semibold))
                .foregroundColor(paper.isFavorite ? palette.accent : palette.text)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(palette.buttonBg)
                .cornerRadius(8)
        }
        .buttonStyle(.plain)

        if !paper.abstractText.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                SectionLabel(palette: palette, title: "ABSTRACT")
                Text(paper.abstractText)
                    .font(.system(size: 14))
                    .foregroundColor(palette.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }

        // Reading status + priority.
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "READING")
            HStack(spacing: 8) {
                ForEach(ReadingStatus.allCases, id: \.self) { status in
                    Button {
                        var updated = paper
                        updated.readingStatus = status
                        store.update(updated)
                    } label: {
                        Text(status.label)
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundColor(palette.text)
                            .padding(.horizontal, 14)
                            .padding(.vertical, 8)
                            .background(paper.readingStatus == status
                                        ? palette.cardActiveBg : palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                }
                Menu {
                    ForEach(1...3, id: \.self) { level in
                        Button("Priority \(level)") {
                            var updated = paper
                            updated.priority = level
                            store.update(updated)
                        }
                    }
                } label: {
                    Text("Priority \(paper.priority)")
                        .font(.system(size: 14))
                        .foregroundColor(palette.textMuted)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 8)
                }
            }
        }

        // Tags.
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "TAGS")
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(paper.tags, id: \.self) { tag in
                        TagPill(palette: palette, title: "#\(tag)")
                    }
                    Button {
                        addingTag = true
                    } label: {
                        Text("+ Add tag")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundColor(palette.tagText)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(palette.tagBg)
                            .cornerRadius(999)
                    }
                    .buttonStyle(.plain)
                }
            }
        }

        // Related (shared tags).
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "RELATED")
            let related = store.relatedPapers(to: paper)
            if related.isEmpty {
                Text("No related papers yet")
                    .font(.system(size: 14))
                    .foregroundColor(palette.textMuted)
            } else {
                ForEach(related) { other in
                    Button {
                        onSelectPaper(other.id)
                    } label: {
                        Text(other.title)
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundColor(palette.accent)
                            .multilineTextAlignment(.leading)
                    }
                    .buttonStyle(.plain)
                }
            }
        }

        // Citation.
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel(palette: palette, title: "CITATION")
            Text(paper.biblatex)
                .font(.system(size: 13, design: .monospaced))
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
                    copyButton("Copy citation", value: paper.citationText)
                    copyButton("Copy bibliography", value: paper.bibliographyText)
                    copyButton("Copy BibLaTeX", value: paper.biblatex)
                }
            }
            if let copiedLabel = copiedLabel {
                Text("\(copiedLabel) copied to the clipboard.")
                    .font(.system(size: 13))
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
                    .font(.system(size: 14))
                    .foregroundColor(palette.text)
                    .scrollContentBackground(.hidden)
                    .padding(6)
            }
            .frame(height: 92)
            .overlay(
                RoundedRectangle(cornerRadius: 10)
                    .stroke(palette.border, lineWidth: 1)
            )
            HStack {
                if noteSaved {
                    Text("Note saved on this device.")
                        .font(.system(size: 13))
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
                .font(.system(size: 14))
                .foregroundColor(palette.textMuted)
            HStack(spacing: 10) {
                if paper.isTrashed {
                    BarButton(palette: palette, title: "Restore") {
                        var updated = paper
                        updated.isTrashed = false
                        store.update(updated)
                        onBack()
                    }
                } else {
                    Button {
                        confirmDelete = true
                    } label: {
                        Text("Delete")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundColor(Color(hex: 0xf87171))
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                }
                Spacer()
                BarButton(palette: palette, title: "+ Attach PDF",
                          action: onAttachPDF)
            }
            .padding(.top, 4)
        }
    }

    private func venueLine(_ paper: Paper) -> String {
        paper.venue.isEmpty ? String(paper.year) : "\(paper.year) · \(paper.venue)"
    }

    private func copyButton(_ title: String, value: String) -> some View {
        Button {
            UIPasteboard.general.string = value
            copiedLabel = title.replacingOccurrences(of: "Copy ", with: "")
                .capitalized
        } label: {
            Text(title)
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(palette.text)
                .fixedSize()
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(palette.buttonBg)
                .cornerRadius(8)
        }
        .buttonStyle(.plain)
    }

    private func loadDrafts() {
        guard let paper = paper else { return }
        draftTitle = paper.title
        draftAuthors = paper.authors.joined(separator: "; ")
        draftYear = String(paper.year)
        draftVenue = paper.venue
        draftDOI = paper.doi
        noteDraft = paper.note
        noteSaved = false
        copiedLabel = nil
    }

    private func saveEdits() {
        guard var updated = paper else { return }
        let title = draftTitle.trimmingCharacters(in: .whitespaces)
        if !title.isEmpty { updated.title = title }
        updated.authors = draftAuthors
            .split(separator: ";")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        if let year = Int(draftYear.trimmingCharacters(in: .whitespaces)) {
            updated.year = year
        }
        updated.venue = draftVenue.trimmingCharacters(in: .whitespaces)
        updated.doi = draftDOI.trimmingCharacters(in: .whitespaces)
        store.update(updated)
    }

    private func addTag() {
        let tag = newTag.trimmingCharacters(in: .whitespaces)
            .replacingOccurrences(of: "#", with: "")
            .lowercased()
        newTag = ""
        guard !tag.isEmpty, var updated = paper,
              !updated.tags.contains(tag) else { return }
        updated.tags.append(tag)
        store.update(updated)
    }

    private func deletePaper() {
        guard var updated = paper else { return }
        updated.isTrashed = true
        store.update(updated)
        onBack()
    }
}
