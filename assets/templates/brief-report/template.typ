// MarkType Builtin Template: Brief Report
#let F-SANS = mt-font-sans
#let F-SERIF = mt-font-serif
#let F-MONO = mt-font-mono
#let F-EMPH = mt-font-emph-sans

#let C-PAPER = if mt-print { white } else { mt-color("#FCFDFB") }
#let C-CARD = mt-color("#EFF6F4")
#let C-INK = mt-color("#182E30")
#let C-MUTED = mt-color("#506463")
#let C-FAINT = mt-color("#CBDDD9")
#let C-ACCENT = mt-color("#11665F")
#let C-TINT = mt-color("#E1F1EB")
#let C-PALE = mt-color("#F1F6F5")
#let C-JADE = mt-color("#359E89")
#let C-MINT = mt-color("#9FDAC5")

#let doc-title = "{{DOC_TITLE}}"
#let doc-subtitle = "{{DOC_SUBTITLE}}"
#let doc-author = "{{DOC_AUTHOR}}"
#let doc-date = "{{DOC_DATE}}"
#let doc-version = "{{DOC_VERSION}}"
#let doc-org = "{{DOC_ORG}}"
#let doc-status = "{{DOC_STATUS}}"
#let show-cover = {{SHOW_COVER}}
#let show-toc = {{SHOW_TOC}}
#let toc-depth = {{TOC_DEPTH}}

#let mt-task(checked) = mt-checkbox(checked, accent: C-ACCENT, border: mt-color("#9AA6A3"))

// Repeat the same quarter-circle motif on the masthead and optional cover.
#let canopy(w, h) = {
  let u = calc.min(w / 5, h / 2)
  let cells = (
    (C-PAPER, C-ACCENT, 1), (C-ACCENT, C-JADE, 3), (C-PAPER, C-MINT, 1),
    (C-MINT, C-ACCENT, 0), (C-PAPER, C-JADE, 0),
    (C-JADE, C-MINT, 3), (C-PAPER, C-ACCENT, 2), (C-JADE, C-INK, 1),
    (C-PAPER, C-JADE, 3), (C-MINT, C-ACCENT, 2),
  )
  for (i, tile) in cells.enumerate() {
    let (base, ink, corner) = tile
    let dx = (w - 5 * u) / 2 + calc.rem(i, 5) * u
    let dy = (h - 2 * u) / 2 + calc.floor(i / 5) * u
    place(top + left, dx: dx, dy: dy, block(
      width: u, height: u, clip: true, fill: if mt-print { white } else { base },
      place(top + left, dx: if corner in (0, 3) { -u } else { 0pt },
        dy: if corner in (0, 1) { -u } else { 0pt },
        circle(radius: u, fill: if mt-print { none } else { ink },
          stroke: if mt-print { calc.min(2pt, u/6) + C-ACCENT })),
    ))
  }
}
#let byline = (mt-document-id, doc-org, doc-author).filter(s => s != "").join("  ·  ")
#let edition = (doc-version, doc-status, doc-date).filter(s => s != "").join("  ·  ")

#set document(title: doc-title, author: mt-authors(doc-author))
#set page(
  paper: mt-paper,
  fill: C-PAPER,
  margin: mt-page-margin,
  binding: if mt-duplex { left } else { auto },
  header: context {
    if mt-page-role() == "body" and mt-header not in ("auto", "none") {
      set text(font: F-SANS, size: 8.2pt, fill: C-MUTED)
      mt-running-head(doc-title, doc-date, "body")
    }
  },
  footer: context {
    if mt-page-role() != "cover" and (mt-page-numbers == true or counter(page).final().first() > 1) {
      set text(font: F-SANS, size: 8.2pt, fill: C-MUTED)
      block(width: 100%, stroke: (top: 0.5pt + C-FAINT), inset: (top: 6pt),
        grid(columns: (1fr, auto), column-gutter: 12pt,
          if mt-header == "auto" { mt-clamp-line(doc-title) }, mt-page-number()))
    }
  },
)

#set text(font: F-SANS, size: 10.3pt, fill: C-INK, lang: "{{DOC_LANG}}")
#set par(leading: mt-density(0.78em), spacing: mt-density(0.86em), justify: false)
#set heading(numbering: none)
#show emph: set text(font: F-EMPH)

#show heading: it => block(
  above: mt-density(if it.level == 1 { 19pt } else { 13pt }),
  below: mt-density(if it.level == 1 { 10pt } else { 8pt }),
  sticky: true,
  text(fill: if it.level == 1 { C-ACCENT } else if it.level > 4 { C-MUTED } else { C-INK }, it),
)
#show heading.where(level: 1): it => {
  mt-chapter-start(it, masthead: not show-cover)
  set text(size: 14pt, weight: "bold")
  it
}
#show heading.where(level: 2): set text(size: 11.5pt, weight: "bold")
#show heading.where(level: 3): set text(size: 10.5pt, weight: "semibold")
#show heading.where(level: 4): set text(size: 10pt, weight: "semibold")
#show heading.where(level: 5): set text(size: 10pt, weight: "regular")
#show heading.where(level: 6): set text(size: 10pt, weight: "regular", fill: C-MUTED)

