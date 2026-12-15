// MarkType Builtin Template: Modern Tech Doc
#let F-SERIF = ("Georgia", "Noto Serif CJK SC", "SimSun", "Microsoft YaHei")
#let F-SANS = ("Segoe UI", "Noto Sans CJK SC", "Microsoft YaHei", "DengXian")
#let F-MONO = ("Consolas", "Cascadia Mono", "Noto Sans CJK SC", "Microsoft YaHei")

#let C-PAPER = rgb("#FBF9F5")
#let C-INK = rgb("#1E1D1B")
#let C-MUTED = rgb("#6B6660")
#let C-ACCENT = rgb("#C85A32")
#let C-RULE = rgb("#E5DFD6")
#let C-CODE-BG = rgb("#1B1917")
#let C-CODE-FG = rgb("#F3EFEA")

#let doc-title = "{{DOC_TITLE}}"
#let doc-subtitle = "{{DOC_SUBTITLE}}"
#let doc-author = "{{DOC_AUTHOR}}"
#let doc-date = "{{DOC_DATE}}"
#let show-cover = {{SHOW_COVER}}
#let show-toc = {{SHOW_TOC}}
#let toc-depth = {{TOC_DEPTH}}

#set document(title: doc-title, author: doc-author)
#set page(
  paper: "a4",
  fill: C-PAPER,
  margin: (top: 2.3cm, bottom: 2.3cm, left: 2.4cm, right: 2.4cm),
  header: context {
    if counter(page).get().first() > 1 {
      set text(font: F-SANS, size: 8.5pt, fill: C-MUTED)
      grid(
        columns: (1fr, auto),
        [#doc-title],
        [#doc-date],
      )
    }
  },
  footer: context {
    if not show-cover or counter(page).get().first() > 1 {
      set align(center)
      set text(font: F-SANS, size: 8.5pt, fill: C-MUTED)
      counter(page).display("1 / 1", both: true)
    }
  },
)

#set text(font: F-SERIF, size: 10.8pt, fill: C-INK, lang: "{{DOC_LANG}}")
#set par(leading: 0.78em, spacing: 0.95em, justify: true)
#set heading(numbering: "1.1")

#show heading: it => {
  set text(font: F-SANS, fill: C-INK)
  block(above: 1.35em, below: 0.65em, sticky: true, it)
}
#show heading.where(level: 1): set text(size: 17pt, weight: "bold")
#show heading.where(level: 2): set text(size: 13.5pt, weight: "bold")
#show heading.where(level: 3): set text(size: 11.5pt, weight: "semibold", fill: C-ACCENT)

#show raw.where(block: false): box.with(
  fill: rgb("#EFEAE1"),
  inset: (x: 3.5pt, y: 0pt),
  outset: (y: 2.5pt),
  radius: 3pt,
)
#show raw.where(block: false): set text(font: F-MONO, size: 9.2pt, fill: rgb("#9A3B1B"))
#show raw.where(block: true): it => block(
  width: 100%,
  fill: C-CODE-BG,
  inset: 11pt,
  radius: 5pt,
  breakable: true,
  text(font: F-MONO, size: 8.8pt, fill: C-CODE-FG, it),
)

#show link: set text(fill: C-ACCENT)
#show quote: it => block(
  width: 100%,
  inset: (left: 12pt, y: 4pt),
  stroke: (left: 2.5pt + C-ACCENT),
  text(fill: C-MUTED, it.body),
)

#let mark-highlight(body) = highlight(fill: rgb("#FCE8A6"), body)

#let callout(kind: "note", body) = {
  let palette = (
    note: (rgb("#4A6B8A"), rgb("#F1F4F7"), "{{NOTE_LABEL}}"),
    tip: (rgb("#467554"), rgb("#F0F5F1"), "{{TIP_LABEL}}"),
    important: (rgb("#C85A32"), rgb("#FAF1ED"), "{{IMPORTANT_LABEL}}"),
    warning: (rgb("#A87122"), rgb("#FAF4E9"), "{{WARNING_LABEL}}"),
    caution: (rgb("#AD3A32"), rgb("#FAEEED"), "{{CAUTION_LABEL}}"),
  )
  let (accent, bg, label) = palette.at(kind, default: palette.at("note"))
  block(
    width: 100%,
    above: 11pt,
    below: 12pt,
    breakable: true,
    fill: bg,
    stroke: (left: 2.5pt + accent, rest: 0.5pt + C-RULE),
    radius: (right: 4pt),
    inset: (left: 12pt, right: 11pt, y: 8.5pt),
    {
      block(above: 0pt, below: 4pt, sticky: true, text(font: F-SANS, size: 9.2pt, weight: "bold", fill: accent)[#label])
      set par(leading: 0.72em, spacing: 0.65em)
      body
    },
  )
}

#if show-cover [
  #v(2.6cm)
  #line(length: 48pt, stroke: 2.5pt + C-ACCENT)
  #v(0.8cm)
  #text(font: F-SANS, size: 26pt, weight: "bold", fill: C-INK)[#doc-title]
  #if doc-subtitle != "" [
    #v(0.35cm)
    #text(font: F-SERIF, size: 13pt, fill: C-MUTED)[#doc-subtitle]
  ]
  #v(1.2cm)
  #line(length: 100%, stroke: 0.6pt + C-RULE)
  #v(0.5cm)
  #grid(
    columns: (1fr, auto),
    text(font: F-SANS, size: 10pt, fill: C-MUTED)[#if doc-author != "" { doc-author } else { "MarkType" }],
    text(font: F-SANS, size: 10pt, fill: C-MUTED)[#doc-date],
  )
  #pagebreak()
]

#if show-toc [
  #outline(title: text(font: F-SANS, size: 14pt, weight: "bold")[{{TOC_TITLE}}], depth: toc-depth, indent: auto)
  #pagebreak()
]

{{BODY}}
