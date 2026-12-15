// ===== MarkType shared prelude =====
// Injected before built-in templates and derived custom templates. Templates may
// shadow any `mt-*` binding or override any default set/show rule declared here.
#let mt-font-serif = {{FONT_SERIF}}
#let mt-font-sans = {{FONT_SANS}}
#let mt-font-mono = {{FONT_MONO}}
#let mt-font-strong-serif = {{FONT_STRONG_SERIF}}
#let mt-font-emph-serif = {{FONT_EMPH_SERIF}}
#let mt-font-song = {{FONT_SONG}}
#let mt-font-hei = {{FONT_HEI}}
#let mt-font-strong-song = {{FONT_STRONG_SONG}}
#let mt-font-emph-song = {{FONT_EMPH_SONG}}
#let mt-font-emph-sans = {{FONT_EMPH_SANS}}

#let mt-lang = "{{DOC_LANG}}"
#let mt-paper = "{{PAPER}}"
#let mt-margin = {{PAGE_MARGIN}}
#let mt-print = {{PRINT_FRIENDLY}}
#let mt-mono = {{MONOCHROME}}
#let mt-number-figures = {{NUMBER_FIGURES}}
#let mt-compact = {{COMPACT}}
#let mt-spacious = {{SPACIOUS}}
#let mt-duplex = {{DUPLEX}}
#let mt-header = "{{HEADER}}"
#let mt-page-numbers = {{PAGE_NUMBERS}}
#let mt-document-id = "{{DOCUMENT_ID}}"
#let mt-color(hex) = if mt-mono { luma(rgb(hex)) } else { rgb(hex) }
#let mt-density(normal) = if mt-compact { normal * 0.82 } else if mt-spacious { normal * 1.22 } else { normal }
// Add a binding allowance only on the inner edge of each spread.
#let mt-page-margin = if mt-duplex {
  let m = if type(mt-margin) == dictionary { mt-margin } else { (x: mt-margin, y: mt-margin) }
  let x = m.at("x", default: 2.4cm)
  let y = m.at("y", default: 2.4cm)
  (inside: m.at("left", default: x) + 5mm, outside: m.at("right", default: x),
   top: m.at("top", default: y), bottom: m.at("bottom", default: y))
} else { mt-margin }
#let mt-wrap-code = {{WRAP_CODE}}
#let mt-code-language = {{CODE_LANGUAGE}}
#let mt-line-numbers = {{LINE_NUMBERS}}
#let mt-chapter-break = {{CHAPTER_BREAK}}
#let mt-labels = (
  toc: "{{TOC_TITLE}}",
  note: "{{NOTE_LABEL}}",
  tip: "{{TIP_LABEL}}",
  important: "{{IMPORTANT_LABEL}}",
  warning: "{{WARNING_LABEL}}",
  caution: "{{CAUTION_LABEL}}",
  author: "{{AUTHOR_LABEL}}",
  date: "{{DATE_LABEL}}",
  version: "{{VERSION_LABEL}}",
  organization: "{{ORG_LABEL}}",
  status: "{{STATUS_LABEL}}",
)

// "A, B；C" -> ("A", "B", "C"). An empty string yields () so the PDF
// metadata never contains a blank author entry.
#let mt-authors(s) = s.split(regex("\s*[,;，；、]\s*")).map(str.trim).filter(a => a != "")

// Number headings up to `depth` levels. Deeper headings stay unnumbered so
// documents never end up with labels such as "1.2.3.4.5".
#let mt-heading-numbering(pattern: "1.1", depth: 3, accent: none) = (..nums) => {
  let n = nums.pos()
  if n.len() <= depth {
    let number = numbering(pattern, ..n)
    if accent == none { number } else { text(fill: accent, number) }
  }
}

