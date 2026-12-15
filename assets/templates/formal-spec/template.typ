// MarkType Builtin Template: Formal Spec
#let F-SONG = ("Times New Roman", "SimSun", "Noto Serif CJK SC", "Microsoft YaHei")
#let F-HEI = ("Segoe UI", "SimHei", "Noto Sans CJK SC", "Microsoft YaHei")
#let F-MONO = ("Consolas", "Noto Sans CJK SC", "Microsoft YaHei")

#let C-TITLE = rgb("#1F3A5F")
#let C-MUTED = rgb("#595959")
#let C-RULE = rgb("#1A1A1A")
#let C-FAINT = rgb("#D0D5DD")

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
  margin: 2.5cm,
  header: context {
    if counter(page).get().first() > 1 {
      set text(font: F-HEI, size: 8.5pt, fill: C-MUTED)
      block(
        width: 100%,
        below: 4pt,
        stroke: (bottom: 0.4pt + C-FAINT),
        inset: (bottom: 4pt),
        grid(columns: (1fr, auto), [#doc-title], [#doc-date]),
      )
    }
  },
  footer: context {
    if not show-cover or counter(page).get().first() > 1 {
      set align(center)
      set text(font: F-SONG, size: 9pt, fill: C-MUTED)
      [— #counter(page).display("1") —]
    }
  },
)

#set text(font: F-SONG, size: 11.5pt, fill: black, lang: "{{DOC_LANG}}")
#set par(leading: 0.85em, spacing: 1.0em, justify: true)
#set heading(numbering: "1.1.1")

#show heading: it => {
  set text(font: F-HEI, fill: C-TITLE)
  block(above: 1.4em, below: 0.7em, sticky: true, it)
}
#show heading.where(level: 1): set text(size: 16pt, weight: "bold")
#show heading.where(level: 2): set text(size: 13.5pt, weight: "bold")
#show heading.where(level: 3): set text(size: 11.5pt, weight: "bold")

#show raw.where(block: false): box.with(
  fill: rgb("#F2F4F7"),
  inset: (x: 3pt, y: 0pt),
  outset: (y: 2pt),
  radius: 2pt,
)
#show raw.where(block: false): set text(font: F-MONO, size: 9.5pt)
#show raw.where(block: true): it => block(
  width: 100%,
  fill: rgb("#F6F8FA"),
  stroke: 0.6pt + C-FAINT,
  inset: 10pt,
  radius: 3pt,
  breakable: true,
  text(font: F-MONO, size: 8.8pt, it),
)

#show quote: it => block(
  width: 100%,
  inset: (left: 12pt, y: 4pt),
  stroke: (left: 2pt + C-TITLE),
  text(fill: C-MUTED, it.body),
)

#let mark-highlight(body) = highlight(fill: rgb("#FFF0A5"), body)

#let callout(kind: "note", body) = {
  let palette = (
    note: (rgb("#1F3A5F"), rgb("#F3F6FA"), "{{NOTE_LABEL}}"),
    tip: (rgb("#2E6B3F"), rgb("#F2F8F4"), "{{TIP_LABEL}}"),
    important: (rgb("#5B3A8C"), rgb("#F6F3FA"), "{{IMPORTANT_LABEL}}"),
    warning: (rgb("#9A5B00"), rgb("#FCF7EE"), "{{WARNING_LABEL}}"),
    caution: (rgb("#9B1C1C"), rgb("#FCF2F2"), "{{CAUTION_LABEL}}"),
  )
  let (accent, bg, label) = palette.at(kind, default: palette.at("note"))
  block(
    width: 100%, above: 12pt, below: 12pt, breakable: true,
    fill: bg, stroke: (left: 2.5pt + accent),
    inset: (left: 13pt, right: 11pt, y: 9pt),
    {
      block(above: 0pt, below: 4pt, sticky: true, text(font: F-HEI, size: 10pt, weight: "bold", fill: accent)[#label])
      body
    },
  )
}

#if show-cover [
  #v(2.8cm)
  #line(length: 100%, stroke: 1.8pt + C-RULE)
  #v(2pt)
  #line(length: 100%, stroke: 0.6pt + C-RULE)
  #v(1.6cm)
  #align(center)[
    #text(font: F-HEI, size: 24pt, weight: "bold", fill: C-TITLE)[#doc-title]
    #if doc-subtitle != "" [
      #v(0.5cm)
      #text(font: F-SONG, size: 13pt, fill: C-MUTED)[#doc-subtitle]
    ]
  ]
  #v(2.2cm)
  #line(length: 100%, stroke: 0.6pt + C-RULE)
  #v(2pt)
  #line(length: 100%, stroke: 1.8pt + C-RULE)
  #v(1fr)
  #align(center)[
    #text(font: F-SONG, size: 11pt, fill: C-MUTED)[
      #if doc-author != "" { [{{AUTHOR_LABEL}}#doc-author \ ] }
      {{DATE_LABEL}}#doc-date
    ]
  ]
  #v(1.2cm)
  #pagebreak()
]

#if show-toc [
  #outline(title: text(font: F-HEI, size: 15pt, weight: "bold")[{{TOC_TITLE}}], depth: toc-depth, indent: auto)
  #pagebreak()
]

{{BODY}}
