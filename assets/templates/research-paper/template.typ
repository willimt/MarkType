// MarkType · Research Paper
#let C-ACCENT = mt-color("#78233F")
#let C-PAPER = white
#let C-INK = mt-color("#211D22")
#let C-MUTED = mt-color("#5F5960")
#let C-RULE = mt-color("#D7D1D4")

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
      set text(font: mt-font-sans, size: 8.3pt, fill: C-MUTED)
      block(width: 100%, stroke: (bottom: 0.5pt + C-RULE), inset: (bottom: 5pt),
        mt-running-head(doc-title, doc-date, role))
    }
  },
  footer: align(center, text(font: mt-font-song, size: 10pt, fill: C-INK,
    mt-page-number(pattern: "1", both: false))),
)

#set text(font: mt-font-song, size: 11.2pt, fill: C-INK, number-type: "lining", lang: "{{DOC_LANG}}")
#set par(justify: true, leading: mt-density(if mt-lang == "zh" { 0.79em } else { 0.68em }),
  spacing: mt-density(0.88em))
#set heading(numbering: mt-heading-numbering(depth: 3, accent: C-ACCENT))
#show strong: set text(font: mt-font-strong-serif)
#show emph: set text(font: mt-font-emph-song)
#show heading: it => {
  let major = it.level == 1
  if major { mt-chapter-start(it, masthead: not show-cover) }
  set text(font: mt-font-strong-serif)
  set par(first-line-indent: 0pt, justify: false)
  block(sticky: true, above: mt-density(if major { 20pt } else { 14pt }),
    below: mt-density(if major { 11pt } else { 8pt }), it)
}
#show heading.where(level: 1): set text(size: 15.5pt, weight: "bold", fill: C-ACCENT)
#show heading.where(level: 2): set text(size: 12.8pt, weight: "bold")
#show heading.where(level: 3): set text(size: 11.5pt, weight: "bold")
#show heading.where(level: 4): set text(size: 11pt, weight: "semibold")
#show heading.where(level: 5): set text(size: 10.5pt, weight: "semibold", fill: C-MUTED)
#show heading.where(level: 6): set text(size: 10pt, weight: "regular", fill: C-MUTED)
#show quote: it => block(width: 100%, inset: (x: 18pt, y: 3pt), above: 0.9em, below: 0.9em, {
  set par(first-line-indent: 0pt)
  text(size: 10.5pt, fill: C-MUTED, it.body)
})

#show raw.where(block: false): set text(font: mt-font-mono, size: 9.3pt, fill: C-INK)
#show raw.where(block: false): it => mt-inline-code(it, C-ACCENT.lighten(89%))
#show raw.where(block: true): it => block(
  width: 100%, breakable: true, above: 1em, below: 1em, inset: (x: 11pt, y: 10pt),
  fill: mt-color("#F7F6F7"), stroke: (left: 1.5pt + C-ACCENT),
  text(font: mt-font-mono, size: 9pt, mt-code-block(it, C-MUTED)),
)
#set table(
  stroke: (x, y) => if y == 0 { (top: 1pt + C-INK, bottom: 0.55pt + C-INK) },
  inset: (x: if mt-paper == "a5" { 4pt } else { 7pt }, y: mt-density(5.5pt)),
)
#show table: block.with(above: 1em, below: 1em, stroke: (bottom: 1pt + C-INK), breakable: true)
#let mt-table-head-style = (font: mt-font-strong-serif, weight: "bold")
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
#set outline.entry(fill: repeat[ #text(fill: C-MUTED.lighten(40%))[.] ])
#show outline.entry: it => mt-outline-entry(it, mt-font-serif, C-ACCENT, C-INK)
#let callout(kind: "note", body) = mt-callout-box(kind, body,
  palette: (
    note: (C-ACCENT, C-ACCENT.lighten(94%)),
    tip: (mt-color("#365F4D"), mt-color("#EEF4EB")),
    important: (mt-color("#504B77"), mt-color("#F2F1F8")),
    warning: (mt-color("#82542B"), mt-color("#FAF4E7")),
    caution: (mt-color("#973C34"), mt-color("#FBF0EB")),
  ),
  label-font: mt-font-sans, radius: 0pt, inset: (x: 12pt, y: mt-density(8pt)),
)

// A small compass rose, constructed from a family of rotated ellipses.
#let rosette(w, h) = {
  let r = calc.min(h, w) * 0.48
  let pen = calc.min(0.7pt, 0.048 * r) + C-ACCENT
  for i in range(if r < 20pt { 6 } else { 12 }) {
    place(top + left, dx: w / 2 - r, dy: h / 2 - r * 0.35,
      rotate(i * if r < 20pt { 30deg } else { 15deg }, origin: center + horizon,
        ellipse(width: r * 2, height: r * 0.7, stroke: pen)))
  }
  place(top + left, dx: w / 2 - 0.1 * r, dy: h / 2 - 0.1 * r,
    circle(radius: 0.1 * r, fill: C-ACCENT))
}
#let edition = join-fields(doc-version, doc-status, doc-date)
#let masthead = block(width: 100%, inset: (bottom: 10pt),
  stroke: (bottom: 1.2pt + C-ACCENT), {
    set text(font: mt-font-sans, size: 9pt)
    mt-imprint(text(weight: "semibold", fill: C-ACCENT, mt-document-id),
      text(fill: C-MUTED, edition))
  })
#let title(w, factor) = {
  set align(center)
  let display = calc.min(28pt, calc.max(20pt, w / 14)) * factor
  set par(justify: false, leading: 0.48 * display, spacing: 0pt)
  mt-balanced-title(text(font: mt-font-strong-serif, size: display, weight: "bold", doc-title))
  if doc-subtitle != "" {
    v(13pt * factor)
    set par(leading: 0.65em)
    mt-balanced-title(text(font: mt-font-serif, size: 12pt, fill: C-MUTED, doc-subtitle))
  }
}
#let credits = {
  set align(center)
  set par(justify: false, leading: 0.7em, spacing: 0pt)
  if doc-author != "" {
    mt-balanced-title(text(font: mt-font-sans, size: 10.8pt, weight: "semibold", doc-author))
  }
  if doc-org != "" {
    if doc-author != "" { v(8pt) }
    mt-balanced-title(text(font: mt-font-sans, size: 9.5pt, fill: C-MUTED, doc-org))
  }
}
#if show-cover [
  #let foot = block(width: 100%, inset: (bottom: 20pt),
    stroke: (bottom: 0.6pt + C-ACCENT), credits)
  #mt-cover(masthead, title, rosette, foot, aspect: 0.32, art-first: true)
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
  block(width: 100%, sticky: true, below: 14pt, {
    set par(spacing: 0pt, justify: false)
    if mt-document-id != "" or edition != "" { masthead }
    v(mt-density(18pt))
    layout(size => title(size.width, if mt-compact { 0.72 } else { 0.84 }))
    if doc-author != "" or doc-org != "" {
      v(mt-density(14pt))
      credits
    }
    v(mt-density(14pt))
    grid(columns: (1fr, 21pt, 1fr), column-gutter: 12pt, align: horizon,
      line(length: 100%), block(width: 21pt, height: 21pt, rosette(21pt, 21pt)), line(length: 100%))
  })
}

#set par(first-line-indent: (amount: 2em, all: true)) if mt-lang == "zh"
{{BODY}}
