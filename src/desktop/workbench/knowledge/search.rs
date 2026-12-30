//! Search immutable editor snapshots first. Never include a second, potentially
//! stale on-disk copy of a document with unsaved changes.

use super::*;
use regex::RegexBuilder;

const RESULT_LIMIT: usize = 1000;

#[derive(Clone)]
pub(in crate::desktop::workbench) enum Stamp {
    Buffer(usize, u64),
    Disk(Arc<str>),
}

pub(super) struct Hit {
    pub group: Option<String>,
    pub line: usize,
    pub before: String,
    pub matched: String,
    pub after: String,
    pub path: Option<PathBuf>,
    pub tab: Option<usize>,
    pub landing: Landing,
}

#[derive(Clone)]
pub(super) struct MissingLink {
    pub raw_url: String,
    pub label: String,
    pub line: usize,
    pub wiki: bool,
}

#[derive(Default)]
pub(super) struct Results {
    pub hits: Vec<Hit>,
    pub rows: Vec<Row>,
    pub groups: usize,
    pub skipped: usize,
    pub unresolved: usize,
    pub missing_links: Vec<MissingLink>,
    pub limited: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Row {
    Header(usize),
    Hit(usize),
}

impl Results {
    fn group_destinations(&mut self) {
        // Stable sorting preserves the order of links within each file.
        self.hits.sort_by(|a, b| a.path.cmp(&b.path));
        self.groups = 0;
        self.rows.clear();
        for index in 0..self.hits.len() {
            if index == 0 || self.hits[index - 1].path != self.hits[index].path {
                self.groups += 1;
                self.rows.push(Row::Header(index));
            } else {
                self.hits[index].group = None;
            }
            self.rows.push(Row::Hit(index));
        }
    }
}

fn clip_match(text: &str, offset: Range<usize>) -> (String, String, String) {
    let before = &text[text.ceil_char_boundary(offset.start.saturating_sub(92))..offset.start];
    let after = &text[offset.end..text.floor_char_boundary((offset.end + 160).min(text.len()))];
    let before = before
        .rsplit(['\r', '\n'])
        .next()
        .unwrap_or_default()
        .trim_start();
    let after = after
        .split(['\r', '\n'])
        .next()
        .unwrap_or_default()
        .trim_end();
    let matched = &text[offset];
    let mut shown = matched[..matched.floor_char_boundary(152.min(matched.len()))]
        .replace(['\r', '\n', '\t'], " ");
    if shown.len() < matched.len() {
        shown.push('…');
    }
    (before.replace('\t', " "), shown, after.replace('\t', " "))
}

fn link_label(text: &str, usage: Range<usize>, wiki: bool) -> Range<usize> {
    if wiki {
        return usage;
    }
    let raw = &text[usage.clone()];
    if let Some(end) = raw.find(']')
        && end > 1
    {
        return usage.start + 1..usage.start + end;
    }
    usage
}

struct Document<'a> {
    text: &'a str,
    name: String,
    path: Option<&'a Path>,
    tab: Option<usize>,
    stamp: Stamp,
}

struct Search<'a, C> {
    ws: &'a Workspace,
    page: Page,
    pattern: regex::Regex,
    catalog: links::Catalog,
    cancelled: &'a C,
    result: Results,
}