#show raw.where(block: false): set text(font: F-MONO, size: 9pt, fill: C-INK)
#show raw.where(block: false): it => mt-inline-code(it, mt-color("#E9ECEA"), radius: 2.5pt)
#show raw.where(block: true): it => block(
  width: 100%,
  above: 0.85em,
  below: 0.9em,
  fill: C-PALE,
  stroke: 0.5pt + C-FAINT,
  inset: (x: 11pt, y: 9pt),
  radius: 3pt,
  breakable: true,
  text(
    font: F-MONO,
    size: 9pt,
    fill: C-INK,
    mt-code-block(it, C-MUTED, label-font: F-SANS),
  ),
)

// External and internal anchor links are colored. TOC entries link to page locations.
#show link: it => if type(it.dest) in (str, label) {
  underline(stroke: 0.4pt + C-ACCENT.lighten(30%), offset: 2pt, text(fill: C-ACCENT, it))
} else { it }

#show quote: it => block(
  width: 100%,
  above: 0.85em,
  below: 0.9em,
  fill: C-CARD,
  inset: (left: 10pt, right: 8pt, y: 6pt),
  stroke: (left: 2.5pt + C-ACCENT),
  text(fill: C-MUTED, it.body),
)

#set highlight(fill: mt-color("#FCE8A6"))
#set line(stroke: 0.6pt + C-FAINT)

#set table(
  stroke: (x, y) => (bottom: 0.5pt + C-FAINT),
  fill: (x, y) => if y == 0 { C-TINT },
  inset: (x: if mt-paper == "a5" { 4pt } else { 8pt }, y: mt-density(6.2pt)),
)
#show table: set block(above: 0.85em, below: 0.9em)
#show table: set text(size: 9.6pt)
#let mt-table-head-style = (weight: "bold", fill: C-ACCENT.darken(15%))
#show table.cell.where(y: 0): set text(..mt-table-head-style)

#show figure.caption: set text(size: 8.8pt, fill: C-MUTED)
#set footnote.entry(separator: line(length: 25%, stroke: 0.5pt + C-FAINT), gap: 0.4em)
#show footnote.entry: set text(size: 8.3pt)

#set outline.entry(fill: repeat[ #text(fill: C-MUTED.lighten(45%))[·] ])
#show outline.entry: it => mt-outline-entry(it, F-SANS, C-ACCENT, C-MUTED, compact: true)

#let callout(kind: "note", body) = mt-callout-box(
  kind,
  body,
  palette: (
    note: (C-ACCENT, C-CARD),
    tip: (mt-color("#4A7556"), mt-color("#EFF4F0")),
    important: (mt-color("#486284"), mt-color("#EFF2F6")),
    warning: (mt-color("#8C5310"), mt-color("#F7F3EA")),
    caution: (mt-color("#A84B42"), mt-color("#F7EEED")),
  ),
  label-size: 9pt,
  inset: (left: 11pt, right: 10pt, y: mt-density(8pt)),
  above: 9pt,
  below: 10pt,
)

#if show-cover [
  #let head = block(width: 100%, inset: (bottom: 12pt), stroke: (bottom: 1pt + C-ACCENT),
    mt-imprint(text(weight: "bold", fill: C-ACCENT, doc-org), text(fill: C-MUTED, mt-document-id)))
  #let title(w, factor) = {
    let display = calc.min(31pt, calc.max(21pt, w / 14)) * factor
    set par(leading: 0.48 * display)
    mt-balanced-title(text(font: F-SERIF, size: display, weight: "bold", fill: C-INK, doc-title))
    if doc-subtitle != "" {
      v(16pt)
      set par(leading: 0.65em)
      mt-balanced-title(text(size: 13pt, fill: C-ACCENT, doc-subtitle))
    }
  }
  #let credits = block(width: 100%, inset: (top: 12pt), stroke: (top: 0.6pt + C-FAINT),
    mt-imprint(text(weight: "semibold", doc-author), text(fill: C-MUTED, edition)))
  #mt-cover(head, title, canopy, credits, aspect: 0.4)
  #pagebreak(weak: true)
] else [
  #block(
    width: 100%,
    stroke: (bottom: 1pt + C-ACCENT),
    inset: (bottom: mt-density(13pt)),
    below: mt-density(15pt),
    sticky: true,
    {
      set par(justify: false, first-line-indent: 0em, leading: 0.65em, spacing: 0pt)
      grid(columns: (1fr, auto), column-gutter: 14pt, {
        set par(leading: 0.8em)
        mt-balanced-title(text(font: F-SERIF, size: if mt-compact { 18pt } else { 21pt },
          weight: "bold", fill: C-INK, doc-title))
        if doc-subtitle != "" {
          v(mt-density(9pt))
          mt-balanced-title(text(size: 11pt, fill: C-ACCENT, doc-subtitle))
        }
      }, block(width: 55pt, height: 22pt, canopy(55pt, 22pt)))
      if byline != "" or edition != "" {
        v(mt-density(12pt))
        set text(size: 9pt, fill: C-MUTED)
        mt-imprint(byline, edition)
      }
    },
  )
]

// The report keeps its compact TOC on the first body page.
#mt-body-start
#counter(page).update(1)

#if show-toc [
  #context if query(heading.where(outlined: true)).any(h => h.level <= toc-depth) [
    #outline(title: [{{TOC_TITLE}}], depth: toc-depth, indent: auto)
    #v(8pt)
  ]
]

{{BODY}}
