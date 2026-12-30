use super::{
    Document, cancelled_message, fragment_slug, is_markdown,
    network::Web,
    scan::{Reference, scan},
    text, web_url,
};
use crate::{desktop::media::MediaFormat, export::decode_image_path, storage};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::Read,
    path::PathBuf,
};
use url::Url;

#[derive(Default)]
pub(crate) struct CheckReport {
    pub(crate) issues: Vec<Issue>,
    pub(crate) remote: usize,
    pub(crate) headings: usize,
    pub(crate) images: usize,
    pub(crate) links: usize,
    pub(crate) formulas: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum QuickFix {
    FixHeadingLevel { target_level: u8 },
    RemoveEmptyHeading,
    CreateMissingNote { rel_path: String },
}

pub(crate) struct Issue {
    pub(crate) start: usize,
    pub(crate) target: Option<std::ops::Range<usize>>,
    pub(crate) line: usize,
    pub(crate) message: String,
    pub(crate) excerpt: String,
    pub(crate) fix: Option<QuickFix>,
}

fn can_create_missing_note_rel(doc: &Document, raw_url: &str) -> Option<String> {
    let raw = raw_url.trim().split(['#', '?']).next()?.trim();
    if raw.is_empty() || raw.starts_with(['/', '\\']) || raw.contains([':', '\0']) {
        return None;
    }
    let decoded = decode_image_path(raw);
    if decoded.is_empty() || decoded.contains(':') || decoded.chars().any(char::is_control) {
        return None;
    }
    let base = doc.base.as_deref()?;
    let root = doc.folder.as_deref().unwrap_or(base);
    let mut rel = base.strip_prefix(root).ok()?.to_owned();
    for part in std::path::Path::new(&decoded).components() {
        match part {
            std::path::Component::ParentDir if rel.pop() => {}
            std::path::Component::CurDir => {}
            std::path::Component::Normal(seg) if !seg.is_empty() => rel.push(seg),
            _ => return None,
        }
    }
    let candidate = root.join(&rel);
    let ext = candidate.extension().and_then(|s| s.to_str());
    if ext.is_some() && !is_markdown(&candidate) {
        return None;
    }
    let final_path = if ext.is_none() {
        candidate.with_added_extension("md")
    } else {
        candidate
    };
    (!final_path.exists()).then(|| raw.to_owned())
}

/// Check common structural mistakes without invoking any external program or
/// expanding macros. Consume arguments as TeX tokens, so \frac12 is valid.
fn formula_issue(expr: &str, english: bool) -> Option<String> {
    let delimiter = || text(english, "公式括号未配对", "Unmatched formula braces");
    let missing = || {
        text(
            english,
            "公式缺少参数、上标或下标",
            "Missing formula argument, superscript or subscript",
        )
    };
    let environment = || text(english, "公式环境未配对", "Mismatched formula environment");
    let mut rest = expr.trim();
    if rest.is_empty() {
        return Some(text(
            english,
            "公式为空或缺少结束标记",
            "Empty formula or missing closing delimiter",
        ));
    }
    let mut groups = Vec::new();
    let mut environments = Vec::new();
    let mut needed: usize = 0;
    let mut pairs: usize = 0;
    while let Some(ch) = rest.chars().next() {
        rest = &rest[ch.len_utf8()..];
        if ch.is_whitespace() {
            continue;
        }
        if ch == '%' {
            rest = rest.split_once('\n').map_or("", |(_, s)| s);
            continue;
        }
        if ch == '}' {
            if needed > 0 {
                return Some(missing());
            }
            let Some(count) = groups.pop() else {
                return Some(delimiter());
            };
            needed = count;
            continue;
        }
        needed = needed.saturating_sub(1);
        match ch {
            '{' => {
                if groups.len() >= 256 {
                    return Some(text(english, "公式嵌套过深", "Formula nesting is too deep"));
                }
                groups.push(needed);
                needed = 0;
            }
            '^' | '_' => needed += 1,
            '\\' => {
                let Some(next) = rest.chars().next() else {
                    return Some(missing());
                };
                if !next.is_ascii_alphabetic() {
                    rest = &rest[next.len_utf8()..];
                    continue;
                }
                let end = rest
                    .find(|c: char| !c.is_ascii_alphabetic())
                    .unwrap_or(rest.len());
                let command = &rest[..end];
                rest = rest[end..].trim_start();
                match command {
                    "frac" | "dfrac" | "tfrac" | "binom" => needed += 2,
                    "sqrt" => {
                        if let Some(degree) = rest.strip_prefix('[') {
                            let Some((_, after)) = degree.split_once(']') else {
                                return Some(delimiter());
                            };
                            rest = after;
                        }
                        needed += 1;
                    }
                    cmd if crate::latex::AccentKind::from_command(cmd).is_some() => needed += 1,
                    "left" => pairs += 1,
                    "right" if pairs == 0 => return Some(delimiter()),
                    "right" => pairs -= 1,
                    "begin" | "end" => {
                        let Some((name, after)) =
                            rest.strip_prefix('{').and_then(|v| v.split_once('}'))
                        else {
                            return Some(environment());
                        };
                        rest = after;
                        if command == "begin" {
                            environments.push(name);
                        } else if environments.pop() != Some(name) {
                            return Some(environment());
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if !groups.is_empty() || pairs != 0 {
        Some(delimiter())
    } else if !environments.is_empty() {
        Some(environment())
    } else if needed > 0 {
        Some(missing())
    } else {
        None
    }
}

struct Checks<'a> {
    doc: &'a Document,
    slugs: HashSet<String>,
    english: bool,
    other: HashMap<PathBuf, Option<HashSet<String>>>,
    other_bytes: u64,
    web: Option<Web>,
    checked: HashMap<String, Option<String>>,
}

impl Checks<'_> {
    fn local(&mut self, r: &Reference) -> Option<String> {
        let en = self.english;
        let url = r.url.trim();
        if r.image {
            if url.starts_with("data:image/") {
                return None;
            }
            let Some(path) = self.doc.local_path(url, true) else {
                return Some(text(
                    en,
                    "图片丢失或不在文稿目录内",
                    "Image missing or outside the document folder",
                ));
            };
            let mut probe = [0u8; 512];
            let Ok(mut file) = File::open(path) else {
                return Some(text(en, "图片不可读", "Image is unreadable"));
            };
            if !file
                .read(&mut probe)
                .is_ok_and(|n| MediaFormat::sniff(&probe[..n], None).is_some())
            {
                return Some(text(
                    en,
                    "图片为空或格式不受支持",
                    "Empty image or unsupported format",
                ));
            }
            if file
                .metadata()
                .is_ok_and(|m| m.len() > crate::export::typst::compiler::MAX_TYPST_IMAGE_BYTES)
            {
                return Some(text(
                    en,
                    "图片超过 PDF 导出的 8 MiB 限制",
                    "Image exceeds the 8 MiB PDF limit",
                ));
            }
            return None;
        }
        if url
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("mailto:"))
            || url.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("tel:"))
        {
            return None;
        }
        let missing_anchor = || text(en, "找不到链接指向的标题", "Linked heading not found");
        if let Some(frag) = url.strip_prefix('#') {
            return (!frag.is_empty() && !self.slugs.contains(&fragment_slug(frag)))
                .then(missing_anchor);
        }
        if url.is_empty() {
            return Some(text(en, "链接地址为空", "Empty link destination"));
        }
        let decoded = decode_image_path(url);
        let Some(path) = self.doc.local_path(url, false).or_else(|| {
            if !decoded.is_empty() && std::path::Path::new(&decoded).extension().is_none() {
                let raw = url.split(['?', '#']).next()?;
                self.doc.local_path(&format!("{raw}.md"), false)
            } else {
                None
            }
        }) else {
            return Some(text(
                en,
                "链接目标不存在或不在文稿目录内",
                "Link target missing or outside the document folder",
            ));
        };
        let (_, frag) = url.split_once('#')?;
        if frag.is_empty() || !is_markdown(&path) {
            return None;
        }
        let slug = fragment_slug(frag);
        if self
            .doc
            .path
            .as_deref()
            .and_then(|p| p.canonicalize().ok())
            .as_ref()
            == Some(&path)
        {
            return (!self.slugs.contains(&slug)).then(missing_anchor);
        }
        if !self.other.contains_key(&path) {
            let headings = (|| {
                self.other_bytes += path.metadata().ok()?.len();
                if self.other.len() >= 64 || self.other_bytes > 32 * 1024 * 1024 {
                    return None;
                }
                let loaded = storage::read_markdown_file(&path).ok()?;
                let marks = scan(&loaded.text, None, en).ok()?;
                Some(marks.headings.into_iter().map(|h| h.slug).collect())
            })();
            self.other.insert(path.clone(), headings);
        }
        match self.other.get(&path).and_then(Option::as_ref) {
            Some(slugs) => (!slugs.contains(&slug)).then(missing_anchor),
            None => Some(text(
                en,
                "无法检查目标文稿中的标题",
                "Unable to verify headings in the linked document",
            )),
        }
    }

    fn check(&mut self, r: &Reference, cancelled: &dyn Fn() -> bool) -> Option<String> {
        if !web_url(r.url.trim()) {
            return self.local(r);
        }
        let Ok(mut url) = Url::parse(r.url.trim()) else {
            return Some(text(self.english, "网址无效", "Invalid URL"));
        };
        let web = self.web.as_mut()?;
        url.set_fragment(None);
        let en = self.english;
        self.checked
            .entry(url.to_string())
            .or_insert_with(|| {
                web.fetch(url.as_str(), false, cancelled).err().map(|err| {
                    if en {
                        format!("Could not verify link · {err}")
                    } else {
                        format!("无法验证外链 · {err}")
                    }
                })
            })
            .clone()
    }
}

pub(crate) fn preflight(
    mut doc: Document,
    online: bool,
    english: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<CheckReport, String> {
    let source = doc.load(english)?;
    if source.len() as u64 > storage::MAX_DOC_BYTES {
        return Err(super::assets::too_large(english));
    }
    let marks = scan(&source, None, english)?;
    let mut report = CheckReport {
        headings: marks.headings.len(),
        formulas: marks.formulas.len(),
        ..Default::default()
    };
    let mut checks = Checks {
        doc: &doc,
        slugs: marks.headings.iter().map(|h| h.slug.clone()).collect(),
        english,
        other: HashMap::new(),
        other_bytes: 0,
        web: online.then(|| Web::new(english)),
        checked: HashMap::new(),
    };
    let mut issues: Vec<(usize, String, Option<QuickFix>)> = Vec::new();
    let mut previous = 0;
    for h in &marks.headings {
        if h.plain.trim().is_empty() {
            issues.push((
                h.start,
                text(english, "标题为空", "Empty heading"),
                Some(QuickFix::RemoveEmptyHeading),
            ));
        } else if h.level > previous + 1 {
            let target_level = (previous + 1).max(1);
            let msg = if previous == 0 {
                if english {
                    format!("First heading is H{}. Consider H1", h.level)
                } else {
                    format!("首个标题为 H{}，建议从 H1 开始", h.level)
                }
            } else if english {
                format!("Heading skips a level · H{previous} → H{}", h.level)
            } else {
                format!("标题层级跳跃 · H{previous} → H{}", h.level)
            };
            issues.push((
                h.start,
                msg,
                Some(QuickFix::FixHeadingLevel { target_level }),
            ));
        }
        previous = h.level;
    }
    for (start, expr) in &marks.formulas {
        if let Some(error) = formula_issue(expr, english) {
            issues.push((*start, error, None));
        }
    }
    for pos in marks.broken {
        issues.push((
            pos,
            text(
                english,
                "未找到链接或图片的引用定义",
                "Missing link or image reference definition",
            ),
            None,
        ));
    }
    let mut targets = HashMap::new();
    for r in marks.references {
        if cancelled() {
            return Err(cancelled_message(english));
        }
        if r.image {
            report.images += 1;
        } else {
            report.links += 1;
        }
        if web_url(r.url.trim()) {
            report.remote += 1;
        }
        if let Some(message) = checks.check(&r, cancelled) {
            // Select only a replaceable destination on this line. Shared
            // definitions may be many paragraphs away from the reported use.
            if let Some(span) = r.target
                && span.start >= r.start
                && span.start - r.start <= 2048
                && !source[r.start..span.start].contains(['\r', '\n'])
            {
                targets.insert(r.start, span);
            }
            let fix = if !r.image
                && !web_url(r.url.trim())
                && doc.local_path(r.url.trim(), false).is_none()
            {
                can_create_missing_note_rel(&doc, &r.url)
                    .map(|rel_path| QuickFix::CreateMissingNote { rel_path })
            } else {
                None
            };
            issues.push((r.start, message, fix));
        }
    }
    issues.sort_by_key(|(at, _, _)| *at);
    let mut previous = 0;
    let mut line = 1;
    for (start, message, fix) in issues {
        line += source[previous..start].matches('\n').count();
        previous = start;
        // The excerpt is for orientation only. Omit URL queries / userinfo.
        let excerpt = source[start..]
            .chars()
            .take(60)
            .take_while(|&ch| !matches!(ch, '\r' | '\n' | '(' | '<' | '?'))
            .collect::<String>();
        report.issues.push(Issue {
            start,
            target: targets.remove(&start),
            line,
            message,
            excerpt,
            fix,
        });
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn structured_formula_validation_handles_braces_environments_and_arguments() {
        for ok in [
            r"\frac{1}{2}",
            r"\frac12",
            r"\sqrt[3]{x}",
            r"\bar{x} + \vec v + \widehat{\alpha}",
            r"\frac{\dot{x}}{\overline{a+b}}",
            r"\left\{ a \right\}",
            r"\begin{matrix}a\\b\end{matrix}",
            r"f(x)=x^2 + \alpha_i",
        ] {
            assert_eq!(formula_issue(ok, true), None, "{ok}");
        }
        for bad in [
            r"\frac{1}",
            r"{x",
            r"x}",
            r"x^",
            r"\sqrt[3]",
            r"\bar",
            r"\overline{\ddot}",
            r"\begin{a}\end{b}",
            r"\left(a",
        ] {
            assert!(formula_issue(bad, false).is_some(), "{bad}");
        }
    }
}
