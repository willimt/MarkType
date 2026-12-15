//! Built-in and user-defined Typst templates manager.

use super::compiler::escape_typst_string;
use super::frontmatter::DocumentMetadata;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TemplateDefaults {
    pub show_cover: bool,
    pub show_toc: bool,
    pub toc_depth: u8,
    pub shift_headings: bool,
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
    pub entry_source: String,
    pub defaults: TemplateDefaults,
}

impl TemplateConfig {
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

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawManifest {
    id: String,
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
}

struct BuiltinSpec {
    id: &'static str,
    manifest: &'static str,
    typst: &'static str,
}

const BUILTINS: [BuiltinSpec; 3] = [
    BuiltinSpec {
        id: "tech-doc",
        manifest: include_str!("../../../assets/templates/tech-doc/template.json"),
        typst: include_str!("../../../assets/templates/tech-doc/template.typ"),
    },
    BuiltinSpec {
        id: "formal-spec",
        manifest: include_str!("../../../assets/templates/formal-spec/template.json"),
        typst: include_str!("../../../assets/templates/formal-spec/template.typ"),
    },
    BuiltinSpec {
        id: "brief-report",
        manifest: include_str!("../../../assets/templates/brief-report/template.json"),
        typst: include_str!("../../../assets/templates/brief-report/template.typ"),
    },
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
                entry_source: b.typst.to_owned(),
                defaults: m.defaults,
            });
        }
    }

    if let Some(dir) = custom_dir
        && let Ok(entries) = fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_file()
                && p.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("typ"))
                && let Some(name) = p.file_stem().and_then(|stem| stem.to_str())
            {
                // A normal exported .typ file is not a template. Never use
                // arbitrary sources that would discard the document body.
                let id = format!("file:{name}");
                if !out.iter().any(|t| t.id == id)
                    && let Ok(entry_source) = fs::read_to_string(&p)
                    && entry_source.contains("{{BODY}}")
                {
                    out.push(TemplateConfig {
                        id,
                        name: name.to_owned(),
                        name_en: String::new(),
                        description: "单文件 Typst 模板".into(),
                        description_en: "Single-file Typst template".into(),
                        version: String::new(),
                        author: String::new(),
                        tags: Vec::new(),
                        tags_en: Vec::new(),
                        builtin: false,
                        entry_source,
                        defaults: TemplateDefaults::default(),
                    });
                }
                continue;
            }
            if !kind.is_dir() {
                continue;
            }
            let manifest_path = p.join("template.json");
            let Ok(raw_json) = fs::read_to_string(&manifest_path) else {
                continue;
            };
            let Ok(m) = serde_json::from_str::<RawManifest>(&raw_json) else {
                continue;
            };
            let entry_file = if m.entry.trim().is_empty() {
                "template.typ"
            } else {
                m.entry.trim()
            };
            let Ok(canon_dir) = fs::canonicalize(&p) else {
                continue;
            };
            let Ok(canon_entry) = fs::canonicalize(p.join(entry_file)) else {
                continue;
            };
            if !canon_entry.starts_with(&canon_dir) || !canon_entry.is_file() {
                continue;
            }
            let Ok(entry_source) = fs::read_to_string(&canon_entry) else {
                continue;
            };
            if entry_source.contains("{{BODY}}")
                && !m.id.trim().is_empty()
                && !out.iter().any(|t| t.id == m.id)
            {
                out.push(TemplateConfig {
                    name: if m.name.trim().is_empty() {
                        m.id.clone()
                    } else {
                        m.name
                    },
                    id: m.id,
                    name_en: m.name_en,
                    description: m.description,
                    description_en: m.description_en,
                    version: m.version,
                    author: m.author,
                    tags: m.tags,
                    tags_en: m.tags_en,
                    builtin: false,
                    entry_source,
                    defaults: m.defaults,
                });
            }
        }
    }
    out
}

pub fn user_templates_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("templates")
}

// Place this *before* the user's template so Typst's normal lexical scoping
// gives custom imports and bindings precedence over the default style.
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

fn needs_callout_default(template: &TemplateConfig, body: &str) -> bool {
    static CALLOUT_BINDING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?m)^\s*#let\s+callout\s*[(=]").expect("valid callout binding")
    });
    !template.builtin
        && body.contains("#callout(kind: \"")
        && template
            .entry_source
            .split_once("{{BODY}}")
            .is_some_and(|(header, _)| !CALLOUT_BINDING.is_match(header))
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
    let show_cover = if meta.show_cover { "true" } else { "false" };
    let show_toc = if meta.show_toc { "true" } else { "false" };
    let toc_depth = meta.toc_depth.clamp(1, 5).to_string();
    let toc_title = if english {
        "Table of Contents"
    } else if template.id == "formal-spec" {
        "目 录"
    } else {
        "目录"
    };
    let [note, tip, important, warning, caution] = match (english, template.id.as_str()) {
        (true, _) => ["Note", "Tip", "Important", "Warning", "Caution"],
        (_, "tech-doc") => [
            "说明 · NOTE",
            "提示 · TIP",
            "重要 · IMPORTANT",
            "注意 · WARNING",
            "警告 · CAUTION",
        ],
        (_, "brief-report") => ["要点", "建议", "关键", "提醒", "风险"],
        _ => ["说明", "提示", "重要", "注意", "警告"],
    };

    let with_default;
    let src = if needs_callout_default(template, typst_body) {
        with_default = format!("{DEFAULT_CALLOUT}{}", template.entry_source);
        &with_default
    } else {
        &template.entry_source
    };
    let mut out = String::with_capacity(src.len() + typst_body.len());
    let mut i = 0usize;
    while i < src.len() {
        let rest = &src[i..];
        if let Some(after) = rest.strip_prefix("{{")
            && let Some(end) = after.find("}}")
        {
            let token = &after[..end];
            let replacement = match token {
                "DOC_TITLE" => Some(title.as_str()),
                "DOC_SUBTITLE" => Some(subtitle.as_str()),
                "DOC_AUTHOR" => Some(author.as_str()),
                "DOC_DATE" => Some(date.as_str()),
                "DOC_LANG" => Some(if english { "en" } else { "zh" }),
                "TOC_TITLE" => Some(toc_title),
                "AUTHOR_LABEL" => Some(if english { "Author: " } else { "编写：" }),
                "DATE_LABEL" => Some(if english { "Date: " } else { "日期：" }),
                "NOTE_LABEL" => Some(note),
                "TIP_LABEL" => Some(tip),
                "IMPORTANT_LABEL" => Some(important),
                "WARNING_LABEL" => Some(warning),
                "CAUTION_LABEL" => Some(caution),
                "SHOW_COVER" => Some(show_cover),
                "SHOW_TOC" => Some(show_toc),
                "TOC_DEPTH" => Some(toc_depth.as_str()),
                "BODY" => Some(typst_body),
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
    fn loads_three_builtin_templates() {
        let list = list_templates(None);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, "tech-doc");
        assert_eq!(list[1].id, "formal-spec");
        assert_eq!(list[2].id, "brief-report");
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
