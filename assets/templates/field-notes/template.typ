// MarkType · Field Notes
#let C-ACCENT = mt-color("#37603A")
#let C-PAPER = if mt-print { white } else { mt-color("#FBFBF4") }
#let C-INK = mt-color("#233425")
#let C-MUTED = mt-color("#566250")
#let C-RULE = C-ACCENT.lighten(74%)
#let C-OCHRE = mt-color("#D79E39")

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
      set text(font: mt-font-sans, size: 8.5pt, fill: C-MUTED)
      mt-running-head(doc-title, doc-date, role)
    }
  },
  footer: context {
    if mt-page-role() != "cover" and mt-page-numbers != false {
      set align(if mt-duplex and calc.even(here().page()) { left } else { right })
      set text(font: mt-font-sans, size: 9pt, fill: C-ACCENT)
      mt-page-number()
    }
  },
)

#set text(font: mt-font-sans, size: 10.6pt, fill: C-INK, lang: "{{DOC_LANG}}")
#set par(justify: false, leading: mt-density(0.82em), spacing: mt-density(0.95em))
#set heading(numbering: none)
#show emph: set text(font: mt-font-emph-sans)
#show heading: it => {
  let major = it.level == 1
  if major { mt-chapter-start(it, masthead: not show-cover) }
  block(sticky: true, above: mt-density(if major { 23pt } else { 15pt }),
    below: mt-density(if major { 13pt } else { 9pt }), {
      if major {
        place(top + left, dy: 1pt, rect(width: 11pt, height: 13pt,
          radius: (top-left: 10pt, bottom-right: 10pt), fill: C-ACCENT))
        pad(left: 19pt, it)
      } else { it }
    })
}
#show heading.where(level: 1): set text(font: mt-font-strong-serif, size: 16pt,
  fill: C-ACCENT, weight: "bold")
#show heading.where(level: 2): set text(size: 12.5pt, weight: "bold")
#show heading.where(level: 3): set text(size: 11.4pt, weight: "bold", fill: C-ACCENT)
#show heading.where(level: 4): set text(size: 11pt, weight: "semibold")
#show heading.where(level: 5): set text(size: 10.5pt, weight: "semibold", fill: C-MUTED)
#show heading.where(level: 6): set text(size: 10pt, weight: "regular", fill: C-MUTED)
#show quote: it => block(width: 100%, inset: (left: 14pt, right: 7pt, y: 6pt),
  above: 0.9em, below: 0.9em, stroke: (left: 2pt + C-OCHRE),
  text(font: mt-font-serif, fill: C-MUTED, it.body))

#show raw.where(block: false): set text(font: mt-font-mono, size: 9.3pt, fill: C-INK)
#show raw.where(block: false): it => mt-inline-code(it, C-ACCENT.lighten(89%))
#show raw.where(block: true): it => block(
  width: 100%, breakable: true, above: 1em, below: 1em, inset: (x: 11pt, y: 10pt),
  fill: if mt-print { white } else { C-ACCENT.lighten(94%) },
  stroke: 0.55pt + C-RULE, radius: 4pt,
  text(font: mt-font-mono, size: 9pt, mt-code-block(it, C-MUTED)),
)
#set table(
  stroke: (x, y) => (bottom: 0.5pt + C-RULE),
  fill: (x, y) => if y == 0 { C-ACCENT.lighten(86%) },
  inset: (x: if mt-paper == "a5" { 4pt } else { 8pt }, y: mt-density(6.5pt)),
)
#let mt-table-head-style = (weight: "bold", fill: C-ACCENT.darken(12%))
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
#set outline.entry(fill: repeat[ #text(fill: C-RULE)[·] ])
#show outline.entry: it => mt-outline-entry(it, mt-font-sans, C-ACCENT, C-MUTED)
#let callout(kind: "note", body) = mt-callout-box(kind, body,
  palette: (
    note: (C-ACCENT, C-ACCENT.lighten(94%)),
    tip: (mt-color("#365F4D"), mt-color("#EEF4EB")),
    important: (mt-color("#504B77"), mt-color("#F2F1F8")),
    warning: (mt-color("#82542B"), mt-color("#FAF4E7")),
    caution: (mt-color("#973C34"), mt-color("#FBF0EB")),
  ),
  label-font: mt-font-sans, inset: (x: 12pt, y: mt-density(9pt)),
)

