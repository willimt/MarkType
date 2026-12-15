// MarkType Builtin Template: Formal Spec
#let F-SONG = mt-font-song
// Prefer a family with real bold faces for numbered headings.
#let F-HEI = mt-font-sans
#let F-MONO = mt-font-mono
#let F-STRONG = mt-font-strong-song
#let F-EMPH = mt-font-emph-song

#let C-TITLE = mt-color("#142F50")
#let C-ACCENT = mt-color("#2C5F8D")
#let C-WASH = mt-color("#D3E1EF")
#let C-PALE = mt-color("#F3F7FB")
#let C-OUTLINE = mt-color("#354B65")
#let C-CARD = mt-color("#F5F8FC")
#let C-MUTED = mt-color("#506176")
#let C-TABLE-RULE = mt-color("#263F5B")
#let C-FAINT = mt-color("#CED9E4")

#let doc-title = "{{DOC_TITLE}}"
#let doc-subtitle = "{{DOC_SUBTITLE}}"
#let doc-author = "{{DOC_AUTHOR}}"
#let doc-date = "{{DOC_DATE}}"
#let doc-version = "{{DOC_VERSION}}"
#let doc-org = "{{DOC_ORG}}"
#let doc-status = "{{DOC_STATUS}}"
#let revisions = {{REVISIONS}}
#let show-cover = {{SHOW_COVER}}
#let show-toc = {{SHOW_TOC}}
#let toc-depth = {{TOC_DEPTH}}

#let mt-task(checked) = mt-checkbox(checked, accent: C-TITLE, border: mt-color("#8C95A2"))

#set document(title: doc-title, author: mt-authors(doc-author))
#set page(
  paper: mt-paper,
  margin: mt-page-margin,
  binding: if mt-duplex { left } else { auto },
  header: context {
    let role = mt-page-role()
    if role != "cover" and mt-header != "none" and not mt-compact-title-page() {
      set text(font: F-HEI, size: 8.5pt, fill: C-MUTED)
      block(
        width: 100%,
        below: 4pt,
        stroke: (bottom: 0.6pt + C-FAINT),
        inset: (bottom: 6pt),
        mt-running-head(doc-title, doc-date, role),
      )
    }
  },
  footer: {
    set align(center)
    set text(font: F-SONG, size: 9pt, fill: C-MUTED)
    context if mt-page-role() == "body" and mt-page-numbers != false {
      [— #counter(page).display("1") —]
    } else {
      mt-page-number()
    }
  },
)

#set text(font: F-SONG, size: 11.5pt, fill: if mt-print { black } else { mt-color("#18212D") }, lang: "{{DOC_LANG}}")
#set par(leading: mt-density(0.85em), spacing: mt-density(1.0em), justify: true)
#set heading(numbering: mt-heading-numbering(pattern: "1.1.1", depth: 3, accent: C-ACCENT))
#show strong: set text(font: F-STRONG)
#show emph: set text(font: F-EMPH)

#show heading: it => {
  set text(font: F-HEI, fill: if it.level > 3 { C-MUTED } else { C-TITLE })
  set par(first-line-indent: 0em)
  let major = it.level == 1
  block(width: 100%, above: mt-density(if major { 24pt } else { 17pt }),
    below: mt-density(if major { 14pt } else { 10pt }), sticky: true,
    stroke: if major { (bottom: 0.65pt + C-FAINT) },
    inset: if major { (bottom: 9pt) } else { 0pt }, it)
}
#show heading.where(level: 1): it => {
  mt-chapter-start(it)
  set text(size: if mt-compact { 15pt } else { 17pt }, weight: "bold")
  it
}
#show heading.where(level: 2): set text(size: 13.5pt, weight: "bold")
#show heading.where(level: 3): set text(size: 11.5pt, weight: "bold")
#show heading.where(level: 4): set text(size: 11.5pt, weight: "regular")
#show heading.where(level: 5): set text(size: 11pt, weight: "regular", fill: C-MUTED)
#show heading.where(level: 6): set text(size: 11pt, weight: "regular", fill: C-MUTED)

