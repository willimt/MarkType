// MarkType Builtin Template: Modern Tech Doc
#let F-SERIF = mt-font-serif
#let F-SANS = mt-font-sans
#let F-MONO = mt-font-mono
#let F-STRONG = mt-font-strong-serif
#let F-EMPH = mt-font-emph-serif

#let C-PAPER = if mt-print { white } else { mt-color("#FCFAF6") }
#let C-INK = mt-color("#25221F")
#let C-MUTED = mt-color("#6D6259")
#let C-ACCENT = mt-color("#C85A32")
#let C-INLINE = mt-color("#9A3B1B")
#let C-TABLE-INK = mt-color("#713B26")
#let C-TINT = mt-color("#F6EDE3")
#let C-CARD = mt-color("#FAF1ED")
#let C-LINK = mt-color("#A34020")
#let C-RULE = if mt-print { mt-color("#D0D5DD") } else { mt-color("#E5DFD6") }
#let C-CODE-BG = if mt-print { mt-color("#F6F7F9") } else { mt-color("#1B1917") }
#let C-CODE-FG = if mt-print { C-INK } else { mt-color("#F3EFEA") }

// Dark syntax theme for the default code cards. Typst's built-in theme is
// tuned for light backgrounds and loses contrast on #1B1917.
#let MT-DARK-THEME = bytes("<plist version='1.0'><dict>
<key>name</key><string>MarkType Ember</string>
<key>settings</key><array>
<dict><key>settings</key><dict>
  <key>background</key><string>#1B1917</string>
  <key>foreground</key><string>#F3EFEA</string>
</dict></dict>
<dict><key>scope</key><string>comment, punctuation.definition.comment</string>
  <key>settings</key><dict><key>foreground</key><string>#968D82</string><key>fontStyle</key><string>italic</string></dict></dict>
<dict><key>scope</key><string>string, string.quoted, constant.character.escape</string>
  <key>settings</key><dict><key>foreground</key><string>#B5D19A</string></dict></dict>
<dict><key>scope</key><string>constant.numeric, constant.language, constant.other, support.constant</string>
  <key>settings</key><dict><key>foreground</key><string>#F0AE78</string></dict></dict>
<dict><key>scope</key><string>keyword, storage, storage.type, storage.modifier, keyword.control</string>
  <key>settings</key><dict><key>foreground</key><string>#EE9474</string></dict></dict>
<dict><key>scope</key><string>keyword.operator, punctuation</string>
  <key>settings</key><dict><key>foreground</key><string>#D3CBC0</string></dict></dict>
<dict><key>scope</key><string>entity.name.function, support.function, meta.function-call</string>
  <key>settings</key><dict><key>foreground</key><string>#F2CD85</string></dict></dict>
<dict><key>scope</key><string>entity.name.type, entity.name.class, support.type, support.class, entity.other.inherited-class</string>
  <key>settings</key><dict><key>foreground</key><string>#9CC6D6</string></dict></dict>
<dict><key>scope</key><string>entity.name.tag, meta.tag</string>
  <key>settings</key><dict><key>foreground</key><string>#EE9474</string></dict></dict>
<dict><key>scope</key><string>entity.other.attribute-name, variable.parameter, variable.other.property</string>
  <key>settings</key><dict><key>foreground</key><string>#F2CD85</string></dict></dict>
<dict><key>scope</key><string>markup.heading, markup.bold</string>
  <key>settings</key><dict><key>foreground</key><string>#F0AE78</string><key>fontStyle</key><string>bold</string></dict></dict>
<dict><key>scope</key><string>markup.inserted</string>
  <key>settings</key><dict><key>foreground</key><string>#B5D19A</string></dict></dict>
<dict><key>scope</key><string>markup.deleted, invalid</string>
  <key>settings</key><dict><key>foreground</key><string>#F08A80</string></dict></dict>
</array></dict></plist>")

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

#let mt-task(checked) = mt-checkbox(checked, accent: C-ACCENT, border: mt-color("#B8B0A4"))

