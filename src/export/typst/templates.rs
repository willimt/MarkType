//! Built-in and user-defined Typst templates manager.

use super::compiler::escape_typst_string;
use super::frontmatter::{DocumentMetadata, PageMargin, sanitize_doc_lang, sanitize_typst_paper};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};

mod custom;
pub(super) use custom::is_template_file;
pub use custom::{create_template_copy, import_template, scan_templates};

const PRELUDE: &str = include_str!("../../../assets/templates/prelude.typ");

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TemplateDefaults {
    pub show_cover: bool,
    pub show_toc: bool,
    pub toc_depth: u8,
    pub shift_headings: bool,
    pub chapter_break: bool,
    pub print_friendly: bool,
    pub paper: String,
    pub margin: Option<PageMargin>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TemplateLabels {
    pub toc: String,
    pub note: String,
    pub tip: String,
    pub important: String,
    pub warning: String,
    pub caution: String,
    pub author: String,
    pub date: String,
    pub version: String,
    pub organization: String,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateConfig {
    pub id: String,
    pub name: String,
    pub name_en: String,
    pub description: String,
    pub description_en: String,
    pub version: String,
    pub author: String,
    pub tags: Vec<String>,
    pub tags_en: Vec<String>,
    pub builtin: bool,
    /// The original built-in layout, if this is an editable copy.
    pub base_template: String,
    /// The entry file, not its manifest. Embedded templates have no path.
    pub source_path: Option<PathBuf>,
    pub entry_source: String,
    pub defaults: TemplateDefaults,
    pub labels: TemplateLabels,
    pub labels_en: TemplateLabels,
}

impl TemplateConfig {
    /// Editable copies opt in to the same layout rules as their base. Ordinary
    /// Typst templates keep control over title handling and figure counters.
    pub fn layout_family(&self) -> Option<&str> {
        let id = if self.builtin {
            &self.id
        } else {
            &self.base_template
        };
        BUILTINS.iter().find(|b| b.id == id).map(|b| b.id)
    }

    /// An editable copy can retain its manifest after the cover or title
    /// block has been deleted. In doubt, keep the author's opening H1.
    pub(super) fn displays_title(&self, meta: &DocumentMetadata) -> bool {
        let Some(family) = self.layout_family() else {
            return false;
        };
        let cover_only = matches!(family, "tech-doc" | "formal-spec");
        let compact = meta.compact == Some(true);
        if cover_only && !compact && !meta.show_cover {
            return false;
        }
        if self.builtin {
            return true;
        }
        let header = self.header();
        let marker = if cover_only && compact {
            "mt-title-block(doc-title"
        } else {
            "mt-balanced-title("
        };
        header.contains("{{DOC_TITLE}}")
            && code_parts(header).any(|(_, code)| code.contains(marker))
    }

    pub(super) fn supports_numbered_tables(&self) -> bool {
        self.builtin
            || code_parts(self.header()).any(|(_, code)| code.contains("#let mt-table-head-style"))
    }

    fn header(&self) -> &str {
        let source = &self.entry_source;
        &source[..body_slots(source).next().unwrap_or(source.len())]
    }

    pub fn display_name(&self, english: bool) -> &str {
        if english && !self.name_en.is_empty() {
            &self.name_en
        } else {
            &self.name
        }
    }

    pub fn display_description(&self, english: bool) -> &str {
        if english && !self.description_en.is_empty() {
            &self.description_en
        } else {
            &self.description
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct RawManifest {
    id: String,
    base_template: String,
    name: String,
    name_en: String,
    description: String,
    description_en: String,
    version: String,
    author: String,
    tags: Vec<String>,
    tags_en: Vec<String>,
    entry: String,
    defaults: TemplateDefaults,
    labels: TemplateLabels,
    labels_en: TemplateLabels,
}

struct BuiltinSpec {
    id: &'static str,
    manifest: &'static str,
    typst: &'static str,
}

macro_rules! builtin {
    ($id:literal) => {
        BuiltinSpec {
            id: $id,
            manifest: include_str!(concat!("../../../assets/templates/", $id, "/template.json")),
            typst: include_str!(concat!("../../../assets/templates/", $id, "/template.typ")),
        }
    };
}

const BUILTINS: &[BuiltinSpec] = &[
    builtin!("tech-doc"),
    builtin!("formal-spec"),
    builtin!("brief-report"),
    builtin!("ink-essay"),
    builtin!("research-paper"),
    builtin!("field-notes"),
];

/// Accept both packaged templates (template.json + entry file in a subfolder)
/// and standalone .typ files with a body insertion point. For example, a
/// standalone memo.typ in the user's templates folder could contain
///
/// ```typst
/// #set page(margin: 20mm)
/// #let title = "{{DOC_TITLE}}"
/// #align(center)[#strong[#title]]
/// {{BODY}}
/// ```
pub fn list_templates(custom_dir: Option<&Path>) -> Vec<TemplateConfig> {
    scan_templates(custom_dir, false).0
}

pub(super) fn is_builtin(id: &str) -> bool {
    BUILTINS.iter().any(|b| b.id == id)
}

fn builtin_templates() -> Vec<TemplateConfig> {
    let mut out = Vec::new();
    for b in BUILTINS {
        if let Ok(m) = serde_json::from_str::<RawManifest>(b.manifest) {
            out.push(TemplateConfig {
                id: if m.id.is_empty() {
                    b.id.to_owned()
                } else {
                    m.id
                },
                name: m.name,
                name_en: m.name_en,
                description: m.description,
                description_en: m.description_en,
                version: m.version,
                author: m.author,
                tags: m.tags,
                tags_en: m.tags_en,
                builtin: true,
                base_template: String::new(),
                source_path: None,
                entry_source: b.typst.to_owned(),
                defaults: m.defaults,
                labels: m.labels,
                labels_en: m.labels_en,
            });
        }
    }
    out
}

pub fn user_templates_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("templates")
}

/// Byte offsets in the original source. Keep documentation, string literals
/// and raw examples intact when inserting the (possibly multiline) document.
fn body_slots(source: &str) -> impl Iterator<Item = usize> + '_ {
    code_parts(source)
        .flat_map(|(base, code)| code.match_indices("{{BODY}}").map(move |(at, _)| base + at))
}

/// Yield active spans using Typst's nested comments, escaped characters,
/// quoted strings and variable-length raw delimiters. All delimiters are ASCII.
fn code_parts(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let bytes = source.as_bytes();
    let mut start = 0;
    let mut pos = 0;
    std::iter::from_fn(move || {
        while pos < bytes.len() {
            let end = pos;
            match &bytes[pos..] {
                [b'/', b'/', ..] if pos == 0 || bytes[pos - 1] != b':' => {
                    pos += bytes[pos..]
                        .iter()
                        .position(|b| matches!(b, b'\r' | b'\n'))
                        .unwrap_or(bytes.len() - pos);
                }
                [b'/', b'*', ..] => {
                    pos += 2;
                    let mut depth = 1usize;
                    while depth > 0 && pos < bytes.len() {
                        match &bytes[pos..] {
                            [b'/', b'*', ..] => {
                                depth += 1;
                                pos += 2;
                            }
                            [b'*', b'/', ..] => {
                                depth -= 1;
                                pos += 2;
                            }
                            _ => pos += 1,
                        }
                    }
                }
                [b'"', ..] => {
                    pos += 1;
                    while pos < bytes.len() {
                        let ch = bytes[pos];
                        pos += 1;
                        if ch == b'"' {
                            break;
                        }
                        if ch == b'\\' && pos < bytes.len() {
                            pos += 1;
                        }
                    }
                }
                [b'`', ..] => {
                    let ticks = |at: usize| bytes[at..].iter().take_while(|&&b| b == b'`').count();
                    let size = ticks(pos);
                    pos += size;
                    while size != 2 && pos < bytes.len() {
                        let count = ticks(pos);
                        pos += count.max(1);
                        if count == size {
                            break;
                        }
                    }
                }
                [b'\\', ..] => {
                    pos += 1;
                    pos += source[pos..].chars().next().map_or(0, char::len_utf8);
                }
                _ => {
                    pos += 1;
                    continue;
                }
            }
            let from = start;
            start = pos;
            if from != end {
                return Some((from, &source[from..end]));
            }
        }
        let from = start;
        start = bytes.len();
        (from < start).then(|| (from, &source[from..]))
    })
}

fn uses_marktype_prelude(template: &TemplateConfig) -> bool {
    template.builtin || code_parts(&template.entry_source).any(|(_, code)| code.contains("mt-"))
}

// Placed *before* custom templates without a `callout` binding so Typst's
// normal lexical scoping lets user imports or bindings override it.
const DEFAULT_CALLOUT: &str = r#"#let callout(kind: "note", body) = {
  let labels = (
    note: "{{NOTE_LABEL}}", tip: "{{TIP_LABEL}}", important: "{{IMPORTANT_LABEL}}",
    warning: "{{WARNING_LABEL}}", caution: "{{CAUTION_LABEL}}",
  )
  block(width: 100%, inset: 8pt, stroke: (left: 2pt + gray), breakable: true)[
    #strong[#labels.at(kind)]
    #linebreak()
    #body
  ]
}
"#;

const DEFAULT_TASK: &str = r##"#let mt-task(checked) = box(
  width: 0.82em, height: 0.82em, baseline: 0.12em, radius: 1.6pt,
  fill: if checked { rgb("#4A6B8A") } else { white },
  stroke: 0.75pt + if checked { rgb("#4A6B8A") } else { rgb("#9AA4B2") },
  if checked {
    place(dx: 0.16em, dy: 0.17em, curve(
      stroke: (paint: white, thickness: 1.1pt, cap: "round", join: "round"),
      curve.move((0em, 0.24em)), curve.line((0.18em, 0.42em)), curve.line((0.48em, 0.06em)),
    ))
  },
)
"##;

fn needs_callout_default(template: &TemplateConfig, body: &str) -> bool {
    static CALLOUT_BINDING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?m)^\s*#let\s+callout\s*[(=]").expect("valid callout binding")
    });
    !template.builtin
        && body.contains("#callout(kind: \"")
        && !code_parts(template.header()).any(|(_, code)| CALLOUT_BINDING.is_match(code))
}