#show raw.where(block: false): set text(font: F-MONO, size: 9.5pt, fill: black)
#show raw.where(block: false): it => mt-inline-code(it, mt-color("#F2F4F7"), radius: 2pt)
#show raw.where(block: true): it => block(
  width: 100%,
  above: 1em,
  below: 1.05em,
  fill: C-CARD,
  stroke: (top: 0.6pt + C-FAINT, bottom: 0.6pt + C-FAINT),
  inset: (x: 12pt, y: 10pt),
  breakable: true,
  text(
    font: F-MONO,
    size: 9.2pt,
    fill: black,
    mt-code-block(it, C-MUTED, label-font: F-HEI),
  ),
)

// External and internal anchor links are colored and underlined so they survive
// printing in grayscale. TOC entries link to page locations and keep body ink.
#show link: it => if type(it.dest) in (str, label) {
  underline(stroke: 0.4pt + C-TITLE, offset: 2pt, text(fill: C-TITLE, it))
} else { it }

#show quote: it => block(
  width: 100%,
  above: 1em,
  below: 1.05em,
  inset: (left: 12pt, y: 4pt),
  stroke: (left: 2pt + C-TITLE),
  {
    set par(first-line-indent: 0em)
    text(fill: C-MUTED, it.body)
  },
)

#set highlight(fill: mt-color("#FFF0A5"))
#set line(stroke: 0.5pt + C-FAINT)

// Standard engineering three-line table (标准三线表), closing cleanly across page breaks.
#set table(
  stroke: (x, y) => if y == 0 { (top: 1.15pt + C-TABLE-RULE, bottom: 0.65pt + C-TABLE-RULE) },
  inset: (x: if mt-paper == "a5" { 4pt } else { 7pt }, y: mt-density(6.5pt)),
)
#show table: set text(size: if mt-paper == "a5" { 9.8pt } else { 10.5pt })
#let mt-table-head-style = (font: F-HEI, weight: "bold", fill: C-TITLE)
#show table.cell.where(y: 0): set text(..mt-table-head-style)
#show table: block.with(above: 1.05em, below: 1.15em, stroke: (bottom: 1.2pt + C-TABLE-RULE), breakable: true)

#show figure.caption: set text(font: F-HEI, size: 9.5pt, fill: C-MUTED)
#set footnote.entry(separator: line(length: 30%, stroke: 0.5pt + C-TABLE-RULE), gap: 0.5em)
#show footnote.entry: set text(size: 9pt)
#show footnote.entry: set par(first-line-indent: 0em)
#show list: set par(first-line-indent: 0em)
#show enum: set par(first-line-indent: 0em)
#show terms: set par(first-line-indent: 0em)

#set outline.entry(fill: repeat[ #text(fill: mt-color("#92A4B8"))[.] ])
#show outline.entry: it => mt-outline-entry(it, F-HEI, C-TITLE, C-OUTLINE)

#let callout(kind: "note", body) = mt-callout-box(
  kind,
  body,
  palette: (
    note: (mt-color("#1F3A5F"), mt-color("#F3F6FA")),
    tip: (mt-color("#2E6B3F"), mt-color("#F2F8F4")),
    important: (mt-color("#5B3A8C"), mt-color("#F6F3FA")),
    warning: (mt-color("#9A5B00"), mt-color("#FCF7EE")),
    caution: (mt-color("#9B1C1C"), mt-color("#FCF2F2")),
  ),
  label-font: F-HEI,
  label-size: 10pt,
  radius: 0pt,
  inset: (left: 13pt, right: 11pt, y: 9pt),
  above: 12pt,
  below: 12pt,
)