// Keep formatting in short running heads. For long ones, fit the longest
// readable prefix instead of clipping a wrapped box at its last baseline.
#let mt-plain(it) = {
  if type(it) == str { it }
  else if type(it) != content { "" }
  else if it.has("text") { it.text }
  else if it.has("children") { it.children.map(mt-plain).join("") }
  else if it.has("child") { mt-plain(it.child) }
  else if it.has("body") { mt-plain(it.body) }
  else { " " }
}
#let mt-clamp-line(body) = layout(size => {
  let full = measure(body)
  if full.width <= size.width and full.height <= 1.4em.to-absolute() {
    body
  } else if measure("…").width <= size.width {
    let chars = mt-plain(body).clusters()
    let lo = 0
    let hi = chars.len()
    while lo < hi {
      let mid = calc.ceil((lo + hi) / 2)
      if measure(chars.slice(0, mid).join("") + "…").width <= size.width {
        lo = mid
      } else {
        hi = mid - 1
      }
    }
    chars.slice(0, lo).join("").trim() + "…"
  }
})

// Break identifiers at case changes and punctuation first, then split
// exceptionally long runs in small groups. Boxes do not insert characters
// into the copied text or change the PDF's heading/bookmark strings.
#let mt-code-pieces(s, step) = s.clusters().chunks(step).map(part => box(part.join())).join()
#let mt-wrap-ids(body, width: none) = {
  let limit = if width == none { 9em } else { width }
  let pattern = regex("[A-Za-z0-9_./:?#%&=@+~-]" + if width == none { "{16,}" } else { "{8,}" })
  show pattern: word => context {
    if width != none and measure(word).width <= width { return word }
    for part in word.text.matches(regex("[A-Z]*[a-z]+|[A-Z]+|[0-9]+|.")) {
      if measure(part.text).width > limit.to-absolute() {
        mt-code-pieces(part.text, 3)
      } else { box(part.text) }
    }
  }
  body
}
#show heading: mt-wrap-ids

// Balance multi-line cover titles without inserting manual breaks into the
// title. Only split an identifier when the word itself exceeds a full line.
#let mt-balanced-title(body) = layout(size => {
  set par(justify: false, first-line-indent: 0pt)
  set text(hyphenate: false)
  // Measure the same break opportunities that appear in the final title.
  let body = mt-wrap-ids(body, width: size.width)
  let hi = size.width
  if measure(body).width > hi {
    let lo = hi * 0.5
    let target = measure(body, width: hi).height
    for _ in range(8) {
      let mid = (lo + hi) / 2
      let m = measure(body, width: mid)
      if m.height <= target and m.width <= mid { hi = mid } else { lo = mid }
    }
  }
  block(width: hi, above: 0pt, below: 0pt, body)
})

// Keep the cover in normal flow. A long title, extra metadata or a smaller
// sheet takes space from the artwork first, never from the title or credits.
#let mt-cover(head, title, artwork, credits, aspect: 0.52, art-first: false) = layout(size => {
  set par(justify: false, first-line-indent: 0pt, spacing: 0pt, leading: 0.65em)
  let panel(body) = block(width: 100%, above: 0pt, below: 0pt, body)
  let heading = panel(title(size.width, 1))
  let top = panel(head)
  let bottom = panel(credits)
  if measure(heading, width: size.width).height > 0.28 * size.height {
    heading = panel(title(size.width, 0.8))
  }
  let used = (heading, top, bottom).map(it => measure(it, width: size.width).height).sum()
  let room = calc.max(0pt, size.height - used - 32pt)
  let height = calc.min(size.width * aspect, room * 0.68)
  let picture = if height >= 40pt {
    block(width: 100%, height: height, above: 0pt, below: 0pt, clip: true,
      artwork(size.width, height))
  }
  top
  v(if art-first { 0.85fr } else { 1.1fr })
  if art-first { picture } else { heading }
  v(if art-first { 0.65fr } else { 0.9fr })
  if art-first { heading } else { picture }
  v(if art-first { 1.5fr } else { 0.8fr })
  bottom
})

// Two aligned groups on wide pages, stacked when a byline needs more space.
#let mt-imprint(primary, secondary) = layout(size => {
  if measure(primary).width + measure(secondary).width + 12pt <= size.width {
    grid(columns: (1fr, auto), column-gutter: 12pt, align: (left, right), primary, secondary)
  } else {
    stack(dir: ttb, spacing: 6pt, mt-wrap-ids(primary), mt-wrap-ids(secondary))
  }
})

