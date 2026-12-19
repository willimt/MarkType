//! A single resolver for following links, finding their sources and rewriting them.
//! A candidate must be indexed. For extensionless Markdown paths we also
//! check whether the literal name is already occupied outside the index.

use super::super::markdown_spans::{label_end, unescaped};
use super::*;
use crate::preferences::workspace_path_key;
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Component;

pub(super) fn key(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in workspace_path_key(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if out.file_name().is_some_and(|name| name != "..") => {
                out.pop();
            }
            Component::ParentDir if out.has_root() => {}
            _ => out.push(part),
        }
    }
    out
}

pub(super) fn markdown(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "md" | "mdx" | "markdown" | "txt"
        )
    })
}

pub(super) fn local_target(raw: &str) -> bool {
    let path = raw.split(['#', '?']).next().unwrap_or_default();
    let decoded = crate::export::percent_decode_path(path);
    !decoded.contains(':')
        && !decoded.starts_with(['/', '\\'])
        && !decoded.contains(char::is_control)
}

fn can_infer_extension(path: &Path) -> bool {
    // A pruned directory, a non-document file or even a dangling symlink
    // takes precedence over a guessed extension. Never guess on an I/O error
    // or when a missing parent made the entire path unresolvable.
    matches!(
        std::fs::symlink_metadata(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
    ) && path.parent().is_some_and(Path::is_dir)
}

#[derive(Default)]
pub(super) struct Catalog {
    root: Option<PathBuf>,
    documents: HashMap<PathBuf, PathBuf>,
    directories: HashSet<PathBuf>,
    // Multiple documents can share a short name; track all candidates so an
    // ambiguous Wiki link can offer a picker instead of picking arbitrarily.
    names: HashMap<OsString, Vec<PathBuf>>,
}

impl Catalog {
    pub(super) fn new(root: Option<&Path>, entries: &[FolderEntry]) -> Self {
        let mut this = Self {
            root: root.map(key),
            ..Self::default()
        };
        for entry in entries {
            if entry.is_dir {
                this.directories.insert(key(&entry.path));
            } else {
                this.add(&entry.path);
            }
        }
        this
    }

    /// Following a link runs on the UI thread. Only index entries that
    /// can match its final component, even in a very large workspace.
    pub(super) fn for_link(root: Option<&Path>, entries: &[FolderEntry], url: &str) -> Self {
        let mut catalog = Self::new(root, &[]);
        let (rel, _) = local_link_target(url);
        let Some(name) = rel.file_name() else {
            return catalog;
        };
        for entry in entries {
            if [entry.path.file_name(), entry.path.file_stem()]
                .into_iter()
                .flatten()
                .any(|part| part.eq_ignore_ascii_case(name))
            {
                if entry.is_dir {
                    catalog.directories.insert(key(&entry.path));
                } else {
                    catalog.add(&entry.path);
                }
            }
        }
        catalog
    }

    pub(super) fn add(&mut self, path: &Path) {
        if !markdown(path) {
            return;
        }
        let id = key(path);
        if self.documents.contains_key(&id) {
            return;
        }
        if self.root.as_ref().is_some_and(|root| id.starts_with(root)) {
            for name in [id.file_stem(), id.file_name()].into_iter().flatten() {
                let list = self.names.entry(name.to_owned()).or_default();
                if !list.contains(&id) {
                    list.push(id.clone());
                }
            }
        }
        self.documents.insert(id, path.to_owned());
    }

    fn at(&self, path: &Path, wiki: bool) -> Option<&Path> {
        if let Some(exact) = self.documents.get(path) {
            return Some(exact);
        }
        if !wiki && path.extension().is_some() {
            return None;
        }
        for ext in ["md", "markdown", "mdx", "txt"] {
            let candidate = path.with_added_extension(ext);
            if let Some(found) = self.documents.get(&candidate) {
                return Some(found);
            }
        }
        None
    }

    pub(super) fn resolve(&self, from: Option<&Path>, url: &str, wiki: bool) -> Option<&Path> {
        let url = url.trim();
        if !local_target(url) || url.is_empty() {
            return None;
        }
        let (relative, _) = local_link_target(url);
        if relative.as_os_str().is_empty() {
            return self.documents.get(&key(from?)).map(PathBuf::as_path);
        }
        // Path normalization strips trailing separators and dots. A directory
        // reference such as "notes.md/" cannot refer to a regular document.
        if !wiki
            && matches!(
                relative.to_string_lossy().rsplit(['/', '\\']).next(),
                Some("" | "." | "..")
            )
        {
            return None;
        }
        if let Some(dir) = from.and_then(Path::parent).or(self.root.as_deref()) {
            let literal = dir.join(&relative);
            let path = key(&literal);
            if self.directories.contains(&path) {
                return None;
            }
            if let Some(found) = self.at(&path, wiki) {
                if !wiki && path.extension().is_none() && !can_infer_extension(&literal) {
                    return None;
                }
                return Some(found);
            }
        }
        // Only Wiki shortcuts search other directories by name. In a regular
        // Markdown link, a missing relative file must stay unresolved.
        if !wiki || url.starts_with('.') {
            return None;
        }
        let relative = key(&relative);
        if relative.components().count() == 1 {
            let list = self.names.get(relative.as_os_str())?;
            let [single] = list.as_slice() else {
                return None;
            };
            self.documents.get(single).map(PathBuf::as_path)
        } else {
            let root = key(self.root.as_deref()?);
            let path = key(&root.join(relative));
            path.starts_with(root)
                .then(|| self.at(&path, true))
                .flatten()
        }
    }

    pub(super) fn ambiguous_candidates(
        &self,
        from: Option<&Path>,
        url: &str,
        wiki: bool,
    ) -> Vec<PathBuf> {
        let url = url.trim();
        if !wiki || !local_target(url) || url.is_empty() || url.starts_with('.') {
            return Vec::new();
        }
        if self.resolve(from, url, true).is_some() {
            return Vec::new();
        }
        let (relative, _) = local_link_target(url);
        let relative = key(&relative);
        if relative.components().count() != 1 {
            return Vec::new();
        }
        let Some(list) = self.names.get(relative.as_os_str()) else {
            return Vec::new();
        };
        if list.len() <= 1 {
            return Vec::new();
        }
        let mut out: Vec<PathBuf> = list
            .iter()
            .filter_map(|id| self.documents.get(id).cloned())
            .collect();
        out.sort();
        out
    }
}

pub(super) struct Link<'a> {
    pub url: &'a str,
    pub usage: Range<usize>,
    /// The destination's filename and directory only. Titles, link labels,
    /// Wiki aliases, fragments and query strings must remain byte-identical.
    pub path: Option<Range<usize>>,
    pub wiki: bool,
}