#set document(title: doc-title, author: mt-authors(doc-author))
#set page(
  paper: mt-paper,
  fill: C-PAPER,
  margin: mt-page-margin,
  binding: if mt-duplex { left } else { auto },
  header: context {
    let role = mt-page-role()
    if role != "cover" and mt-header != "none" and not mt-compact-title-page() {
      set text(font: F-SANS, size: 8.5pt, fill: C-MUTED)
      block(width: 100%, inset: (bottom: 6pt), stroke: (bottom: 0.5pt + C-RULE),
        mt-running-head(doc-title, doc-date, role))
    }
  },
  footer: context {
    if mt-page-role() != "cover" and mt-page-numbers != false {
      set align(center)
      set text(font: F-SANS, size: 9pt, fill: C-MUTED)
      mt-page-number()
    }
  },
)

#set text(font: F-SERIF, size: 10.8pt, fill: C-INK, lang: "{{DOC_LANG}}")
#set par(leading: mt-density(if mt-lang == "zh" { 0.86em } else { 0.78em }), spacing: mt-density(0.95em), justify: true)
#set heading(numbering: mt-heading-numbering(pattern: "1.1", depth: 3, accent: C-LINK))
#show strong: set text(font: F-STRONG)
#show emph: set text(font: F-EMPH)

#show heading: it => {
  set text(font: F-SANS, fill: if it.level == 3 { C-LINK } else if it.level > 4 { C-MUTED } else { C-INK })
  block(above: mt-density(if it.level == 1 { 24pt } else { 17pt }),
    below: mt-density(if it.level == 1 { 13pt } else { 9pt }), sticky: true, it)
}
#show heading.where(level: 1): it => {
  mt-chapter-start(it)
  set text(size: if mt-compact { 16pt } else { 19pt }, weight: "bold")
  it
}
#show heading.where(level: 2): set text(size: 13.5pt, weight: "bold")
#show heading.where(level: 3): set text(size: 12pt, weight: "semibold")
#show heading.where(level: 4): set text(size: 10.8pt, weight: "semibold")
#show heading.where(level: 5): set text(size: 10.3pt, weight: "semibold", fill: C-MUTED)
#show heading.where(level: 6): set text(size: 10pt, weight: "regular", fill: C-MUTED)

#set raw(theme: MT-DARK-THEME) if not mt-print and not mt-mono
#show raw.where(block: false): set text(font: F-MONO, size: 9.2pt, fill: if mt-mono { black } else { C-INLINE })
#show raw.where(block: false): it => mt-inline-code(it, if mt-print { mt-color("#F2F4F7") } else { mt-color("#EFEAE1") }, radius: 3pt)
#show raw.where(block: true): it => block(
  width: 100%,
  above: 1em,
  below: 1.05em,
  fill: C-CODE-BG,
  stroke: if mt-print { 0.6pt + C-RULE } else { none },
  inset: (x: 13pt, y: 11pt),
  radius: 4pt,
  breakable: true,
  text(
    font: F-MONO,
    size: 9.2pt,
    fill: C-CODE-FG,
    mt-code-block(it, if mt-print or mt-mono { C-MUTED } else { mt-color("#CAB9A9") }, label-font: F-SANS),
  ),
)

// External and internal anchor links get a subtle underline for print legibility.
// TOC entries link to page locations and keep the body ink.
#show link: it => if type(it.dest) in (str, label) {
  underline(stroke: 0.4pt + C-ACCENT.lighten(20%), offset: 2pt, text(fill: C-LINK, it))
} else { it }
#show quote: it => block(
  width: 100%,
  above: 1em,
  below: 1.05em,
  inset: (left: 13pt, right: 7pt, y: 5pt),
  stroke: (left: 2pt + C-ACCENT),
  text(font: F-EMPH, fill: mt-color("#544A41"), it.body),
)

#set highlight(fill: mt-color("#FCE8A6"))
#set line(stroke: 0.6pt + C-RULE)

#set table(
  stroke: (x, y) => if y == 0 { (top: 1pt + C-ACCENT, bottom: 0.5pt + C-RULE) } else { (bottom: 0.5pt + C-RULE) },
  fill: (x, y) => if y == 0 { if mt-print { mt-color("#F5F5F5") } else { C-TINT } } else if not mt-print and calc.even(y) { mt-color("#F8F5EF") },
  inset: (x: if mt-paper == "a5" { 4pt } else { 8pt }, y: mt-density(7pt)),
)
#show table: set block(above: 1em, below: 1.05em)
#show table: set text(size: 9.8pt)
#let mt-table-head-style = (font: F-SANS, weight: "bold", fill: C-TABLE-INK)
#show table.cell.where(y: 0): set text(..mt-table-head-style)

