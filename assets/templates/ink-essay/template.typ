// MarkType · Ink Essays
#let C-ACCENT = mt-color("#A6392D")
#let C-PAPER = if mt-print { white } else { mt-color("#FAF8F0") }
#let C-INK = mt-color("#272D2C")
#let C-MUTED = mt-color("#615F56")
#let C-RULE = mt-color("#D6D2C7")

#let doc-title = "{{DOC_TITLE}}"
#let doc-subtitle = "{{DOC_SUBTITLE}}"
#let doc-author = "{{DOC_AUTHOR}}"
#let doc-org = "{{DOC_ORG}}"
#let doc-date = "{{DOC_DATE}}"
#let doc-status = "{{DOC_STATUS}}"
#let doc-version = "{{DOC_VERSION}}"
#let show-cover = {{SHOW_COVER}}
#let show-toc = {{SHOW_TOC}}
#let toc-depth = {{TOC_DEPTH}}
#let join-fields(..parts) = parts.pos().filter(s => s != "").join("  ·  ")
#let mt-task(checked) = mt-checkbox(checked, accent: C-ACCENT, border: C-MUTED)

#set document(title: doc-title, author: mt-authors(doc-author))
#set page(
  paper: mt-paper,
  margin: mt-page-margin,
  binding: if mt-duplex { left } else { auto },
  fill: C-PAPER,
  header: context {
    let role = mt-page-role()
    let title-page = not show-cover and query(<mt-body-start>).any(
      item => item.location().page() == here().page())
    if role != "cover" and mt-header != "none" and not title-page {
      set text(font: mt-font-serif, size: 8.6pt, fill: C-MUTED)
      mt-running-head(doc-title, doc-date, role)
    }
  },
  footer: align(center, text(font: mt-font-serif, size: 9pt, fill: C-MUTED,
    mt-page-number(pattern: "1", both: false))),
)

#set text(font: mt-font-serif, size: if mt-paper == "a5" { 10.6pt } else { 11.3pt },
  fill: C-INK, lang: "{{DOC_LANG}}")
#set par(justify: true, leading: mt-density(0.92em), spacing: mt-density(1em))
#set heading(numbering: none)
#show emph: set text(font: mt-font-emph-serif)
#show strong: set text(font: mt-font-strong-serif)
#show heading: it => {
  let major = it.level == 1
  if major { mt-chapter-start(it, masthead: not show-cover) }
  set par(first-line-indent: 0pt, justify: false)
  set align(center) if major
  block(sticky: true, above: mt-density(if major { 25pt } else { 17pt }),
    below: mt-density(if major { 15pt } else { 9pt }), it)
}
#show heading.where(level: 1): set text(font: mt-font-strong-serif, size: 17pt, weight: "bold")
#show heading.where(level: 2): set text(size: 13.2pt, weight: "bold", fill: C-ACCENT)
#show heading.where(level: 3): set text(size: 11.7pt, weight: "bold")
#show heading.where(level: 4): set text(size: 11pt, weight: "semibold")
#show heading.where(level: 5): set text(size: 10.5pt, weight: "semibold", fill: C-MUTED)
#show heading.where(level: 6): set text(size: 10pt, weight: "regular", fill: C-MUTED)
#show quote: it => block(width: 100%, inset: (left: 13pt, right: 8pt, y: 5pt),
  above: 1em, below: 1em, stroke: (left: 1.5pt + C-ACCENT), {
    set par(first-line-indent: 0pt)
    text(font: mt-font-emph-serif, fill: C-MUTED, it.body)
  })

#show raw.where(block: false): set text(font: mt-font-mono, size: 9.3pt, fill: C-INK)
#show raw.where(block: false): it => mt-inline-code(it, C-ACCENT.lighten(89%))
#show raw.where(block: true): it => block(
  width: 100%, breakable: true, above: 1em, below: 1em, inset: (x: 11pt, y: 10pt),
  fill: if mt-print { white } else { mt-color("#F3F1E9") },
  stroke: (top: 0.55pt + C-RULE, bottom: 0.55pt + C-RULE),
  text(font: mt-font-mono, size: 9pt, mt-code-block(it, C-MUTED)),
)
#set table(
  stroke: (x, y) => if y == 0 { (top: 0.85pt + C-INK, bottom: 0.6pt + C-INK) }
    else { (bottom: 0.5pt + C-RULE) },
  inset: (x: if mt-paper == "a5" { 4pt } else { 7pt }, y: mt-density(6.5pt)),
)
#let mt-table-head-style = (weight: "bold", fill: C-ACCENT)
#show table.cell.where(y: 0): set text(..mt-table-head-style)
#show table: set text(size: if mt-paper == "a5" { 9.5pt } else { 10pt })
#show figure.caption: set text(font: mt-font-sans, size: 9pt, fill: C-MUTED)
#show footnote.entry: set text(size: 8.8pt)
#set footnote.entry(separator: line(length: 24%, stroke: 0.6pt + C-RULE), gap: 0.5em)
#set line(stroke: 0.6pt + C-RULE)
#set highlight(fill: mt-color("#F8E6A9"))

#show link: it => if type(it.dest) in (str, label) {
  underline(stroke: 0.45pt + C-ACCENT.lighten(20%), offset: 2pt, text(fill: C-ACCENT, it))
} else { it }
#show list: set par(first-line-indent: 0pt)
#show enum: set par(first-line-indent: 0pt)
#show footnote.entry: set par(first-line-indent: 0pt)
#set outline.entry(fill: repeat[ #text(fill: C-MUTED.lighten(45%))[·] ])
#show outline.entry: it => mt-outline-entry(it, mt-font-serif, C-INK, C-MUTED)