fn strip_entity(raw: &str, expected: char) -> Option<&str> {
    if expected == '&'
        && let Some(rest) = raw.strip_prefix("&amp;")
    {
        return Some(rest);
    }
    let (digits, rest) = raw.strip_prefix("&#")?.split_once(';')?;
    let code = if let Some(hex) = digits.strip_prefix(['x', 'X']) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        digits.parse().ok()?
    };
    (code == u32::from(expected)).then_some(rest)
}

/// The span begins at the actual delimiter. Never search through the label
/// or title for another copy of the URL when its raw spelling differs.
fn destination(source: &str, span: Range<usize>, marker: &str, url: &str) -> Option<Range<usize>> {
    let value = source.get(span.clone())?.strip_prefix(marker)?.trim_start();
    let value = value.strip_prefix('<').unwrap_or(value);
    let mut path_len = url.find(['#', '?']).unwrap_or(url.len());
    let rest = if let Some(rest) = value.strip_prefix(url) {
        rest
    } else if marker != "[[" {
        // pulldown-cmark unescapes punctuation and entities in dest_url.
        let mut rest = value;
        let mut raw_len = None;
        for (pos, c) in url.char_indices() {
            if pos == path_len {
                raw_len = Some(value.len() - rest.len());
            }
            if let Some(tail) = strip_entity(rest, c) {
                rest = tail;
                continue;
            }
            if c.is_ascii_punctuation() {
                rest = rest.strip_prefix('\\').unwrap_or(rest);
            }
            rest = rest.strip_prefix(c)?;
        }
        path_len = raw_len.unwrap_or(value.len() - rest.len());
        rest
    } else {
        return None;
    };
    if !rest.is_empty()
        && !rest.starts_with(['>', ')', '|', ']'])
        && !rest.starts_with(char::is_whitespace)
    {
        return None;
    }
    let start = span.end - value.len();
    Some(start..start + path_len)
}