impl<C: Fn() -> bool> Search<'_, C> {
    fn document(&mut self, doc: Document<'_>) -> Result<(), String> {
        let text = doc.text;
        let mut name = Some(doc.name);
        let mut line = 1;
        let mut line_start = 0;
        let result = &mut self.result;
        let mut add = |range: Range<usize>, target: Option<(&Path, Option<&str>)>| {
            if result.hits.len() == RESULT_LIMIT {
                result.limited = true;
                return false;
            }
            line += text.as_bytes()[line_start..range.start]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            line_start = range.start;
            let (before, matched, after) = clip_match(text, range.clone());
            let (path, tab, landing, group) = if let Some((dest, fragment)) = target {
                let heading = fragment.map(str::to_owned);
                (
                    Some(dest.to_owned()),
                    None,
                    Landing::Heading(heading),
                    Some(self.ws.short_path(dest)),
                )
            } else {
                (
                    doc.path.map(Path::to_owned),
                    doc.tab,
                    Landing::Text(range, doc.stamp.clone()),
                    name.take(),
                )
            };
            if group.is_some() {
                result.groups += 1;
                result.rows.push(Row::Header(result.hits.len()));
            }
            result.rows.push(Row::Hit(result.hits.len()));
            result.hits.push(Hit {
                group,
                line,
                before,
                matched,
                after,
                path,
                tab,
                landing,
            });
            true
        };
        match self.page {
            Page::Search { .. } => {
                for found in self.pattern.find_iter(text) {
                    if (self.cancelled)() || (!found.is_empty() && !add(found.range(), None)) {
                        break;
                    }
                }
            }
            Page::Links { outgoing } => {
                let Some(current) = self.ws.current().path.as_deref() else {
                    return Err(unsaved_links_message(self.ws.en).into());
                };
                let current_key = links::key(current);
                let file_matches = self
                    .pattern
                    .is_match(name_for_filter(doc.path, doc.tab, self.ws).as_str());
                let catalog = &self.catalog;
                let mut missing = 0;
                links::visit_links(text, |link| {
                    if (self.cancelled)() {
                        return Err(String::new());
                    }
                    let Some(dest) = catalog.resolve(doc.path, link.url, link.wiki) else {
                        missing += usize::from(outgoing);
                        if outgoing
                            && result.missing_links.len() < 100
                            && (self.pattern.is_match(link.url)
                                || self.pattern.is_match(&text[link.usage.clone()]))
                            && links::local_target(link.url)
                            && !link.url.trim().is_empty()
                            && !link.url.trim().starts_with(['#', '?'])
                        {
                            let raw_url = link
                                .url
                                .trim()
                                .split(['#', '?'])
                                .next()
                                .unwrap_or_default()
                                .trim()
                                .to_owned();
                            if !raw_url.is_empty() {
                                let label_range = link_label(text, link.usage.clone(), link.wiki);
                                let link_line = 1 + text.as_bytes()[..link.usage.start]
                                    .iter()
                                    .filter(|&&b| b == b'\n')
                                    .count();
                                result.missing_links.push(MissingLink {
                                    raw_url,
                                    label: text[label_range].to_owned(),
                                    line: link_line,
                                    wiki: link.wiki,
                                });
                            }
                        }
                        return Ok(());
                    };
                    if !outgoing && links::key(dest) != current_key {
                        return Ok(());
                    }
                    let range = link_label(text, link.usage.clone(), link.wiki);
                    let name_matches = if outgoing {
                        self.pattern.is_match(&self.ws.short_path(dest))
                    } else {
                        file_matches
                    };
                    if !name_matches && !self.pattern.is_match(&text[link.usage]) {
                        return Ok(());
                    }
                    let (_, fragment) = local_link_target(link.url);
                    add(range, outgoing.then_some((dest, fragment)));
                    Ok(())
                })?;
                result.unresolved += missing;
            }
            Page::Rename | Page::Ambiguous { .. } => unreachable!(),
        }
        Ok(())
    }

    fn file(&mut self, path: &Path, tab: Option<usize>) -> Result<(), String> {
        match read_markdown_file(path) {
            Ok(file) => self.document(Document {
                text: &file.text,
                path: Some(path),
                tab,
                name: self.ws.short_path(path),
                stamp: Stamp::Disk(file.snapshot.sha256_hex.into()),
            })?,
            Err(_) => self.result.skipped += 1,
        }
        Ok(())
    }
}

fn name_for_filter(path: Option<&Path>, id: Option<usize>, ws: &Workspace) -> String {
    if let Some(path) = path {
        return ws.short_path(path);
    }
    ws.open
        .iter()
        .find(|doc| Some(doc.id) == id)
        .map(|doc| doc.title.clone())
        .unwrap_or_default()
}

pub(super) fn unsaved_links_message(en: bool) -> &'static str {
    label(
        en,
        "Save this document to resolve its links.",
        "请先保存当前文稿，再查看它的链接。",
    )
}