// Keep the native outline entry and its link, page label and hanging indent.
#let mt-outline-entry(it, font, ink, muted, compact: false) = {
  let major = it.level == 1
  set text(font: font, fill: if major { ink } else { muted },
    size: if compact { 9.5pt } else if major { 12pt } else if it.level == 2 { 10.5pt } else { 9.5pt },
    weight: if major { "bold" } else { "regular" })
  block(
    above: if compact { 5pt } else if major { 24pt } else { 13pt },
    below: if compact { 4pt } else { 9pt },
    mt-wrap-ids(it),
  )
}

// Section markers placed by templates. They let headers and footers tell the
// cover, the front matter (TOC) and the body apart.
#let mt-front-start = [#metadata("mt-front")<mt-front-start>]
#let mt-body-start = [#metadata("mt-body")<mt-body-start>]

// A masthead shares the first chapter's page, even with explicit page breaks.
// Unnumbered report headings do not increment the heading counter.
#let mt-chapter-start(it, masthead: mt-compact) = {
  if mt-chapter-break and it.outlined {
    if masthead {
      context {
        let chapters = query(heading.where(level: 1, outlined: true))
        if chapters.len() > 0 and it.location() != chapters.first().location() {
          pagebreak(weak: true)
        }
      }
    } else { pagebreak(weak: true) }
  }
}

// In a header the page counter has not yet been reset by the body. Use
// physical locations to identify the title page after any revision history.
#let mt-compact-title-page() = mt-compact and query(<mt-body-start>).any(
  marker => marker.location().page() == here().page()
)

// Role of the current page: "cover", "front" or "body". Call inside context.
#let mt-page-role() = {
  if {{COVER_ONLY}} { return "cover" }
  let first-page(label) = {
    let found = query(label)
    if found.len() > 0 { found.first().location().page() } else { none }
  }
  let page = here().page()
  let body = first-page(<mt-body-start>)
  let front = first-page(<mt-front-start>)
  if body == none and front == none { "body" } else if body != none and page >= body { "body" } else if (
    front != none and page >= front
  ) { "front" } else { "cover" }
}

// Page label: roman numerals for front matter, arabic (optionally "n / N")
// for the body. Templates reset the page counter at each section start, so
// the total only counts body pages.
#let mt-page-number(pattern: "1 / 1", both: true) = context {
  if mt-page-numbers == false { return none }
  let role = mt-page-role()
  if role == "body" {
    counter(page).display(pattern, both: both)
  } else if role == "front" {
    counter(page).display("i")
  }
}

// Current top-level heading for running headers: falls back to the highest
// heading level present when no level-1 heading exists, and optionally hides
// on chapter-opening pages when `hide-on-start` is enabled. Call in context.
#let mt-running-heading(fallback, hide-on-start: false) = {
  let page = here().page()
  let all-h = query(heading.where(outlined: true))
  if all-h.len() == 0 { return fallback }
  let top-lvl = calc.min(..all-h.map(h => h.level))
  let all = all-h.filter(h => h.level == top-lvl)
  let on-page = all.filter(hd => hd.location().page() == page)
  let before = all.filter(hd => hd.location().page() < page)
  if hide-on-start and on-page.len() > 0 { return [] }
  let hd = if on-page.len() > 0 { on-page.first() } else if before.len() > 0 { before.last() } else { none }
  if hd == none { return fallback }
  let num = if hd.numbering != none {
    numbering(hd.numbering, ..counter(heading).at(hd.location()))
  }
  if num == none or num == [] { hd.body } else { [#num#h(0.6em)#hd.body] }
}

// A short document can keep its metadata without an independent cover.
#let mt-title-block(title, subtitle, byline, font, accent, centered: false, ink: none) = {
  set par(justify: false, first-line-indent: 0pt, spacing: 0pt, leading: 0.6em)
  block(width: 100%, below: 16pt, sticky: true, inset: (y: 12pt),
    stroke: (top: 1.65pt + accent, bottom: 0.5pt + accent.lighten(55%)), {
      set align(center) if centered
      mt-balanced-title(text(font: font, size: 19pt, weight: "bold", fill: if ink == none { accent } else { ink }, title))
      if subtitle != "" {
        v(7pt)
        mt-balanced-title(text(size: 11pt, subtitle))
      }
      let line = byline.filter(s => s != "").join("  ·  ")
      if line != "" {
        v(8pt)
        text(font: font, size: 9pt, fill: luma(86), mt-wrap-ids(line))
      }
    })
}

