//! The installer and portable application carry the same offline reading material.
use marktype::export::html::{HtmlExportOptions, HtmlExportResult, export_to_html_with_report};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const INSTALLER: &str = include_str!("../packaging/windows/setup.iss");

fn portable_files() -> BTreeSet<&'static str> {
    let manifest = include_str!("../scripts/build-portable.ps1")
        .split_once("$packageFiles = @(")
        .expect("portable manifest")
        .1
        .split_once(')')
        .expect("end of portable manifest")
        .0;
    manifest.split('\'').skip(1).step_by(2).collect()
}

#[test]
fn windows_packages_install_the_same_files_in_the_same_directories() {
    let portable = portable_files();
    let mut installed = BTreeSet::new();
    for line in INSTALLER.lines().filter(|line| line.starts_with("Source:")) {
        let mut quoted = line.split('"').skip(1).step_by(2);
        let file = quoted
            .next()
            .unwrap()
            .strip_prefix(r"..\..\dist\MarkType\")
            .unwrap();
        let dir = file
            .rsplit_once('\\')
            .map_or(String::new(), |(dir, _)| format!(r"\{dir}"));
        assert_eq!(quoted.next().unwrap(), format!("{{app}}{dir}"), "{file}");
        assert!(
            installed.insert(file.replace('\\', "/")),
            "duplicate {file}"
        );
    }
    assert_eq!(
        installed
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        portable
    );
    assert!(portable.contains("marktype.exe") && portable.contains("README.md"));
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    for name in portable.iter().filter(|name| **name != "marktype.exe") {
        assert!(repo.join(name).is_file(), "missing {name}");
    }
}

#[test]
fn guides_can_be_followed_offline_in_both_packages() {
    let files = portable_files();
    for guide in files.iter().filter(|name| name.ends_with(".md")) {
        let path = Path::new(guide);
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
        for event in Parser::new_ext(&text, Options::ENABLE_TABLES) {
            let Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) = event
            else {
                continue;
            };
            let url = dest_url.as_ref();
            if url.contains("://") || url.starts_with("mailto:") {
                continue;
            }
            let (target, anchor) = url.split_once('#').unwrap_or((url, ""));
            let mut resolved = if target.is_empty() {
                path.to_owned()
            } else {
                path.parent().unwrap().to_owned()
            };
            for part in target.split('/').filter(|s| !s.is_empty()) {
                match part {
                    "." => {}
                    ".." => assert!(resolved.pop(), "{guide} links outside the package"),
                    name => resolved.push(name),
                }
            }
            let name = resolved.to_string_lossy().replace('\\', "/");
            assert!(
                files.contains(name.as_str()),
                "{guide} links to missing {url}"
            );
            if !anchor.is_empty() {
                // Actual heading IDs handle punctuation, mixed case, spaces
                // and duplicate headings. A literal line comparison cannot.
                let target = render_guide(&resolved, false);
                assert!(
                    target.html.contains(&format!(r#" id="{anchor}""#)),
                    "{guide} links to missing heading {url}"
                );
            }
        }
    }
}

fn render_guide(relative: &Path, embed: bool) -> HtmlExportResult {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    export_to_html_with_report(
        &fs::read_to_string(&path).unwrap(),
        HtmlExportOptions {
            title: "MarkType",
            palette: Default::default(),
            light_print: false,
            english: false,
            base_dir: path.parent(),
            inline_local_images: embed,
            show_toc: true,
            highlight_code: None,
            render_mermaid: None,
        },
        &path.with_extension("html"),
    )
}

#[test]
fn readme_exports_with_all_its_illustrations_embedded() {
    let report = render_guide(Path::new("README.md"), true);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let images = report.html.matches("<img ").count();
    assert!(images > 0);
    assert_eq!(
        images,
        report.html.matches(r#"<img src="data:image/"#).count()
    );
    assert!(!report.html.contains("<script"));
}

#[test]
fn installer_defaults_and_windows_helper_match_the_app_version() {
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        INSTALLER
            .lines()
            .any(|line| line.trim() == format!("#define AppVersion \"{version}\""))
    );
    assert!(
        include_str!("../crates/marktype-win/Cargo.toml")
            .lines()
            .any(|line| line == format!("version = \"{version}\""))
    );
}
