# Changelog fragments

A fragment is a file `changelog.d/<topic>.md` that adds curated release notes. Use a fragment when a release needs a `## Highlights` summary at the top of the notes, or when a release has enough breaking changes (such as an IR wire transition) that users need a concise summary in `## Compatibility` above the per-pull-request list. Ordinary per-PR breaking changes belong in the pull request description's `## Breaking change` section.

`scripts/release-notes.py` takes only the fragments that a release adds after the previous release tag, sorted by file name. A fragment that an earlier release already took stays out of the notes, also when it is edited.

```markdown
### Highlights

Short paragraph or bullets describing the main changes.

- Bullet with a continuation
  on the next line.
  - Nested bullet.

#### Subheading

More detail or a fenced code block.

### Breaking

- One statement for a user of the previous release.
  An indented line continues the bullet.
```

Sections under `### Highlights` (or `### Highlight`, case-insensitive) render as `## Highlights` at the top of the release notes. The parser copies Markdown up to the next heading of the same or higher level outside fenced code blocks: bullets with indented continuations, nested bullets, paragraphs, `####` subheadings, and fenced code blocks. HTML comments are removed before parsing, and consecutive blank lines outside code fences collapse to one blank line. An unclosed code fence is closed at the end of the fragment.

Bullet lines under `### Breaking` (or `### Breaking change(s)`, case-insensitive) go to `## Compatibility`, after the IR version line. An indented line continues the preceding bullet; prose and other headings stay out. Subheadings inside `### Highlights` and headings inside fenced code blocks are ignored when extracting breaking notes.

Pull requests' `## Breaking change` lines are collected in a collapsed `<details>` list when fragments supply `### Breaking` notes or when there are more than 10 per-pull-request entries. Otherwise they appear inline under `## Compatibility`. When the per-pull-request list is collapsed without curated `### Breaking` notes, any IR version line stays visible above the `<details>` block.

Other headings (such as `### Added`, `### Changed`, and `### Fixed`), prose outside `### Highlights`, and HTML comments stay out of the notes. Write what changes for the user and what the user does. Name no pull request, branch, or internal tool.
