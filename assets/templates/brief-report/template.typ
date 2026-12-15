// MarkType Builtin Template: Brief Report
#let F-SANS = ("Segoe UI", "Noto Sans CJK SC", "Microsoft YaHei", "DengXian")
#let F-SERIF = ("Georgia", "Noto Serif CJK SC", "SimSun", "Microsoft YaHei")
#let F-MONO = ("Consolas", "Noto Sans CJK SC", "Microsoft YaHei")

#let C-PAPER = rgb("#FAFAF7")
#let C-CARD = rgb("#F2F4F2")
#let C-INK = rgb("#171C1B")
#let C-MUTED = rgb("#646D6B")
#let C-RULE = rgb("#DFE4E1")
#let C-ACCENT = rgb("#3A6B68")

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
  margin: (top: 1.9cm, bottom: 1.9cm, left: 2.1cm, right: 2.1cm),
  footer: context {
    set text(font: F-SANS, size: 8.2pt, fill: C-MUTED)
    grid(columns: (1fr, auto), [#doc-title], counter(page).display("1 / 1", both: true))
  },
)

#set text(font: F-SANS, size: 10pt, fill: C-INK, lang: "{{DOC_LANG}}")
#set par(leading: 0.72em, spacing: 0.8em, justify: false)
#set heading(numbering: none)

#show heading: it => block(above: 1.15em, below: 0.5em, sticky: true, text(fill: C-ACCENT, it))
#show heading.where(level: 1): set text(size: 14.5pt, weight: "bold")
#show heading.where(level: 2): set text(size: 12pt, weight: "bold")
#show heading.where(level: 3): set text(size: 10.5pt, weight: "semibold")

#show raw.where(block: false): box.with(
  fill: rgb("#E9ECEA"),
  inset: (x: 3pt, y: 0pt),
  outset: (y: 2pt),
  radius: 2.5pt,
)
#show raw.where(block: false): set text(font: F-MONO, size: 9pt)
#show raw.where(block: true): it => block(
  width: 100%,
  fill: rgb("#F3F5F3"),
  stroke: 0.6pt + C-RULE,
  inset: 9pt,
  radius: 4pt,
  breakable: true,
  text(font: F-MONO, size: 8.5pt, it),
)

#show quote: it => block(
  width: 100%,
  fill: C-CARD,
  inset: (left: 10pt, right: 8pt, y: 6pt),
  stroke: (left: 2.5pt + C-ACCENT),
  text(fill: C-MUTED, it.body),
)

#let mark-highlight(body) = highlight(fill: rgb("#FCE8A6"), body)

#let callout(kind: "note", body) = {
  let palette = (
    note: (rgb("#3A6B68"), rgb("#EFF4F3"), "{{NOTE_LABEL}}"),
    tip: (rgb("#4A7556"), rgb("#EFF4F0"), "{{TIP_LABEL}}"),
    important: (rgb("#486284"), rgb("#EFF2F6"), "{{IMPORTANT_LABEL}}"),
    warning: (rgb("#A6752A"), rgb("#F7F3EA"), "{{WARNING_LABEL}}"),
    caution: (rgb("#A84B42"), rgb("#F7EEED"), "{{CAUTION_LABEL}}"),
  )
  let (accent, bg, label) = palette.at(kind, default: palette.at("note"))
  block(
    width: 100%, above: 9pt, below: 10pt, breakable: true,
    fill: bg, stroke: (left: 2.5pt + accent, rest: 0.5pt + C-RULE),
    radius: (right: 4pt), inset: (left: 11pt, right: 10pt, y: 7.5pt),
    {
      block(above: 0pt, below: 3pt, sticky: true, text(size: 9pt, weight: "bold", fill: accent)[#label])
      body
    },
  )
}

#if show-cover [
  #v(2cm)
  #text(font: F-SERIF, size: 22pt, weight: "bold")[#doc-title]
  #v(0.5cm)
  #text(fill: C-MUTED)[#doc-author · #doc-date]
  #pagebreak()
] else [
  #block(
    width: 100%,
    fill: C-CARD,
    stroke: (left: 3pt + C-ACCENT, rest: 0.5pt + C-RULE),
    radius: 4pt,
    inset: 12pt,
    below: 14pt,
    {
      text(font: F-SERIF, size: 17pt, weight: "bold", fill: C-INK)[#doc-title]
      if doc-subtitle != "" {
        linebreak()
        text(size: 10pt, fill: C-MUTED)[#doc-subtitle]
      }
      v(4pt)
      text(size: 8.8pt, fill: C-MUTED)[#if doc-author != "" { [#doc-author · ] }#doc-date]
    },
  )
]

#if show-toc [
  #outline(title: [{{TOC_TITLE}}], depth: toc-depth, indent: auto)
  #v(8pt)
]

{{BODY}}