#show figure.caption: set text(font: F-SANS, size: 9pt, fill: C-MUTED)
#set footnote.entry(separator: line(length: 28%, stroke: 0.5pt + C-RULE), gap: 0.5em)
#show footnote.entry: set text(size: 8.8pt)

#set outline.entry(fill: repeat[ #text(fill: mt-color("#BDB1A5"))[·] ])
#show outline.entry: it => mt-outline-entry(it, F-SANS, C-INK, mt-color("#514941"))

#let callout(kind: "note", body) = mt-callout-box(
  kind,
  body,
  palette: (
    note: (mt-color("#4A6B8A"), mt-color("#F1F4F7")),
    tip: (mt-color("#467554"), mt-color("#F0F5F1")),
    important: (C-LINK, C-CARD),
    warning: (mt-color("#8C5310"), mt-color("#FAF4E9")),
    caution: (mt-color("#AD3A32"), mt-color("#FAEEED")),
  ),
  label-font: F-SANS,
  label-size: 9.2pt,
  inset: (x: 13pt, y: mt-density(10pt)),
  radius: (right: 3pt),
)

#if show-cover [
  #set text(font: F-SANS, size: 10pt)
  #let head = block(width: 100%, inset: (bottom: 11pt), stroke: (bottom: 0.55pt + C-RULE), {
    mt-imprint([#box(width: 24pt, height: 3pt, baseline: -2pt, fill: C-ACCENT)#h(9pt)#text(weight: "semibold", doc-org)],
      text(font: F-MONO, size: 10pt, fill: C-LINK, mt-document-id))
  })
  #let title(w, factor) = {
    let display = calc.max(22pt, calc.min(w / 13, 34pt)) * factor
    set par(leading: 0.45 * display)
    mt-balanced-title(text(size: display, weight: "bold", doc-title))
    if doc-subtitle != "" {
      v(15pt)
      set par(leading: 0.65em)
      mt-balanced-title(text(font: F-SERIF, size: 13.5pt, fill: C-MUTED, doc-subtitle))
    }
  }
  // A family of cubic curves interpolates between two contour lines.
  // Local coordinates keep the drawing inside the live area on any paper.
  #let landscape(w, h) = {
    let d = calc.min(w * 0.2, h * 0.4)
    place(top + left, dx: 0.74 * w - d/2, dy: 0.055 * h, circle(
      radius: d/2, fill: if mt-print { none } else { C-ACCENT }, stroke: 1pt + C-ACCENT))
    let count = if mt-print { 22 } else { 32 }
    for i in range(count + 1) {
      let t = i / count
      let y(a, b) = (a + (b - a) * t) * h
      place(top + left, curve(
        stroke: 0.75pt + C-ACCENT.darken(t * 34%),
        curve.move((0pt, y(0.41, 0.92))),
        curve.cubic((w * 0.20, y(0.45, 0.94)), (w * 0.23, y(0.04, 0.56)), (w * 0.43, y(0.26, 0.68))),
        curve.cubic((w * 0.68, y(0.53, 0.83)), (w * 0.73, y(0.94, 0.33)), (w, y(0.59, 0.29))),
      ))
    }
  }
  #let credits = block(width: 100%, inset: (top: 13pt), stroke: (top: 0.65pt + C-RULE), {
    let details = (doc-version, doc-status, doc-date).filter(s => s != "").join("  ·  ")
    mt-imprint(text(weight: "semibold", doc-author), text(fill: C-MUTED, details))
  })
  #mt-cover(head, title, landscape, credits)
  #pagebreak(weak: true)
]

#if show-toc [
  #context if query(heading.where(outlined: true)).any(h => h.level <= toc-depth) [
    #mt-front-start
    #counter(page).update(1)
    #outline(title: text(font: F-SANS, size: 21pt, weight: "bold")[{{TOC_TITLE}}], depth: toc-depth, indent: auto)
    #pagebreak()
  ]
]

#mt-body-start
#counter(page).update(1)
#if mt-compact {
  mt-title-block(doc-title, doc-subtitle, (mt-document-id, doc-org, doc-author, doc-version, doc-status, doc-date), F-SANS, C-ACCENT, ink: C-INK)
}

{{BODY}}