pub(super) fn run(
    ws: &Workspace,
    page: Page,
    query: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<Results, String> {
    if matches!(page, Page::Links { .. }) && ws.current().path.is_none() {
        return Err(unsaved_links_message(ws.en).into());
    }
    let regex = matches!(page, Page::Search { regex: true, .. });
    let case = matches!(page, Page::Search { case: true, .. });
    let raw = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    let pattern = RegexBuilder::new(&raw)
        .case_insensitive(!case)
        .multi_line(true)
        .crlf(true)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|_| {
            label(
                ws.en,
                "Invalid or overly complex regular expression.",
                "正则表达式无效或过于复杂。",
            )
            .to_owned()
        })?;
    let scan = ws.scan(cancelled);
    let mut catalog = links::Catalog::default();
    if matches!(page, Page::Links { .. }) {
        catalog = links::Catalog::new(ws.root.as_deref(), &scan.entries);
        for tab in &ws.open {
            if let Some(path) = &tab.path {
                catalog.add(path);
            }
        }
    }
    let mut search = Search {
        ws,
        page: page.clone(),
        pattern,
        catalog,
        cancelled,
        result: Results {
            skipped: scan.unreadable,
            ..Results::default()
        },
    };
    let mut seen = HashSet::new();
    for tab in &ws.open {
        if cancelled() || search.result.limited {
            break;
        }
        if let Some(path) = &tab.path {
            seen.insert(links::key(path));
        }
        if let Page::Links { outgoing } = page
            && outgoing != (tab.id == ws.active)
        {
            continue;
        }
        if let Some(text) = &tab.buffer {
            search.document(Document {
                text,
                name: name_for_filter(tab.path.as_deref(), Some(tab.id), ws),
                path: tab.path.as_deref(),
                tab: Some(tab.id),
                stamp: Stamp::Buffer(tab.id, tab.revision),
            })?;
        } else if let Some(path) = &tab.path {
            search.file(path, Some(tab.id))?;
        }
    }
    if matches!(page, Page::Links { outgoing: true }) {
        search.result.group_destinations();
    } else {
        for entry in scan.entries {
            if cancelled() || search.result.limited {
                break;
            }
            if entry.is_dir || seen.contains(&links::key(&entry.path)) {
                continue;
            }
            if matches!(page, Page::Links { .. }) && !links::markdown(&entry.path) {
                continue;
            }
            search.file(&entry.path, None)?;
        }
    }
    Ok(search.result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn opened(id: usize, path: Option<PathBuf>, text: &str) -> Opened {
        Opened {
            id,
            title: "草稿".to_owned(),
            path,
            sha: None,
            revision: 2,
            blocked: true,
            buffer: Some(text.into()),
        }
    }

    const PLAIN: Page = Page::Search {
        case: false,
        regex: false,
    };

    #[test]
    fn switching_the_links_panel_to_an_untitled_document_needs_a_path() {
        let ws = Workspace {
            root: None,
            active: 1,
            en: false,
            open: vec![opened(1, None, "[[missing]]"), opened(2, None, "other")],
        };
        for outgoing in [false, true] {
            let result = run(&ws, Page::Links { outgoing }, "", &|| false);
            assert!(matches!(result, Err(message) if message == unsaved_links_message(false)));
        }
    }

    #[test]
    fn unsaved_buffers_override_disk_and_results_are_grouped_with_utf8_offsets() {
        let root = tempfile::tempdir().unwrap();
        let p = root.path().join("a.md");
        fs::write(&p, "old target").unwrap();
        fs::write(root.path().join("b.md"), "Target").unwrap();
        let ws = Workspace {
            root: Some(root.path().to_owned()),
            active: 1,
            en: false,
            open: vec![
                opened(1, Some(p), "第一行\r\n🙂target TARGET"),
                opened(2, None, "我的 target"),
            ],
        };
        let result = run(&ws, PLAIN, "target", &|| false).unwrap();
        assert_eq!(result.hits.len(), 4);
        assert_eq!(result.groups, 3);
        assert_eq!(result.hits[0].before, "🙂");
        assert_eq!(result.hits[0].line, 2);
        assert_eq!(result.hits[1].line, 2);
        assert!(result.hits[1].group.is_none());
        assert_eq!(result.hits[2].tab, Some(2));
        assert!(run(&ws, PLAIN, "old", &|| false).unwrap().hits.is_empty());
        assert!(run(&ws, PLAIN, "target", &|| true).unwrap().hits.is_empty());
        assert!(
            run(
                &ws,
                Page::Search {
                    regex: true,
                    case: true
                },
                "[",
                &|| false
            )
            .is_err()
        );
    }

    #[test]
    fn incoming_and_outgoing_links_resolve_open_buffers_and_nested_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("notes")).unwrap();
        fs::write(root.join("a.md"), "[one](notes/b.md#标题)\n[[b|two]]").unwrap();
        let ws = Workspace {
            root: Some(root.to_owned()),
            active: 1,
            en: true,
            open: vec![
                opened(
                    1,
                    Some(root.join("notes/b.md")),
                    "[Return](../a.md)\n[[Missing]]",
                ),
                opened(2, Some(root.join("c.md")), "[[b#Heading]]"),
            ],
        };
        let back = run(&ws, Page::Links { outgoing: false }, "", &|| false).unwrap();
        assert_eq!(back.hits.len(), 3);
        assert_eq!(back.groups, 2);
        let forward = run(&ws, Page::Links { outgoing: true }, "", &|| false).unwrap();
        assert_eq!(forward.hits.len(), 1);
        assert_eq!(forward.hits[0].path, Some(root.join("a.md")));
        assert_eq!(forward.unresolved, 1);
        assert_eq!(forward.missing_links.len(), 1);
        assert_eq!(forward.missing_links[0].raw_url, "Missing");
    }

    #[test]
    fn limit_and_unicode_snippets_are_bounded_even_on_one_line() {
        let ws = Workspace {
            root: None,
            active: 1,
            en: true,
            open: vec![opened(1, None, &"例🙂".repeat(3000))],
        };
        let rows = run(&ws, PLAIN, "🙂", &|| false).unwrap();
        assert_eq!(rows.hits.len(), RESULT_LIMIT);
        assert!(rows.limited);
        assert!(
            rows.hits
                .iter()
                .all(|hit| hit.matched == "🙂" && hit.before.len() <= 92 && hit.after.len() <= 160)
        );
    }
}