#let mt-running-head(title, date, role) = {
  let chapter = if role == "body" and mt-header in ("auto", "chapter") {
    mt-running-heading(date, hide-on-start: mt-header == "auto" and mt-chapter-break)
  } else { date }
  if mt-header == "auto" {
    grid(columns: (1fr, 1fr), column-gutter: 12pt, align: (left, right),
      mt-clamp-line(title), mt-clamp-line(chapter))
  } else if mt-header != "none" {
    mt-clamp-line(if mt-header == "title" { title } else if mt-header == "date" { date } else { chapter })
  }
}

// Vector task-list checkbox using Typst 0.14 curve primitives.
#let mt-checkbox(checked, accent: rgb("#4A6B8A"), border: rgb("#B8B0A4")) = box(
  width: 0.82em,
  height: 0.82em,
  baseline: 0.12em,
  radius: 1.6pt,
  fill: if checked { accent } else { white },
  stroke: 0.75pt + if checked { accent } else { border },
  if checked {
    place(
      dx: 0.16em,
      dy: 0.17em,
      curve(
        stroke: (paint: white, thickness: 1.1pt, cap: "round", join: "round"),
        curve.move((0em, 0.24em)),
        curve.line((0.18em, 0.42em)),
        curve.line((0.48em, 0.06em)),
      ),
    )
  },
)
#let mt-task(checked) = mt-checkbox(checked)

// Shared callout card. Templates provide colors and spacing.
#let mt-callout-box(
  kind,
  body,
  palette: (:),
  label-font: none,
  label-size: 9.5pt,
  rest-stroke: none,
  radius: (right: 4pt),
  inset: (left: 12pt, right: 11pt, y: 8.5pt),
  above: 11pt,
  below: 12pt,
) = {
  let (accent, bg) = palette.at(kind, default: palette.at("note"))
  let label = text(size: label-size, weight: "bold", fill: accent, mt-labels.at(kind, default: mt-labels.note))
  if label-font != none { label = text(font: label-font, label) }
  block(
    width: 100%,
    above: above,
    below: below,
    breakable: true,
    fill: bg,
    stroke: (left: 2.5pt + accent, rest: rest-stroke),
    radius: radius,
    inset: inset,
    {
      set par(first-line-indent: 0em, leading: 0.72em, spacing: 0.65em)
      block(above: 0pt, below: 6pt, sticky: true, label)
      body
    },
  )
}

// Backwards-compatible alias for older templates.
#let mark-highlight(body) = highlight(body)

// Clamp tall vertical images/diagrams so they never overflow past the footer.
#show image: it => context {
  let m = measure(it)
  let max-h = if type(page.height) == length { page.height * 0.72 } else { m.height }
  if m.height > max-h and m.height > 0pt {
    let ratio = max-h / m.height
    scale(x: ratio * 100%, y: ratio * 100%, reflow: true, it)
  } else {
    it
  }
}

// Add comfortable spacing around display equations and scale down overly wide ones.
#show math.equation.where(block: true): it => block(
  width: 100%,
  above: 1.05em,
  below: 1.05em,
  layout(size => {
    let m = measure(it)
    if m.width > size.width and m.width > 0pt {
      let ratio = size.width / m.width
      scale(x: ratio * 100%, y: ratio * 100%, reflow: true, it)
    } else {
      it
    }
  }),
)

#let mt-inline-code(it, bg, radius: 2pt) = {
  let fill = if mt-mono { luma(242) } else { bg }
  if it.text.len() <= 6 {
    return box(fill: fill, radius: radius, inset: (x: 2.5pt), outset: (y: 1.5pt), it)
  }
  show raw.line: ln => {
    show regex("\S{4,}"): word => mt-code-pieces(word.text, 2)
    ln.body
  }
  // Adjacent highlights must not paint over the previous chunk's last glyph.
  highlight(fill: fill, extent: 0pt, top-edge: 0.9em, bottom-edge: -0.27em, it)
}