// Botanical plate in 100 × 80 local units. Each blade is defined by its
// stem and tip, with the ribs drawn in the blade's own coordinate frame.
#let specimen(w, h) = {
  let u = calc.min(h / 80, w / 100)
  let p(x, y) = ((w - 100 * u) / 2 + x * u, (h - 80 * u) / 2 + y * u)
  let disk(x, y, r, fill) = {
    let (dx, dy) = p(x - r, y - r)
    place(top + left, dx: dx, dy: dy, circle(radius: r * u, fill: fill))
  }
  let stem(a, b, thickness) = place(top + left, line(start: p(..a), end: p(..b),
    stroke: (paint: C-ACCENT, thickness: thickness * u, cap: "round")))
  let leaf(x, y, a, b, radius, ink) = {
    let dx = a - x
    let dy = b - y
    let f = radius / calc.sqrt(dx * dx + dy * dy)
    let point(t, offset) = p(x + t * dx - offset * f * dy, y + t * dy + offset * f * dx)
    let shape = curve(
      curve.move(point(0, 0)),
      curve.cubic(point(0.18, 1.2), point(0.64, 1.05), point(1, 0)),
      curve.cubic(point(0.72, -0.74), point(0.22, -1.6), point(0, 0)),
      fill: if mt-print { white } else { ink }, stroke: 0.5pt + ink)
    place(top + left, shape)
    let vein = if mt-print { ink } else { ink.lighten(57%) }
    place(top + left, line(start: point(0, 0), end: point(0.9, 0), stroke: 0.72pt + vein))
    for t in (0.15, 0.32, 0.49, 0.66) {
      for side in (-1, 1) {
        place(top + left, line(start: point(t, 0), end: point(t + 0.18, side * (0.76 - 0.68 * t)),
          stroke: 0.45pt + vein))
      }
    }
  }
  let flower(x, y, r) = {
    for k in range(8) {
      let theta = k * 45deg
      disk(x + 0.65 * r * calc.cos(theta), y + 0.65 * r * calc.sin(theta),
        r * 0.36, C-OCHRE.lighten(20%))
    }
    disk(x, y, r * 0.4, C-INK)
  }
  let sage = C-ACCENT.lighten(31%)
  let pine = C-ACCENT.darken(16%)
  if not mt-print { disk(51, 40, 33, C-ACCENT.lighten(91%)) }
  stem((28, 78), (65, 19), 0.64)
  stem((34, 68), (26, 42), 0.44)
  stem((40, 59), (72, 52), 0.48)
  stem((49, 45), (39, 22), 0.4)
  stem((56, 33), (72, 29), 0.4)
  let blooms = ((46.8, 48, 35.8, 47, 4.5), (42, 47.6, 32.4, 39.4, 3.2),
    (72, 29, 80, 22, 4.3), (71, 29.25, 71, 24, 3), (61, 54.45, 75, 44, 3.5))
  for (x, y, a, b, _) in blooms { stem((x, y), (a, b), 0.32) }
  leaf(32, 62, 9, 51, 6.4, pine)
  leaf(29, 52, 22, 28, 6, sage)
  leaf(37, 63, 65, 70, 6.5, C-ACCENT)
  leaf(48, 57, 68, 39, 5.7, sage)
  leaf(61, 54, 88, 53, 6.7, pine)
  leaf(46, 38, 23, 18, 5.6, C-ACCENT)
  leaf(40, 24, 46, 3, 5.4, sage)
  leaf(52, 40, 57, 13, 5.5, pine)
  leaf(62, 31, 90, 35, 5.1, C-ACCENT)
  leaf(62, 24, 79, 6, 5, sage)
  for (_, _, a, b, r) in blooms { flower(a, b, r) }
}

#let title(w, factor) = {
  let display = calc.min(32pt, calc.max(22pt, w / 14)) * factor
  set par(leading: 0.5 * display, spacing: 0pt)
  mt-balanced-title(text(font: mt-font-strong-serif, size: display, weight: "bold",
    fill: C-ACCENT, doc-title))
  if doc-subtitle != "" {
    v(12pt * factor)
    set par(leading: 0.65em)
    mt-balanced-title(text(size: 12pt, fill: C-MUTED, doc-subtitle))
  }
}
#let owners = join-fields(doc-org, doc-author)
#let edition = join-fields(doc-version, doc-status, doc-date)
#if show-cover [
  #let head = block(width: 100%, inset: (bottom: 10pt), stroke: (bottom: 0.7pt + C-RULE),
    mt-imprint(text(size: 10pt, fill: C-ACCENT, doc-org), text(font: mt-font-mono, mt-document-id)))
  #let credits = block(width: 100%, inset: (top: 12pt), stroke: (top: 0.7pt + C-RULE),
    mt-imprint(text(weight: "semibold", doc-author), text(size: 9pt, fill: C-MUTED, edition)))
  #mt-cover(head, title, specimen, credits, aspect: 0.76)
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
  block(width: 100%, sticky: true, below: 15pt, inset: (bottom: 12pt),
    stroke: (bottom: 0.75pt + C-RULE), {
      layout(size => title(size.width, if mt-compact { 0.72 } else { 0.82 }))
      v(10pt)
      set text(size: 9pt, fill: C-MUTED)
      mt-imprint(join-fields(mt-document-id, owners), edition)
    })
}

{{BODY}}