fn needs_task_default(template: &TemplateConfig, body: &str) -> bool {
    static TASK_BINDING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?m)^\s*#let\s+mt-task\s*[(=]").expect("valid mt-task binding")
    });
    body.contains("#mt-task(")
        && !uses_marktype_prelude(template)
        && !code_parts(template.header()).any(|(_, code)| TASK_BINDING.is_match(code))
}

fn format_typst_font_tuple(fonts: &[&str]) -> String {
    let mut out = String::from("(");
    for font in fonts {
        out.push('"');
        out.push_str(&escape_typst_string(font));
        out.push_str("\", ");
    }
    out.push(')');
    out
}

fn resolve_font_stack(candidates: &[&str], os_default: &[&str], embedded_fallback: &str) -> String {
    if let Some(installed) = super::runner::installed_typst_fonts() {
        let filtered: Vec<&str> = candidates
            .iter()
            .copied()
            .filter(|name| installed.contains(&name.to_ascii_lowercase()))
            .collect();
        if !filtered.is_empty() {
            return format_typst_font_tuple(&filtered);
        }
        return format_typst_font_tuple(&[embedded_fallback]);
    }
    format_typst_font_tuple(os_default)
}

struct ResolvedFonts {
    serif: String,
    sans: String,
    mono: String,
    strong_serif: String,
    emph_serif: String,
    song: String,
    hei: String,
    strong_song: String,
    emph_song: String,
    emph_sans: String,
}