pub(super) fn visit_links(
    source: &str,
    mut visit: impl FnMut(Link<'_>) -> Result<(), String>,
) -> Result<(), String> {
    if !source.contains('[') {
        return Ok(());
    }
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS;
    let mut events = Parser::new_ext(source, options).into_offset_iter();
    let mut in_image = 0usize;
    while let Some((event, usage)) = events.next() {
        match &event {
            Event::Start(Tag::Image { .. }) => in_image += 1,
            Event::End(TagEnd::Image) => in_image = in_image.saturating_sub(1),
            _ => {}
        }
        if in_image > 0 {
            continue;
        }
        let Event::Start(Tag::Link {
            link_type,
            dest_url,
            id,
            ..
        }) = event
        else {
            continue;
        };
        let url = dest_url.trim();
        if url.is_empty() || !local_target(url) {
            continue;
        }
        let wiki = matches!(link_type, LinkType::WikiLink { .. });
        let path = match link_type {
            LinkType::WikiLink { .. } => destination(source, usage.clone(), "[[", url),
            LinkType::Inline => {
                let mut end = usage.start + 1;
                for (child, span) in events.by_ref() {
                    if span == usage && child == Event::End(TagEnd::Link) {
                        break;
                    }
                    end = span.end;
                }
                label_end(source, end)
                    .and_then(|end| destination(source, end..usage.end, "](", url))
            }
            LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut => {
                events.reference_definitions().get(&id).and_then(|def| {
                    let end = def.span.start + unescaped(source.get(def.span.clone())?, ']')?;
                    destination(source, end..def.span.end, "]:", url)
                })
            }
            _ => continue,
        };
        visit(Link {
            url,
            usage,
            path,
            wiki,
        })?;
    }
    Ok(())
}

fn relative_path(from: &Path, to: &Path) -> Option<String> {
    let base = from.parent()?;
    for (up, ancestor) in base.ancestors().enumerate() {
        if let Ok(suffix) = to.strip_prefix(ancestor) {
            return Some("../".repeat(up) + &suffix.to_str()?.replace('\\', "/"));
        }
    }
    None
}

fn encode(value: &str, wiki: bool) -> String {
    let mut out = String::new();
    for c in value.chars() {
        if c.is_ascii()
            && !c.is_ascii_alphanumeric()
            && !matches!(c, '-' | '_' | '.' | '/' | '~')
            && !(wiki && c == ' ')
        {
            out.push_str(&format!("%{:02X}", c as u8));
        } else {
            out.push(c);
        }
    }
    out
}

/// Prefer the spelling already used by the author. If a short Wiki name
/// would now land on a different note, qualify it relative to its source.
pub(super) fn replacement(
    link: &Link<'_>,
    from: &Path,
    old: &Path,
    new: &Path,
    after: &Catalog,
) -> Option<String> {
    let (original, _) = local_link_target(link.url);
    let shorthand = key(Path::new(original.file_name()?)) != key(Path::new(old.file_name()?));
    let name = if shorthand {
        new.file_stem()?
    } else {
        new.file_name()?
    }
    .to_str()?;
    let value = original.with_file_name(name);
    let preferred = encode(&value.to_str()?.replace('\\', "/"), link.wiki);
    let explicit = encode(&relative_path(from, new)?, link.wiki);
    [preferred, explicit].into_iter().find(|url| {
        after
            .resolve(Some(from), url, link.wiki)
            .is_some_and(|p| key(p) == key(new))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsed_links_preserve_source_ranges_and_skip_code_images_and_urls() {
        let text = "# 标题\n[章节](<docs/文 稿.md#结语> \"标题\") [[ Memo#Part |别名]]\n\
                    [文档][ref] [同一文档][ref]\n\n[ref]: docs/a%20b.md?x#y \"Caption\"\n\n\
                    ![图](memo.md) \x60[[Memo]]\x60 [网](https://example.org)\n\n\
                    \x60\x60\x60md\n[[Memo]]\n\x60\x60\x60\n";
        let mut paths = vec![];
        visit_links(text, |link| {
            paths.push(text[link.path.unwrap()].to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            paths,
            ["docs/文 稿.md", "Memo", "docs/a%20b.md", "docs/a%20b.md"]
        );
    }

    #[test]
    fn encoded_destinations_never_redirect_edits_into_labels_or_titles() {
        let source = concat!(
            "[\x60[x](Old.md)\x60](Old&#46;md)\n\n",
            "[![icon](Old.md)](<Old&#x2E;md?x=1&amp;y=2#head>)\n\n",
            "[nested [text] \\] **bold**](Old.md \"[x](Old.md)\")\n\n",
            "[ref][a\\]:id]\n\n[a\\]:id]: Old.md \"extra ]: Old.md\"\n",
        );
        let mut ranges = Vec::new();
        visit_links(source, |link| {
            assert!(link.url.starts_with("Old.md"));
            ranges.push(link.path.unwrap());
            Ok(())
        })
        .unwrap();
        assert_eq!(ranges.len(), 4);
        let mut changed = source.to_owned();
        for range in ranges.into_iter().rev() {
            changed.replace_range(range, "New.md");
        }
        assert_eq!(
            changed,
            concat!(
                "[\x60[x](Old.md)\x60](New.md)\n\n",
                "[![icon](Old.md)](<New.md?x=1&amp;y=2#head>)\n\n",
                "[nested [text] \\] **bold**](New.md \"[x](Old.md)\")\n\n",
                "[ref][a\\]:id]\n\n[a\\]:id]: New.md \"extra ]: Old.md\"\n",
            )
        );
    }

    #[test]
    fn collapsed_image_and_empty_labels_keep_the_outer_link_destination() {
        let source = "[![cover][]](Old.md \"title\") [](Other.md)\n\n> [标题\r\n>   ](Wrapped.md)\n\n[cover]: icon.png";
        let mut paths = Vec::new();
        visit_links(source, |link| {
            paths.push(&source[link.path.unwrap()]);
            Ok(())
        })
        .unwrap();
        assert_eq!(paths, ["Old.md", "Other.md", "Wrapped.md"]);
    }

    #[test]
    fn inference_requires_a_confirmed_missing_entry_in_a_real_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let literal = root.join("Note");
        assert!(can_infer_extension(&literal));
        assert!(!can_infer_extension(&root.join("invalid\0path")));
        assert!(!can_infer_extension(&root.join("missing/Note")));
        std::fs::write(root.join("file"), "not a directory").unwrap();
        assert!(!can_infer_extension(&root.join("file/Note")));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("missing"), &literal).unwrap();
            assert!(!can_infer_extension(&literal));
        }
    }

    #[test]
    fn local_resolution_prefers_siblings_and_rejects_ambiguous_shortcuts() {
        let mut catalog = Catalog::new(Some(Path::new("root")), &[]);
        for path in [
            "root/a/Memo.md",
            "root/b/Memo.md",
            "root/标题 #.md",
            "root/a/index.md",
        ] {
            catalog.add(Path::new(path));
        }
        let resolve = |from, url| catalog.resolve(Some(Path::new(from)), url, true);
        assert_eq!(
            resolve("root/a/index.md", "Memo#FAQ"),
            Some(Path::new("root/a/Memo.md"))
        );
        assert_eq!(
            resolve("root/a/index.md", "../标题%20%23.md#FAQ"),
            Some(Path::new("root/标题 #.md"))
        );
        assert!(resolve("root/other.md", "Memo").is_none());
        assert_eq!(
            catalog.ambiguous_candidates(Some(Path::new("root/other.md")), "Memo#FAQ", true),
            vec![
                PathBuf::from("root/a/Memo.md"),
                PathBuf::from("root/b/Memo.md")
            ]
        );
        for url in [
            "https://example.org",
            "//server/a.md",
            "file:///a.md",
            "javascript%3Afoo",
            "%5C%5Cserver",
        ] {
            assert!(!local_target(url));
        }
    }
}