// Keep Typst's highlighted raw.line bodies intact. Each logical line owns
// one number, including empty lines, no matter how often the text wraps.
#let mt-code-block(it, label-color, label-font: mt-font-sans) = {
  set par(justify: false, first-line-indent: 0pt, leading: 0.62em, spacing: 0pt)
  if mt-code-language and it.lang != none and it.lang != "" {
    block(above: 0pt, below: 8pt, sticky: true, {
      set text(font: label-font, size: 7.8pt, weight: "bold", tracking: 0.09em, fill: label-color)
      mt-clamp-line(upper(it.lang))
    })
  }
  layout(size => {
    show raw.line: ln => context {
      let gutter = if mt-line-numbers { measure(str(ln.count)).width + 1.3em.to-absolute() } else { 0pt }
      let room = calc.max(1pt, size.width - gutter)
      let width = measure(ln.body).width
      let code = if ln.text == "" {
        box(height: 0.72em)
      } else if width <= room {
        ln.body
      } else if mt-wrap-code {
        // Reserve a hanging indent without indenting the first visual line.
        block(inset: (left: 1.5em), above: 0pt, below: 0pt, {
          show regex("\S+"): word => mt-code-pieces(word.text, 10)
          h(-1.5em) + ln.body
        })
      } else {
        // No wrap: fit only the overlong line, never crop its end.
        box(text(size: (room / width) * 0.99em, ln.body))
      }
      grid(
        columns: (gutter, 1fr),
        if mt-line-numbers {
          block(inset: (right: 1em), align(right, text(fill: label-color, str(ln.number))))
        },
        code,
      )
    }
    it
  })
}

// Neutral defaults. Templates override them with their own palette.
#set raw(tab-size: 4)
#set raw(theme: none) if mt-mono
#set line(stroke: 0.6pt + luma(200))
#set table(stroke: 0.5pt + luma(200), inset: (x: 7pt, y: 5pt))
#show table.cell.where(y: 0): set text(weight: "bold")
#show table: set par(justify: false, first-line-indent: 0em)
#show table: it => {
  // Unquoted identifiers and URLs need break points in narrow cells too.
  show regex("[A-Za-z0-9_./:?#%&=+-]{12,}"): word => mt-code-pieces(word.text, 2)
  it
}
#show figure: set block(above: 1.1em, below: 1.15em)
#show figure: set par(first-line-indent: 0em)
#show figure.caption: set text(size: 0.9em)
#set highlight(fill: rgb("#FCE8A6"))

// Keep native figure and display-equation counters separate. Resolve links
// after layout, when missing images and inline math have been excluded.
#show math.equation.where(block: true): set math.equation(numbering: "(1)") if mt-number-figures
#let mt-ref(kind, n, body) = context {
  let target = if kind == "tbl" {
    label("mt-tbl-" + str(n))
  } else if kind == "fig" {
    figure.where(kind: image)
  } else {
    math.equation.where(block: true)
  }
  let items = query(target)
  let index = if kind == "tbl" { 0 } else { n - 1 }
  if index < items.len() {
    link(items.at(index).location(), underline(stroke: 0.4pt, offset: 2pt, body))
  } else { body }
}

// Only generated numbered tables have an extra row. Shift the active
// template's header and stripe styling locally, leaving other tables alone.
#let mt-numbered-table(style, body) = context {
  let shifted(v) = if type(v) == function {
    (x, y) => if y > 0 { v(x, y - 1) }
  } else { v }
  set table(stroke: shifted(table.stroke), fill: shifted(table.fill))
  show table.cell.where(y: 1): set text(..style)
  body
}

// The caption is inside the repeating header, so a page break carries both
// the continuation notice and the original column names to the next page.
#let mt-table-caption(n, cols) = table.cell(
  colspan: cols, align: center, stroke: none, fill: none, inset: (bottom: 6pt),
  context {
    let start = query(label("mt-tbl-" + str(n)))
    let cont = start.len() > 0 and start.first().location().page() < here().page()
    set text(font: mt-font-sans, size: 0.92em, weight: "regular", fill: luma(85))
    if mt-lang == "zh" {
      if cont { [续表 #n] } else { [表 #n] }
    } else {
      if cont { [Table #n (continued)] } else { [Table #n] }
    }
  },
)
// ===== End of MarkType prelude =====