fn resolve_platform_fonts() -> ResolvedFonts {
    if cfg!(target_os = "macos") {
        ResolvedFonts {
            serif: resolve_font_stack(
                &[
                    "Georgia",
                    "PingFang SC",
                    "Songti SC",
                    "Noto Serif CJK SC",
                    "Source Han Serif SC",
                    "STSong",
                    "New Computer Modern",
                ],
                &["Georgia", "Songti SC", "PingFang SC", "Noto Serif CJK SC"],
                "New Computer Modern",
            ),
            sans: resolve_font_stack(
                &[
                    "Helvetica Neue",
                    "SF Pro Text",
                    "PingFang SC",
                    "Noto Sans CJK SC",
                    "Source Han Sans SC",
                    "Heiti SC",
                    "DejaVu Sans",
                ],
                &["Helvetica Neue", "PingFang SC", "Noto Sans CJK SC"],
                "New Computer Modern",
            ),
            mono: resolve_font_stack(
                &[
                    "Menlo",
                    "SF Mono",
                    "Monaco",
                    "DejaVu Sans Mono",
                    "PingFang SC",
                    "Noto Sans CJK SC",
                ],
                &["Menlo", "DejaVu Sans Mono", "PingFang SC"],
                "DejaVu Sans Mono",
            ),
            strong_serif: resolve_font_stack(
                &[
                    "Georgia",
                    "Noto Serif CJK SC",
                    "Source Han Serif SC",
                    "PingFang SC",
                    "Heiti SC",
                ],
                &["Georgia", "PingFang SC", "Heiti SC", "Noto Serif CJK SC"],
                "New Computer Modern",
            ),
            emph_serif: resolve_font_stack(
                &[
                    "Georgia",
                    "Kaiti SC",
                    "STKaiti",
                    "Songti SC",
                    "Noto Serif CJK SC",
                ],
                &["Georgia", "Kaiti SC", "STKaiti", "Songti SC"],
                "New Computer Modern",
            ),
            song: resolve_font_stack(
                &[
                    "Times New Roman",
                    "Songti SC",
                    "STSong",
                    "Noto Serif CJK SC",
                    "PingFang SC",
                ],
                &["Times New Roman", "Songti SC", "STSong", "PingFang SC"],
                "New Computer Modern",
            ),
            hei: resolve_font_stack(
                &[
                    "Helvetica Neue",
                    "Heiti SC",
                    "PingFang SC",
                    "Noto Sans CJK SC",
                ],
                &["Helvetica Neue", "Heiti SC", "PingFang SC"],
                "New Computer Modern",
            ),
            strong_song: resolve_font_stack(
                &[
                    "Times New Roman",
                    "Heiti SC",
                    "PingFang SC",
                    "Noto Sans CJK SC",
                ],
                &["Times New Roman", "Heiti SC", "PingFang SC"],
                "New Computer Modern",
            ),
            emph_song: resolve_font_stack(
                &["Times New Roman", "Kaiti SC", "STKaiti", "Songti SC"],
                &["Times New Roman", "Kaiti SC", "STKaiti", "Songti SC"],
                "New Computer Modern",
            ),
            emph_sans: resolve_font_stack(
                &["Helvetica Neue", "Kaiti SC", "STKaiti", "PingFang SC"],
                &["Helvetica Neue", "Kaiti SC", "PingFang SC"],
                "New Computer Modern",
            ),
        }
    } else if cfg!(windows) {
        ResolvedFonts {
            serif: resolve_font_stack(
                &[
                    "Georgia",
                    "Noto Serif CJK SC",
                    "Source Han Serif SC",
                    "SimSun",
                    "Microsoft YaHei",
                    "New Computer Modern",
                ],
                &["Georgia", "Noto Serif CJK SC", "SimSun", "Microsoft YaHei"],
                "New Computer Modern",
            ),
            sans: resolve_font_stack(
                &[
                    "Segoe UI",
                    "Noto Sans CJK SC",
                    "Source Han Sans SC",
                    "Microsoft YaHei",
                    "DengXian",
                    "DejaVu Sans",
                ],
                &[
                    "Segoe UI",
                    "Noto Sans CJK SC",
                    "Microsoft YaHei",
                    "DengXian",
                ],
                "New Computer Modern",
            ),
            mono: resolve_font_stack(
                &[
                    "Consolas",
                    "DejaVu Sans Mono",
                    "Noto Sans CJK SC",
                    "Microsoft YaHei",
                ],
                &["Consolas", "Noto Sans CJK SC", "Microsoft YaHei"],
                "DejaVu Sans Mono",
            ),
            strong_serif: resolve_font_stack(
                &[
                    "Georgia",
                    "Noto Serif CJK SC",
                    "Source Han Serif SC",
                    "Microsoft YaHei",
                    "SimHei",
                ],
                &["Georgia", "Noto Serif CJK SC", "Microsoft YaHei", "SimHei"],
                "New Computer Modern",
            ),
            emph_serif: resolve_font_stack(
                &["Georgia", "KaiTi", "STKaiti", "Noto Serif CJK SC", "SimSun"],
                &["Georgia", "KaiTi", "Noto Serif CJK SC", "SimSun"],
                "New Computer Modern",
            ),
            song: resolve_font_stack(
                &[
                    "Times New Roman",
                    "SimSun",
                    "Noto Serif CJK SC",
                    "Source Han Serif SC",
                    "Microsoft YaHei",
                ],
                &[
                    "Times New Roman",
                    "SimSun",
                    "Noto Serif CJK SC",
                    "Microsoft YaHei",
                ],
                "New Computer Modern",
            ),
            hei: resolve_font_stack(
                &[
                    "Segoe UI",
                    "SimHei",
                    "Noto Sans CJK SC",
                    "Source Han Sans SC",
                    "Microsoft YaHei",
                ],
                &["Segoe UI", "SimHei", "Noto Sans CJK SC", "Microsoft YaHei"],
                "New Computer Modern",
            ),
            strong_song: resolve_font_stack(
                &[
                    "Times New Roman",
                    "SimHei",
                    "Noto Sans CJK SC",
                    "Microsoft YaHei",
                ],
                &[
                    "Times New Roman",
                    "SimHei",
                    "Noto Sans CJK SC",
                    "Microsoft YaHei",
                ],
                "New Computer Modern",
            ),
            emph_song: resolve_font_stack(
                &["Times New Roman", "KaiTi", "STKaiti", "SimSun"],
                &["Times New Roman", "KaiTi", "SimSun"],
                "New Computer Modern",
            ),
            emph_sans: resolve_font_stack(
                &["Segoe UI", "KaiTi", "STKaiti", "Microsoft YaHei"],
                &["Segoe UI", "KaiTi", "Microsoft YaHei"],
                "New Computer Modern",
            ),
        }
    } else {
        ResolvedFonts {
            serif: resolve_font_stack(
                &[
                    "Noto Serif",
                    "DejaVu Serif",
                    "Liberation Serif",
                    "Noto Serif CJK SC",
                    "Source Han Serif SC",
                    "Noto Sans CJK SC",
                    "WenQuanYi Micro Hei",
                    "New Computer Modern",
                ],
                &[
                    "Noto Serif",
                    "DejaVu Serif",
                    "Noto Serif CJK SC",
                    "Noto Sans CJK SC",
                ],
                "New Computer Modern",
            ),
            sans: resolve_font_stack(
                &[
                    "Noto Sans",
                    "DejaVu Sans",
                    "Liberation Sans",
                    "Noto Sans CJK SC",
                    "Source Han Sans SC",
                    "WenQuanYi Micro Hei",
                    "New Computer Modern",
                ],
                &[
                    "Noto Sans",
                    "DejaVu Sans",
                    "Noto Sans CJK SC",
                    "WenQuanYi Micro Hei",
                ],
                "New Computer Modern",
            ),
            mono: resolve_font_stack(
                &[
                    "DejaVu Sans Mono",
                    "Liberation Mono",
                    "Noto Sans Mono",
                    "Noto Sans CJK SC",
                    "WenQuanYi Micro Hei",
                ],
                &["DejaVu Sans Mono", "Noto Sans CJK SC"],
                "DejaVu Sans Mono",
            ),
            strong_serif: resolve_font_stack(
                &[
                    "Noto Serif",
                    "DejaVu Serif",
                    "Noto Serif CJK SC",
                    "Source Han Serif SC",
                    "Noto Sans CJK SC",
                    "WenQuanYi Micro Hei",
                ],
                &["Noto Serif", "Noto Serif CJK SC", "Noto Sans CJK SC"],
                "New Computer Modern",
            ),
            emph_serif: resolve_font_stack(
                &[
                    "Noto Serif",
                    "DejaVu Serif",
                    "AR PL UKai CN",
                    "Noto Serif CJK SC",
                    "WenQuanYi Micro Hei",
                ],
                &["Noto Serif", "AR PL UKai CN", "Noto Serif CJK SC"],
                "New Computer Modern",
            ),
            song: resolve_font_stack(
                &[
                    "Noto Serif",
                    "Liberation Serif",
                    "Noto Serif CJK SC",
                    "Source Han Serif SC",
                    "AR PL UMing CN",
                    "Noto Sans CJK SC",
                ],
                &["Noto Serif", "Noto Serif CJK SC", "AR PL UMing CN"],
                "New Computer Modern",
            ),
            hei: resolve_font_stack(
                &[
                    "Noto Sans",
                    "Liberation Sans",
                    "Noto Sans CJK SC",
                    "Source Han Sans SC",
                    "WenQuanYi Micro Hei",
                ],
                &["Noto Sans", "Noto Sans CJK SC", "WenQuanYi Micro Hei"],
                "New Computer Modern",
            ),
            strong_song: resolve_font_stack(
                &[
                    "Noto Serif",
                    "Noto Sans CJK SC",
                    "Source Han Sans SC",
                    "WenQuanYi Micro Hei",
                ],
                &["Noto Serif", "Noto Sans CJK SC", "WenQuanYi Micro Hei"],
                "New Computer Modern",
            ),
            emph_song: resolve_font_stack(
                &["Noto Serif", "AR PL UKai CN", "Noto Serif CJK SC"],
                &["Noto Serif", "AR PL UKai CN", "Noto Serif CJK SC"],
                "New Computer Modern",
            ),
            emph_sans: resolve_font_stack(
                &[
                    "Noto Sans",
                    "AR PL UKai CN",
                    "Noto Sans CJK SC",
                    "WenQuanYi Micro Hei",
                ],
                &["Noto Sans", "AR PL UKai CN", "Noto Sans CJK SC"],
                "New Computer Modern",
            ),
        }
    }
}