#if show-cover [
  #let head = block(width: 100%, height: 6pt,
    stroke: (top: 2.4pt + C-TITLE, bottom: 0.65pt + C-ACCENT))
  #let title(w, factor) = {
    set align(center)
    let display = calc.min(29pt, calc.max(21pt, w / 14)) * factor
    set par(leading: 0.48 * display)
    mt-balanced-title(text(font: F-HEI, size: display, weight: "bold", fill: C-TITLE, doc-title))
    if doc-subtitle != "" {
      v(16pt)
      set par(leading: 0.65em)
      mt-balanced-title(text(font: F-SONG, size: 13pt, fill: C-MUTED, doc-subtitle))
    }
  }
  // An exploded axonometric drawing, scaled to the available cover area.
  #let blueprint(w, h) = {
    let u = calc.min(h / 12, w / 24)
    let point(x, y) = (w / 2 + x * u, h / 2 + y * u)
    let rule(a, b, paint, thickness: 0.55pt, dash: "solid") = place(top + left,
      line(start: a, end: b, stroke: (paint: paint, thickness: thickness, dash: dash)))
    let sheet(x, y, r, fill, color) = place(top + left,
      polygon(point(x - r, y), point(x, y - r/2), point(x + r, y), point(x, y + r/2),
        fill: fill, stroke: 0.85pt + color))
    for s in (-1, 1) {
      rule(point(-10, s * 5), point(10, -s * 5), C-FAINT)
      rule(point(5 * s, -4.5), point(5 * s, 4.5), C-ACCENT, dash: "dashed")
    }
    rule(point(0, -6), point(0, 6), C-FAINT)
    for level in (2.5, 0, -2.5) {
      let blue = if level == 0 { C-TITLE } else { C-ACCENT }
      let wash = if mt-print { white } else if level == 0 {
        C-WASH
      } else { C-PALE }
      sheet(0, level, 5, wash, blue)
      for i in range(1, 5) {
        for s in (-1, 1) {
          rule(point(s * (i - 5), level - i/2), point(s * i, level + (5 - i)/2), C-FAINT)
        }
      }
    }
    sheet(0, -2.5, 1.95, if mt-print { C-FAINT } else { C-TITLE }, C-TITLE)
    for x in (-5, 5) {
      for y in (-2.5, 0, 2.5) {
        let (px, py) = point(x, y)
        place(top + left, dx: px - 1.9pt, dy: py - 1.9pt, circle(radius: 1.9pt, fill: C-ACCENT))
      }
    }
  }
  #let fields = (
    (if mt-lang == "zh" { "文档编号：" } else { "Document ID: " }, mt-document-id),
    (mt-labels.organization, doc-org), (mt-labels.author, doc-author),
    (mt-labels.version, doc-version), (mt-labels.status, doc-status), (mt-labels.date, doc-date),
  ).filter(pair => pair.last() != "")
  #let credits = block(width: 100%, inset: (bottom: 28pt), stroke: (bottom: 1.15pt + C-TITLE), {
    if fields.len() > 0 {
      align(center, grid(
        columns: (auto, auto), column-gutter: 14pt, row-gutter: 10pt, align: (right, left),
        ..fields.map(pair => (
          text(font: F-HEI, size: 10pt, fill: C-MUTED, pair.first()),
          text(font: F-HEI, size: 11pt, fill: C-TITLE, mt-wrap-ids(pair.last())),
        )).flatten()
      ))
    }
  })
  #mt-cover(head, title, blueprint, credits, aspect: 0.39, art-first: true)
  #pagebreak(weak: true)
]

// The optional history and TOC form one continuous Roman-numbered section.
#if revisions.len() > 0 [
  #mt-front-start
  #counter(page).update(1)
  #let zh = mt-lang == "zh"
  #block(sticky: true, below: 14pt, text(
    font: F-HEI, size: 15pt, weight: "bold", fill: C-TITLE,
    if zh { "修订记录" } else { "Revision history" },
  ))
  #let labels = if zh { ("版本", "日期", "修订人", "修订说明") } else {
    ("Version", "Date", "Author", "Changes")
  }
  #table(
    columns: (16%, 74pt, 18%, 1fr),
    inset: (x: 5pt, y: 5.5pt),
    align: left,
    table.header(..labels),
    ..revisions.flatten(),
  )
  #pagebreak(weak: true)
]

#if show-toc [
  #context if query(heading.where(outlined: true)).any(h => h.level <= toc-depth) [
    #if revisions.len() == 0 [
      #mt-front-start
      #counter(page).update(1)
    ]
    #outline(title: text(font: F-HEI, size: 19pt, weight: "bold")[{{TOC_TITLE}}], depth: toc-depth, indent: auto)
    #pagebreak()
  ]
]

// An empty body must not reset the final revision page to Arabic 1.
#if {{HAS_BODY}} or revisions.len() == 0 {
  mt-body-start
  counter(page).update(1)
  if mt-compact {
    mt-title-block(doc-title, doc-subtitle, (mt-document-id, doc-org, doc-author, doc-version, doc-status, doc-date), F-HEI, C-TITLE, centered: true)
  }
}

// Chinese formal documents indent every paragraph by two characters.
#set par(first-line-indent: (amount: 2em, all: true)) if mt-lang == "zh"

{{BODY}}