#let callout(kind: "note", body) = mt-callout-box(kind, body,
  palette: (
    note: (C-ACCENT, C-ACCENT.lighten(94%)),
    tip: (mt-color("#365F4D"), mt-color("#EEF4EB")),
    important: (mt-color("#504B77"), mt-color("#F2F1F8")),
    warning: (mt-color("#82542B"), mt-color("#FAF4E7")),
    caution: (mt-color("#973C34"), mt-color("#FBF0EB")),
  ),
  label-font: mt-font-serif, radius: 0pt, inset: (x: 12pt, y: mt-density(9pt)),
)

// Four ink washes with uneven ridgelines dissolve into the lake.
#let lake(w, h) = {
  let at(x, y) = (x * w, y * h)
  let red = calc.min(0.064 * w, 0.13 * h)
  place(top + left, dx: 0.7 * w - red, dy: 0.21 * h - red,
    circle(radius: red, fill: if mt-print { C-ACCENT.lighten(60%) } else { C-ACCENT }))
  let ridge(peaks, shore, ink, phase) = {
    let low = calc.min(..peaks) - 0.02
    let points = range(241).map(i => {
      let f = i / 240 * (peaks.len() - 1)
      let a = calc.floor(f)
      let b = calc.min(a + 1, peaks.len() - 1)
      let y = peaks.at(a) + (peaks.at(b) - peaks.at(a)) * (f - a)
      let texture = (0.009 * calc.sin(i * 0.47 + phase)
        + 0.005 * calc.sin(i * 1.6 + phase) + 0.003 * calc.sin(i * 3.7))
      at(i / 240, calc.min(shore, y + texture) - low)
    })
    let wash = if mt-print { ink.lighten(34%) } else { ink }
    place(top + left, dy: low * h, polygon(..points, at(1, shore - low), at(0, shore - low),
      fill: gradient.linear((wash, 0%), (wash, 25%), (C-PAPER, 100%), angle: 90deg), stroke: none))
  }
  ridge((0.35,0.24,0.27,0.18,0.09,0.22,0.16,0.28,0.31,0.4,0.38,0.29,0.34,0.22,0.27),
    0.56, mt-color("#B8C4BE"), 1)
  ridge((0.3,0.33,0.44,0.32,0.3,0.42,0.36,0.46,0.43,0.51,0.42,0.38,0.23,0.32,0.19),
    0.66, mt-color("#869A93"), 2)
  ridge((0.34,0.4,0.37,0.49,0.56,0.51,0.58,0.65,0.73,0.72,0.63,0.56,0.49,0.41,0.45),
    0.74, mt-color("#50665F"), 5)
  ridge((0.47,0.53,0.66,0.64,0.72,0.8,0.87,0.94,0.92,0.92,0.9,0.78,0.72,0.63,0.51),
    0.9, mt-color("#283F3B"), 7)
  // Distant swifts and the reflection of a small boat.
  for (x, y) in ((0.45, 0.13), (0.49, 0.09), (0.54, 0.12)) {
    place(top + left, curve(stroke: 0.75pt + C-INK,
      curve.move(at(x - 0.016, y)), curve.quad(at(x - 0.005, y), at(x, y + 0.017)),
      curve.quad(at(x + 0.004, y), at(x + 0.016, y - 0.005))))
  }
  place(top + left, polygon(at(0.534, 0.81), at(0.62, 0.81), at(0.606, 0.827),
    at(0.55, 0.827), fill: C-INK, stroke: none))
  place(top + left, polygon(at(0.579, 0.70), at(0.579, 0.8), at(0.546, 0.8),
    fill: C-ACCENT, stroke: none))
  for (x, y, width) in ((0.47,0.84,0.18), (0.55,0.864,0.046), (0.29,0.872,0.14),
      (0.38,0.92,0.19), (0.7,0.82,0.11), (0.64,0.907,0.076)) {
    place(top + left, line(start: at(x, y), length: width * w, stroke: 0.55pt + C-RULE))
  }
}

#let title(w, factor) = {
  set align(center)
  let display = calc.min(31pt, calc.max(21pt, w / 14)) * factor
  set par(leading: 0.5 * display, justify: false, spacing: 0pt)
  mt-balanced-title(text(font: mt-font-strong-serif, size: display, weight: "bold", doc-title))
  if doc-subtitle != "" {
    v(13pt * factor)
    set par(leading: 0.6em)
    mt-balanced-title(text(size: 12.5pt, fill: C-MUTED, doc-subtitle))
  }
}
#let credit = join-fields(doc-org, doc-author)
#let edition = join-fields(mt-document-id, doc-version, doc-status, doc-date)
#if show-cover [
  #let head = align(center, mt-balanced-title(text(fill: C-MUTED, size: 9pt, edition)))
  #let credits = align(center, mt-balanced-title(text(size: 11.5pt, credit)))
  #mt-cover(head, title, lake, credits, aspect: 0.57)
  #pagebreak(weak: true)
]

#if show-toc [
  #context if query(heading.where(outlined: true)).any(h => h.level <= toc-depth) [
    #mt-front-start
    #counter(page).update(1)
    #outline(title: [{{TOC_TITLE}}], depth: toc-depth, indent: auto)
    #pagebreak()
  ]
]

#mt-body-start
#counter(page).update(1)
#if not show-cover {
  block(width: 100%, below: 18pt, sticky: true, {
    layout(size => title(size.width, if mt-compact { 0.72 } else { 0.84 }))
    v(11pt)
    align(center, mt-balanced-title(text(size: 9pt, fill: C-MUTED, join-fields(credit, edition))))
  })
}

#set par(first-line-indent: (amount: 2em, all: true)) if mt-lang == "zh"
{{BODY}}