fn is_cjk_ideograph(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2CEAF
    )
}

fn accumulate_plain_scripts(s: &str, cjk: &mut usize, latin: &mut usize, spaces: &mut usize) {
    for ch in s.chars() {
        if is_cjk_ideograph(ch) {
            *cjk += 1;
        } else if ch.is_ascii_alphabetic() {
            *latin += 1;
        } else if ch.is_whitespace() {
            *spaces += 1;
        }
    }
}

fn accumulate_typst_prose_scripts(
    typst_body: &str,
    cjk: &mut usize,
    latin: &mut usize,
    spaces: &mut usize,
) {
    let mut chars = typst_body.chars().peekable();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let _ = chars.next();
            continue;
        }
        if paren_depth > 0 {
            match ch {
                '"' => {
                    while let Some(sc) = chars.next() {
                        if sc == '\\' {
                            let _ = chars.next();
                        } else if sc == '"' {
                            break;
                        }
                    }
                }
                '(' => paren_depth += 1,
                ')' => {
                    paren_depth -= 1;
                    if paren_depth == 0 {
                        bracket_depth = 0;
                    }
                }
                '[' => bracket_depth += 1,
                ']' => bracket_depth = bracket_depth.saturating_sub(1),
                _ if bracket_depth > 0 => {
                    if is_cjk_ideograph(ch) {
                        *cjk += 1;
                    } else if ch.is_ascii_alphabetic() {
                        *latin += 1;
                    } else if ch.is_whitespace() {
                        *spaces += 1;
                    }
                }
                _ => {}
            }
            continue;
        }
        if ch == '#' {
            while chars
                .peek()
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
            {
                let _ = chars.next();
            }
            if chars.peek() == Some(&'(') {
                let _ = chars.next();
                paren_depth = 1;
                bracket_depth = 0;
            }
            continue;
        }
        if ch == '<' {
            for lc in chars.by_ref() {
                if lc == '>' || lc == '\n' {
                    break;
                }
            }
            continue;
        }
        if is_cjk_ideograph(ch) {
            *cjk += 1;
        } else if ch.is_ascii_alphabetic() {
            *latin += 1;
        } else if ch.is_whitespace() {
            *spaces += 1;
        }
    }
}

/// Infer the Typst typesetting language (`zh`, `en`, or explicit ISO code) from
/// document metadata and actual prose content rather than solely the UI locale.
pub(super) fn detect_document_lang(
    meta: &DocumentMetadata,
    typst_body: &str,
    fallback_english: bool,
) -> String {
    if let Some(explicit) = sanitize_doc_lang(&meta.lang) {
        return explicit;
    }
    let mut cjk = 0usize;
    let mut latin = 0usize;
    let mut spaces = 0usize;
    accumulate_plain_scripts(&meta.title, &mut cjk, &mut latin, &mut spaces);
    accumulate_plain_scripts(&meta.subtitle, &mut cjk, &mut latin, &mut spaces);
    accumulate_typst_prose_scripts(typst_body, &mut cjk, &mut latin, &mut spaces);

    if cjk > 0 && cjk * 8 >= latin {
        "zh".to_owned()
    } else if fallback_english || (latin > cjk * 8 && latin >= 20) {
        "en".to_owned()
    } else {
        "zh".to_owned()
    }
}

fn resolve_label<'a>(custom: &'a str, fallback: &'a str) -> String {
    let raw = if custom.trim().is_empty() {
        fallback
    } else {
        custom
    };
    escape_typst_string(raw)
}

fn revision_rows(rows: &[[String; 4]]) -> String {
    let mut out = String::from("(");
    for fields in rows {
        out.push('(');
        for field in fields {
            out.push('"');
            out.push_str(&escape_typst_string(field));
            out.push_str("\", ");
        }
        out.push_str("), ");
    }
    out.push(')');
    out
}

pub fn apply_template(
    template: &TemplateConfig,
    meta: &DocumentMetadata,
    typst_body: &str,
) -> String {
    apply_template_localized(template, meta, typst_body, false)
}

pub(super) fn apply_template_localized(
    template: &TemplateConfig,
    meta: &DocumentMetadata,
    typst_body: &str,
    english: bool,
) -> String {
    let title = escape_typst_string(&meta.title);
    let subtitle = escape_typst_string(&meta.subtitle);
    let author = escape_typst_string(&meta.author);
    let date = escape_typst_string(&meta.date);
    let version = escape_typst_string(&meta.version);
    let org = escape_typst_string(&meta.organization);
    let status = escape_typst_string(&meta.status);
    let doc_id = escape_typst_string(&meta.layout.document_id);
    let has_body = !typst_body.trim().is_empty();
    let has_history =
        !meta.layout.revisions.is_empty() && template.entry_source.contains("{{REVISIONS}}");
    let revisions = has_history.then(|| revision_rows(&meta.layout.revisions));
    let compact = template.layout_family().is_some() && meta.compact == Some(true);
    let header = match meta.layout.header.as_str() {
        "none" | "title" | "chapter" | "date" => &meta.layout.header,
        _ => "auto",
    };
    let show_cover = if meta.show_cover && !compact {
        "true"
    } else {
        "false"
    };
    let show_toc = if meta.show_toc && !compact {
        "true"
    } else {
        "false"
    };
    let toc_depth = meta.toc_depth.clamp(1, 5).to_string();
    let doc_lang = detect_document_lang(meta, typst_body, english);
    let labels_english = sanitize_doc_lang(&meta.lang)
        .map(|l| l != "zh")
        .unwrap_or(english);

    let paper = sanitize_typst_paper(&meta.paper)
        .or_else(|| sanitize_typst_paper(&template.defaults.paper))
        .unwrap_or_else(|| "a4".to_owned());
    let page_margin = meta
        .margin
        .as_ref()
        .and_then(PageMargin::to_typst_expr)
        .or_else(|| {
            template
                .defaults
                .margin
                .as_ref()
                .and_then(PageMargin::to_typst_expr)
        })
        .unwrap_or_else(|| "2.4cm".to_owned());
    let print_friendly = if meta.layout.monochrome
        || meta
            .print_friendly
            .unwrap_or(template.defaults.print_friendly)
    {
        "true"
    } else {
        "false"
    };
    let chapter_break = if meta
        .chapter_break
        .unwrap_or(!compact && template.defaults.chapter_break)
    {
        "true"
    } else {
        "false"
    };

    let (
        toc_title,
        note,
        tip,
        important,
        warning,
        caution,
        author_label,
        date_label,
        version_label,
        org_label,
        status_label,
    ) = if labels_english {
        let l = &template.labels_en;
        (
            resolve_label(&l.toc, "Table of Contents"),
            resolve_label(&l.note, "Note"),
            resolve_label(&l.tip, "Tip"),
            resolve_label(&l.important, "Important"),
            resolve_label(&l.warning, "Warning"),
            resolve_label(&l.caution, "Caution"),
            resolve_label(&l.author, "Author: "),
            resolve_label(&l.date, "Date: "),
            resolve_label(&l.version, "Version: "),
            resolve_label(&l.organization, "Organization: "),
            resolve_label(&l.status, "Status: "),
        )
    } else {
        let l = &template.labels;
        (
            resolve_label(&l.toc, "目录"),
            resolve_label(&l.note, "说明"),
            resolve_label(&l.tip, "提示"),
            resolve_label(&l.important, "重要"),
            resolve_label(&l.warning, "注意"),
            resolve_label(&l.caution, "警告"),
            resolve_label(&l.author, "编写："),
            resolve_label(&l.date, "日期："),
            resolve_label(&l.version, "版本："),
            resolve_label(&l.organization, "单位："),
            resolve_label(&l.status, "状态："),
        )
    };

    let fonts = resolve_platform_fonts();
    let mut prefix = String::new();
    if uses_marktype_prelude(template) {
        prefix.push_str(PRELUDE);
    }
    if needs_callout_default(template, typst_body) {
        prefix.push_str(DEFAULT_CALLOUT);
    }
    if needs_task_default(template, typst_body) {
        prefix.push_str(DEFAULT_TASK);
    }
    // Unlike metadata tokens (e.g. #let title = "{{DOC_TITLE}}"), the
    // document must only be inserted in active markup. Use the same byte
    // position as the importer, accounting for the injected prelude.
    let body_slot = body_slots(&template.entry_source)
        .next()
        .map(|at| prefix.len() + at);
    let combined;
    let src = if prefix.is_empty() {
        &template.entry_source
    } else {
        combined = format!("{prefix}{}", template.entry_source);
        &combined
    };
    let boolean = |v: bool| if v { "true" } else { "false" };
    let number_figures = boolean(super::number_figures(template, meta));
    let mut out = String::with_capacity(src.len() + typst_body.len());
    let mut i = 0usize;
    while i < src.len() {
        let rest = &src[i..];
        // Stop at the first non-token character instead of repeatedly
        // searching the entire suffix when an entry contains unmatched braces.
        if let Some(after) = rest.strip_prefix("{{")
            && let Some(end) = after.find(|ch: char| !ch.is_ascii_uppercase() && ch != '_')
            && after[end..].starts_with("}}")
        {
            let token = &after[..end];
            let replacement = match token {
                "DOC_TITLE" => Some(title.as_str()),
                "DOC_SUBTITLE" => Some(subtitle.as_str()),
                "DOC_AUTHOR" => Some(author.as_str()),
                "DOC_DATE" => Some(date.as_str()),
                "DOC_VERSION" => Some(version.as_str()),
                "DOC_ORG" => Some(org.as_str()),
                "DOC_STATUS" => Some(status.as_str()),
                "DOCUMENT_ID" => Some(doc_id.as_str()),
                "REVISIONS" => Some(revisions.as_deref().unwrap_or("()")),
                "HAS_BODY" => Some(boolean(has_body)),
                "COMPACT" => Some(boolean(compact)),
                "SPACIOUS" => Some(boolean(!compact && meta.layout.spacious)),
                "DUPLEX" => Some(boolean(meta.layout.duplex)),
                "HEADER" => Some(header),
                "PAGE_NUMBERS" => Some(meta.layout.page_numbers.map_or("auto", boolean)),
                "DOC_LANG" => Some(doc_lang.as_str()),
                "PAPER" => Some(paper.as_str()),
                "PAGE_MARGIN" => Some(page_margin.as_str()),
                "PRINT_FRIENDLY" => Some(print_friendly),
                "MONOCHROME" => Some(boolean(meta.layout.monochrome)),
                "NUMBER_FIGURES" => Some(number_figures),
                "WRAP_CODE" => Some(boolean(meta.layout.wrap_code.unwrap_or(true))),
                "CODE_LANGUAGE" => Some(boolean(meta.layout.code_language.unwrap_or(true))),
                "LINE_NUMBERS" => Some(boolean(meta.layout.line_numbers)),
                "CHAPTER_BREAK" => Some(chapter_break),
                "TOC_TITLE" => Some(toc_title.as_str()),
                "AUTHOR_LABEL" => Some(author_label.as_str()),
                "DATE_LABEL" => Some(date_label.as_str()),
                "VERSION_LABEL" => Some(version_label.as_str()),
                "ORG_LABEL" => Some(org_label.as_str()),
                "STATUS_LABEL" => Some(status_label.as_str()),
                "NOTE_LABEL" => Some(note.as_str()),
                "TIP_LABEL" => Some(tip.as_str()),
                "IMPORTANT_LABEL" => Some(important.as_str()),
                "WARNING_LABEL" => Some(warning.as_str()),
                "CAUTION_LABEL" => Some(caution.as_str()),
                "FONT_SERIF" => Some(fonts.serif.as_str()),
                "FONT_SANS" => Some(fonts.sans.as_str()),
                "FONT_MONO" => Some(fonts.mono.as_str()),
                "FONT_STRONG_SERIF" => Some(fonts.strong_serif.as_str()),
                "FONT_EMPH_SERIF" => Some(fonts.emph_serif.as_str()),
                "FONT_SONG" => Some(fonts.song.as_str()),
                "FONT_HEI" => Some(fonts.hei.as_str()),
                "FONT_STRONG_SONG" => Some(fonts.strong_song.as_str()),
                "FONT_EMPH_SONG" => Some(fonts.emph_song.as_str()),
                "FONT_EMPH_SANS" => Some(fonts.emph_sans.as_str()),
                "SHOW_COVER" => Some(show_cover),
                "COVER_ONLY" => Some(boolean(show_cover == "true" && !has_body && !has_history)),
                "SHOW_TOC" => Some(show_toc),
                "TOC_DEPTH" => Some(toc_depth.as_str()),
                "BODY" if body_slot == Some(i) => Some(typst_body),
                _ => None,
            };
            if let Some(val) = replacement {
                out.push_str(val);
                i += 2 + end + 2;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or_default();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_builtin_templates_with_unique_ids_and_valid_entry_points() {
        let list = list_templates(None);
        assert_eq!(list.len(), BUILTINS.len());
        for (idx, (template, spec)) in list.iter().zip(BUILTINS).enumerate() {
            assert_eq!(template.id, spec.id);
            assert!(!list[..idx].iter().any(|other| other.id == spec.id));
            assert_eq!(template.entry_source.matches("{{BODY}}").count(), 1);
            assert!(!template.name.is_empty() && !template.name_en.is_empty());
        }
        assert_eq!(list[0].id, "tech-doc");
        assert_eq!(list[1].id, "formal-spec");
        assert_eq!(list[2].id, "brief-report");
        assert_eq!(list[1].labels.toc, "目 录");
        assert_eq!(list[2].labels.note, "要点");
    }

    #[test]
    fn apply_template_is_single_pass_against_body_placeholder_in_metadata() {
        let tpl = &list_templates(None)[0];
        let meta = DocumentMetadata {
            title: "Literal {{BODY}} Header".into(),
            ..Default::default()
        };
        let rendered = apply_template(tpl, &meta, "UNIQUE_BODY_MARKER");
        assert!(rendered.contains("Literal {{BODY}} Header"));
        assert_eq!(rendered.matches("UNIQUE_BODY_MARKER").count(), 1);
    }

    #[test]
    fn revision_data_is_literal_and_shares_the_toc_page_counter() {
        use crate::export::typst::{
            default_metadata_for_doc,
            runner::{TypstAvailability, compile_typst_to_pdf, detect_typst},
        };

        let md = r#"---
title: Manual
document_id: ENG-042
lang: en
revisions:
  - 'v1 | 2026-12-15 | Owner | ")); #panic("bad") // {{BODY}} \docs'
---
"#;
        let mut meta = default_metadata_for_doc(md, "Manual");
        let template = &list_templates(None)[1];
        let body = r#"= Scope

#context {
  assert.eq(query(<mt-front-start>).len(), 1)
  assert.eq(counter(page).at(query(outline).first().location()), (2,))
  assert.eq(counter(page).get(), (1,))
  assert.eq(here().page(), 4)
}"#;
        let source = apply_template(template, &meta, body);
        assert!(source.contains(r#"\")); #panic(\"bad\") // {{BODY}} \\docs"#));
        assert_eq!(source.matches("= Scope").count(), 1);
        if let TypstAvailability::Found { path, .. } = detect_typst() {
            let dir = tempfile::tempdir().unwrap();
            let typ = dir.path().join("history.typ");
            let compile = |source: String| {
                fs::write(&typ, source).unwrap();
                compile_typst_to_pdf(&path, &typ, &dir.path().join("history.pdf")).unwrap();
            };
            compile(source);

            // Without body content, the last page is still front matter.
            compile(
                apply_template(template, &meta, "")
                    + "\n#context assert.eq(mt-page-role(), \"front\")",
            );

            meta.compact = Some(true);
            compile(apply_template(
                template,
                &meta,
                r#"= Scope
#context {
  assert.eq(query(<mt-front-start>).len(), 1)
  assert.eq(query(outline).len(), 0)
  assert.eq(here().page(), 2)
  assert.eq(counter(page).get(), (1,))
}"#,
            ));
        }
    }

    #[test]
    fn a5_covers_fit_long_titles_and_credits_before_the_first_body_page() {
        use crate::export::typst::{
            default_metadata_for_doc,
            runner::{TypstAvailability, compile_typst_to_pdf, detect_typst},
        };

        let TypstAvailability::Found { path, .. } = detect_typst() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let md = r#"---
title: 面向山区的离线地图下载、路线更新与数据恢复设计手册
subtitle: OfflineMapSynchronizationReleaseCandidate
organization: 区域地图数据与离线导航联合工作组
documentId: ENG-2026-024
author: 林岚
version: v1.2
status: 评审稿
paper: a5
duplex: true
showCover: true
showToc: false
---
"#;
        let mut meta = default_metadata_for_doc(md, "Manual");
        let body = r#"= 概览
#context {
  assert.eq(here().page(), 2)
  assert.eq(mt-page-role(), "body")
  assert.eq(counter(page).get(), (1,))
  let long = text(size: 20pt, "OfflineMapSynchronizationReleaseCandidate")
  assert(measure(mt-balanced-title(long), width: 175pt).height > 30pt)
}"#;
        for tpl in list_templates(None) {
            for mono in [false, true] {
                meta.layout.monochrome = mono;
                let typ = dir.path().join("cover.typ");
                fs::write(&typ, apply_template(&tpl, &meta, body)).unwrap();
                compile_typst_to_pdf(&path, &typ, &dir.path().join("cover.pdf"))
                    .unwrap_or_else(|error| panic!("{}: {error}", tpl.id));
            }
        }
    }

    #[test]
    fn chapter_breaks_keep_the_masthead_with_the_first_chapter() {
        use crate::export::typst::{
            default_metadata_for_doc,
            runner::{TypstAvailability, compile_typst_to_pdf, detect_typst},
        };
        let TypstAvailability::Found { path, .. } = detect_typst() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let body = r#"= First
#context assert.eq(here().page(), 1)

= Second
#context assert.eq(here().page(), 2)"#;
        for tpl in list_templates(None) {
            let mut meta = default_metadata_for_doc("", "Test");
            meta.show_cover = false;
            meta.show_toc = false;
            meta.compact = Some(tpl.id != "brief-report");
            meta.chapter_break = Some(true);
            let typ = dir.path().join("chapters.typ");
            fs::write(&typ, apply_template(&tpl, &meta, body)).unwrap();
            compile_typst_to_pdf(&path, &typ, &dir.path().join("chapters.pdf"))
                .unwrap_or_else(|error| panic!("{}: {error}", tpl.id));
        }
    }

    #[test]
    fn detects_document_lang_from_content_instead_of_ui_locale() {
        let tpl = &list_templates(None)[0];
        let zh_meta = DocumentMetadata {
            title: "系统架构设计指南".into(),
            ..Default::default()
        };
        // Even under English UI (`english = true`), Chinese prose gets `mt-lang = "zh"`.
        let zh_rendered = apply_template_localized(
            tpl,
            &zh_meta,
            "本文介绍核心渲染管线。\n\n#raw(block: true, lang: \"rust\", \"fn main() { println!(\\\"hello world\\\"); }\")",
            true,
        );
        assert!(zh_rendered.contains("#let mt-lang = \"zh\""));

        // Even under Chinese UI (`english = false`), English prose gets `mt-lang = "en"`.
        let en_meta = DocumentMetadata {
            title: "Architecture Overview".into(),
            ..Default::default()
        };
        let en_rendered = apply_template_localized(
            tpl,
            &en_meta,
            "This specification describes the rendering pipeline and export architecture in detail.",
            false,
        );
        assert!(en_rendered.contains("#let mt-lang = \"en\""));
    }

    #[test]
    fn list_templates_rejects_entry_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret.typ");
        fs::write(&secret, "// SECRET_DO_NOT_READ\n{{BODY}}").unwrap();

        let tpl_dir = dir.path().join("bad-tpl");
        fs::create_dir_all(&tpl_dir).unwrap();
        fs::write(
            tpl_dir.join("template.json"),
            r#"{"id":"bad-tpl","name":"Bad","description":"x","entry":"../secret.typ"}"#,
        )
        .unwrap();

        let list = list_templates(Some(dir.path()));
        assert!(!list.iter().any(|t| t.id == "bad-tpl"));
    }
}
