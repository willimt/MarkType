use super::*;
use crate::rich_editor::tables::CellSelection;

#[test]
fn excessive_visual_replace_leaves_document_and_selection_unchanged() {
    let mut prose = ProseEngine::from_markdown("xx");
    let selection = (prose.selection().from(), prose.selection().to());
    let rep = "x".repeat(crate::storage::MAX_DOC_BYTES as usize / 2 + 1);
    let ranges = [1..2, 2..3];
    let result = prose.try_replace_visual_matches(
        &ranges,
        &rep,
        None,
        crate::preferences::LineEndingPref::Preserve,
    );
    assert!(result.is_err());
    assert_eq!(prose.to_markdown(), "xx");
    assert_eq!(
        (prose.selection().from(), prose.selection().to()),
        selection
    );
    assert!(!prose.undo());
}

#[test]
fn visual_replacement_preserves_the_link_covering_the_match() {
    for (md, query, replacement, expected) in [
        (
            "a [alpha](url \"title\") b",
            "alpha",
            "beta",
            "a [beta](url \"title\") b",
        ),
        ("[alpha](url)", "pha", "🙂", "[al🙂](url)"),
        ("[alpha](url)", "al", "面", "[面pha](url)"),
        (
            "[alpha](a)[alpha](b)",
            "alpha",
            "beta",
            "[beta](a)[beta](b)",
        ),
        ("[alpha](a)[beta](b)", "habe", "x", "[alp](a)x[ta](b)"),
        (
            "[alpha][id]\n\n[id]: url",
            "alpha",
            "beta",
            "[beta][id]\n\n[id]: url",
        ),
        (
            "[alpha][]\n\n[alpha]: url",
            "pha",
            "t",
            "[alt][alpha]\n\n[alpha]: url",
        ),
        (
            "[alpha]\n\n[alpha]: url",
            "alpha",
            "beta",
            "[beta][alpha]\n\n[alpha]: url",
        ),
    ] {
        let mut editor = ProseEngine::from_markdown(md);
        let mut ranges = editor
            .find_visual_matches(&Default::default(), false, query)
            .unwrap();
        if md.contains("[alpha]:") {
            ranges.truncate(1); // Only the displayed label, not the definition.
        }
        assert!(editor.replace_visual_matches(&ranges, replacement));
        assert_eq!(editor.to_markdown().trim_end(), expected);
        assert!(editor.undo());
        assert_eq!(editor.to_markdown(), md);
    }
}

#[test]
fn mixed_html_stays_raw_and_single_image_wrappers_remain_editable() {
    for html in [
        r#"<div><p>Intro</p><img src="foo.png"></div>"#,
        r#"<p><strong>Intro</strong><img src="foo.png"></p>"#,
        r#"<div><img src="foo.png"><img src="other.png"></div>"#,
        r#"<div><!-- keep --><img src="foo.png"></div>"#,
    ] {
        let mut editor = ProseEngine::from_markdown(html);
        assert!(!editor.set_image_width(1, Some(333)));
        assert_eq!(editor.doc().text_content(), html);
        assert_eq!(editor.to_markdown(), html);
    }
    let html = r#"<p align="center"> <img alt='x &amp; y' src='a/b.png'> </p>"#;
    let mut editor = ProseEngine::from_markdown(html);
    assert!(editor.set_image_width(1, Some(333)));
    assert_eq!(
        editor.to_markdown().trim(),
        r#"<p align="center"><img src="a/b.png" alt="x &amp; y" width="333" /></p>"#
    );
}

#[test]
fn image_size_suffix_keeps_the_original_markdown_until_edited() {
    for (alt, caption, width) in [
        ("|640", "", Some(640)),
        ("图注|640x480", "图注", Some(640)),
        ("图|注|12X9", "图|注", Some(12)),
        ("图|注", "图|注", None),
        ("图|0", "图|0", None),
        ("图|640x", "图|640x", None),
    ] {
        let md = format!("![{alt}](image.png \"标题\")\r\n");
        let mut engine = ProseEngine::from_markdown(&md);
        let image = engine.doc().child(0).child(0);
        assert_eq!(image.attrs()["alt"], caption);
        assert_eq!(image.attrs()["width"].as_u64(), width);
        assert_eq!(image.attrs()["title"], "标题");
        assert_eq!(engine.to_markdown(), md);
    }
}

#[test]
fn image_properties_preserve_the_link_and_undo_together() {
    let md = r#"[![原图|640x480](a.png "标题")](target "链接")"#;
    let mut engine = ProseEngine::from_markdown(md);
    let revision = engine.revision();
    assert!(engine.set_image_properties(1, "b.png", "图 & 注", Some(2500), Some("right")));
    assert_eq!(engine.revision(), revision + 1);
    let edited = engine.to_markdown();
    assert_eq!(
        edited.trim_end(),
        r#"[<img src="b.png" alt="图 &amp; 注" title="标题" width="2500" align="right" />](target "链接")"#
    );
    assert_eq!(ProseEngine::from_markdown(&edited).doc(), engine.doc());
    assert!(engine.undo());
    assert_eq!(engine.to_markdown(), md);
    assert!(!engine.undo());
    assert!(engine.redo());
    assert_eq!(engine.to_markdown(), edited);
    assert!(engine.set_image_properties(1, "b.png", "新图", None, Some("left")));
    assert_eq!(
        engine.to_markdown().trim_end(),
        r#"[![新图](b.png "标题")](target "链接")"#
    );
}

#[test]
fn editing_an_image_caption_keeps_blank_lines_and_literal_size_text() {
    let src = "https://example.org/demo.png?x=1&y=2";
    for caption in ["第一行\n\n第二行 <图> & 说明", "图注|640"] {
        let mut prose = ProseEngine::from_markdown("![|640](a.png)\n\n下一段\n");
        assert!(prose.set_image_properties(1, src, caption, None, None));
        let saved = prose.to_markdown();
        assert_eq!(
            ProseEngine::from_markdown(&saved).doc(),
            prose.doc(),
            "{saved}"
        );
        assert_eq!(prose.doc().child(0).child(0).attrs()["alt"], caption);
        assert!(prose.doc().child(0).child(0).attrs()["width"].is_null());
        assert!(!prose.set_image_properties(1, src, caption, None, None));
        assert!(prose.undo());
        assert_eq!(prose.to_markdown(), "![|640](a.png)\n\n下一段\n");
    }
}

#[test]
fn image_properties_reject_invalid_edits_and_allow_the_full_width_range() {
    let md = "![原图](a.png)";
    let mut engine = ProseEngine::from_markdown(md);
    assert!(!engine.set_image_properties(0, "b.png", "", None, None));
    assert!(!engine.set_image_properties(1, " ", "", None, None));
    assert!(!engine.set_image_properties(1, "b.png", "", None, Some("bad")));
    for width in [0, 12001] {
        assert!(!engine.set_image_properties(1, "b.png", "", Some(width), None));
        assert!(!engine.set_image_width(1, Some(width)));
    }
    assert!(!engine.undo());
    assert_eq!(engine.to_markdown(), md);
    for width in [1, 12000] {
        assert!(engine.set_image_width(1, Some(width)));
        assert_eq!(engine.doc().child(0).child(0).attrs()["width"], width);
    }
    assert!(engine.undo());
    assert_eq!(engine.doc().child(0).child(0).attrs()["width"], 1);
}

#[test]
fn pasting_a_single_image_keeps_its_attributes_and_marks() {
    for source in [
        r#"[![图|320](a.png "title")](link)"#,
        r#"<p align="center"><img src="a.png" alt="图" width="320" /></p>"#,
        r#"<img src="a.png" alt="图" width="320" />"#,
    ] {
        let mut target = ProseEngine::from_markdown("before");
        assert!(target.paste_text(source));
        assert_eq!(
            target.doc().child(1),
            ProseEngine::from_markdown(source).doc().child(0)
        );
    }
}

#[test]
fn editing_frontmatter_preserves_format_and_line_endings() {
    for (fence, sep, lang) in [("+++", " =", "toml"), ("---", ":", "yaml")] {
        for eol in ["\n", "\r\n"] {
            let md = format!("{fence}{eol}title{sep} \"old\"{eol}{fence}{eol}{eol}Body{eol}");
            let mut editor = ProseEngine::from_markdown(&md);
            assert_eq!(editor.code_language_at(0).as_deref(), Some(lang));
            let ranges = editor
                .find_visual_matches(&Default::default(), false, "old")
                .unwrap();
            assert!(editor.replace_visual_matches(&ranges, "new"));
            assert_eq!(editor.to_markdown(), md.replace("old", "new"));
            assert!(editor.undo());
            assert_eq!(editor.to_markdown(), md);
        }
    }
}

#[test]
fn enter_never_discards_an_inline_image_beside_a_rule_marker() {
    for md in ["![img](a.jpg)---", "***![img](a.jpg)"] {
        let mut editor = ProseEngine::from_markdown(md);
        let end = editor.doc().child(0).content().size() + 1;
        assert!(editor.set_text_selection(end, end));
        assert!(editor.handle_key("Enter"));
        assert_eq!(editor.to_markdown().trim_end(), md);
    }
}

#[test]
fn paste_over_cross_cell_text_keeps_rows_and_columns_and_undoes_once() {
    let md = "| A | B | C |\n|---|---|---|\n| abc | def | ghi |\n| jkl | mno | pqr |\n";
    for (first, last, expected) in [
        ("bc", "de", "| aok | f | ghi |\n| jkl | mno | pqr |"),
        ("hi", "jk", "| abc | def | gok |\n| l | mno | pqr |"),
    ] {
        for reverse in [true, false] {
            let mut editor = ProseEngine::from_markdown(md);
            let find = |s| {
                editor
                    .find_visual_matches(&Default::default(), false, s)
                    .unwrap()[0]
                    .clone()
            };
            let (from, to) = (find(first).start, find(last).end);
            let (anchor, head) = if reverse { (to, from) } else { (from, to) };
            assert!(editor.set_text_selection(anchor, head));
            assert!(editor.paste_text("ok"));
            assert!(editor.to_markdown().contains(expected));
            assert_eq!(editor.selection().head(), from + 2);
            assert!(editor.insert_text("!"));
            assert!(editor.undo());
            assert!(editor.to_markdown().contains(expected));
            assert!(editor.undo());
            assert_eq!(editor.to_markdown(), md);
        }
    }
}

#[test]
fn paired_typing_keeps_selection_marks_and_undo() {
    let mut engine = ProseEngine::from_markdown("**甲🙂**");
    engine.set_text_selection(4, 1);
    assert!(engine.insert_text("("));
    assert_eq!(engine.doc().text_content(), "(甲🙂)");
    assert_eq!(engine.selection().anchor(), 5);
    assert_eq!(engine.selection().head(), 2);
    assert!(engine.to_markdown().contains("**"));
    assert!(engine.undo());
    assert_eq!(engine.to_markdown(), "**甲🙂**");
}

#[test]
fn pairing_keeps_inline_code_input_rules_and_wraps_select_all() {
    let mut engine = ProseEngine::from_markdown("");
    for input in ["`", "abc", "`"] {
        assert!(engine.insert_text(input));
    }
    assert_eq!(engine.doc().text_content(), "abc");
    assert_eq!(engine.to_markdown().trim(), "`abc`");
    engine.select_all();
    assert!(engine.insert_text("["));
    assert_eq!(engine.doc().text_content(), "[abc]");
}

#[test]
fn pairs_skip_existing_closers_and_respect_literal_input() {
    let mut engine = ProseEngine::from_markdown("");
    assert!(engine.insert_text("("));
    assert_eq!(engine.doc().text_content(), "()");
    assert_eq!(engine.selection().head(), 2);
    assert!(engine.insert_text(")"));
    assert_eq!(engine.doc().text_content(), "()");
    assert_eq!(engine.selection().head(), 3);
    for literal in ["(", "*", "\""] {
        let mut engine = ProseEngine::from_markdown("abc");
        engine.set_text_selection(1, 4);
        assert!(engine.insert_text_with_pairs(literal, false));
        assert_eq!(engine.doc().text_content(), literal);
    }
    let mut engine = ProseEngine::from_markdown("");
    engine.set_preedit("拼");
    assert!(engine.commit_preedit("("));
    assert_eq!(engine.doc().text_content(), "(");
}

#[test]
fn editor_configuration_shares_no_document_history_or_selection() {
    let mut a = ProseEngine::from_markdown("alpha");
    let mut b = ProseEngine::from_markdown("beta");
    assert!(a.set_text_selection(2, 2));
    assert!(a.insert_text("!"));
    let head = a.selection().head();
    assert!(!b.undo());
    assert!(b.set_text_selection(1, 1));
    assert!(b.insert_text("B"));
    assert_eq!(a.selection().head(), head);
    assert!(a.undo());
    assert_eq!(a.to_markdown().trim(), "alpha");
    assert_eq!(b.to_markdown().trim(), "Bbeta");
    b.set_markdown("fresh");
    assert!(!b.undo());
    assert!(a.redo());
    assert_eq!(a.to_markdown().trim(), "a!lpha");
    assert_eq!(b.to_markdown().trim(), "fresh");
}

#[test]
fn sparse_line_offsets_map_every_utf8_byte_with_mixed_endings() {
    for source in [
        "",
        "中🙂\nplain",
        "\r\n\r\n",
        "中\r\n🙂\r\nhi\n\r",
        "a\nb\nc\r\n",
    ] {
        let (normalized, offsets, crlf) = normalize_line_endings_with_map(source);
        assert_eq!(normalized, source.replace("\r\n", "\n"));
        let pairs = source.matches("\r\n").count();
        assert_eq!(crlf, pairs > 0 && pairs * 2 >= source.matches('\n').count());
        if pairs == 0 {
            assert!(matches!(normalized, std::borrow::Cow::Borrowed(_)));
        }
        let mut raw = 0;
        for i in 0..normalized.len() {
            assert_eq!(offsets.original(i), raw);
            raw += if source.as_bytes()[raw..].starts_with(b"\r\n") {
                2
            } else {
                1
            };
        }
        assert_eq!(offsets.original(normalized.len()), source.len());
    }
}

fn check_full_roundtrip(engine: &mut ProseEngine) {
    let snapshot = engine.snapshot_markdown();
    assert_eq!(engine.markdown(), snapshot);
    let cache = engine.cached_markdown.take().unwrap();
    assert_eq!(cache.text, engine.write_markdown().0);
    engine.cached_markdown = Some(cache);
}

#[test]
fn opening_a_long_article_preserves_heading_offsets_edits_and_crlf() {
    let mut source = String::new();
    for i in 0..180 {
        let body = if i % 20 == 0 {
            "含有 **强调** 的一段。"
        } else {
            "普通段落。"
        };
        source.push_str(&format!("## 第 {i} 节🙂\r\n\r\n{body}沿河的树影映在水中，岸边有一座小桥。\r\n第二行内容。\r\n\r\n"));
    }
    assert!(source.len() > 16 * 1024);
    let mut engine = ProseEngine::from_markdown(&source);
    let (full, _) = engine
        .markdown
        .parse_blocks(engine.schema(), &source.replace("\r\n", "\n"))
        .unwrap();
    assert_eq!(engine.doc(), &full);
    assert_eq!(engine.markdown(), source);
    let headings = engine.headings();
    assert_eq!(headings.len(), 180);
    let pos = headings[137].0;
    assert!(engine.set_text_selection(pos, pos));
    assert!(engine.insert_text("新"));
    assert_eq!(
        engine.markdown(),
        source.replace("## 第 137 节", "## 新第 137 节")
    );
    assert!(engine.undo());
    assert_eq!(engine.markdown(), source);
    assert_eq!(engine.headings(), headings);
}

#[test]
fn isolated_heading_and_rich_paragraph_edits_match_full_validation() {
    for eol in ["\n", "\r\n"] {
        let source = "## Heading\n\n中文 **bold** text and [a](https://example.org/).\n\nLast\n"
            .replace('\n', eol);
        let mut engine = ProseEngine::from_markdown(&source);
        for index in 0..3 {
            let pos = 2
                + (0..index)
                    .map(|i| engine.doc().child(i).node_size())
                    .sum::<usize>();
            assert!(engine.set_text_selection(pos, pos));
            assert!(engine.insert_text("a"));
            check_full_roundtrip(&mut engine);
            for text in ["Z", "中", "🙂"] {
                assert!(engine.insert_text(text));
                let cache = engine.cached_markdown.as_ref().unwrap();
                let last = cache.verified.as_ref().expect("verified isolated block");
                let splice = engine.splice(engine.doc(), true);
                assert!(
                    last.validate_edit(&engine.markdown, engine.doc(), &cache.text, &splice)
                        .is_some()
                );
                check_full_roundtrip(&mut engine);
            }
        }
        assert!(engine.undo());
        check_full_roundtrip(&mut engine);
        assert!(engine.redo());
        check_full_roundtrip(&mut engine);
    }
}

#[test]
fn switching_blocks_rebases_utf8_ranges_after_insertions_and_deletions() {
    for eol in ["\n", "\r\n"] {
        let src = "## First\n\n编辑 **bold** text\n\nLast paragraph\n".replace('\n', eol);
        let mut engine = ProseEngine::from_markdown(&src);
        engine.set_text_selection(2, 2);
        check_full_roundtrip(&mut engine);
        for (index, remove, text) in [
            (0, 0, "🙂中"),
            (2, 0, "é"),
            (1, 0, "汉字"),
            (0, 3, "x"),
            (2, 1, "a"),
            (1, 2, "短"),
        ] {
            let at = 2 + engine.doc().content().children()[..index]
                .iter()
                .map(Node::node_size)
                .sum::<usize>();
            assert!(engine.set_text_selection(at, at + remove));
            assert!(engine.insert_text(text));
            let cache = engine.cached_markdown.as_ref().unwrap();
            let selected = cache
                .verified
                .as_ref()
                .unwrap()
                .for_block(index, &cache.text)
                .unwrap();
            let splice = engine.splice(engine.doc(), true);
            assert!(
                selected
                    .validate_edit(&engine.markdown, engine.doc(), &cache.text, &splice)
                    .is_some()
            );
            check_full_roundtrip(&mut engine);
        }
        assert_eq!(
            engine.markdown(),
            "## Fxirst\n\n编短辑 **bold** text\n\nLaast paragraph\n".replace('\n', eol)
        );
    }
}

#[test]
fn ime_commit_reuses_only_the_verified_source_and_keeps_undo() {
    let mut engine = ProseEngine::from_markdown("First\n\n中文\n");
    engine.set_text_selection(9, 9);
    check_full_roundtrip(&mut engine);
    engine.set_preedit("p");
    engine.set_preedit("pin");
    assert_eq!(engine.snapshot_markdown(), "First\n\n中文\n");
    assert!(engine.commit_preedit("拼"));
    let cache = engine.cached_markdown.as_ref().unwrap();
    assert_ne!(cache.revision, engine.revision());
    assert!(cache.verified.is_some());
    assert_eq!(engine.markdown(), "First\n\n中拼文\n");
    assert!(engine.undo());
    assert_eq!(engine.markdown(), "First\n\n中文\n");
    assert!(engine.redo());
    assert_eq!(engine.markdown(), "First\n\n中拼文\n");
}

#[test]
fn contextual_markdown_and_structural_edits_fall_back_to_full_validation() {
    for src in [
        "[label]: https://example.org\n\nA [label].\n",
        "Heading\n=======\n\nAfter",
        "Alpha\nBeta\n\nThird",
        "- one\n- two\n\nAfter",
        "Alpha\n# Heading",
        "~~~\ncode\n~~~\n",
    ] {
        let mut engine = ProseEngine::from_markdown(src);
        engine.set_text_selection(2, 2);
        check_full_roundtrip(&mut engine);
        assert!(
            engine.cached_markdown.as_ref().unwrap().verified.is_none(),
            "{src}"
        );
        assert!(engine.insert_text("x"));
        check_full_roundtrip(&mut engine);
    }
    let mut engine = ProseEngine::from_markdown("Alpha\n\nBeta\n\nGamma");
    engine.set_text_selection(2, 2);
    check_full_roundtrip(&mut engine);
    assert!(engine.handle_key("Enter"));
    let old = engine.cached_markdown.as_ref().unwrap();
    assert!(
        old.verified
            .as_ref()
            .unwrap()
            .validate_edit(
                &engine.markdown,
                engine.doc(),
                &old.text,
                &engine.splice(engine.doc(), true)
            )
            .is_none()
    );
    check_full_roundtrip(&mut engine);
}

#[test]
fn format_changes_and_edits_in_a_different_block_do_not_reuse_stale_context() {
    for replacement in [
        "# Heading",
        "> Quote",
        "- item",
        "1. item",
        "~~~",
        "$$",
        "---",
        "<pre>",
        "[label]: https://example.org",
        "word\\",
        "word  ",
        "A\n===",
    ] {
        let mut engine = ProseEngine::from_markdown("Alpha\n\nBeta\n\nGamma\n");
        engine.set_text_selection(1, 6);
        check_full_roundtrip(&mut engine);
        let cache = engine.cached_markdown.as_ref().unwrap();
        let verified = cache.verified.as_ref().unwrap();
        let candidate = format!("{replacement}\n\nBeta\n\nGamma\n");
        assert!(
            verified
                .validate_edit(&engine.markdown, engine.doc(), &cache.text, &candidate)
                .is_none()
        );
        assert!(engine.insert_text(replacement));
        check_full_roundtrip(&mut engine);
    }
    let mut engine = ProseEngine::from_markdown("Alpha\n\nBeta\n\nGamma");
    engine.set_text_selection(2, 2);
    check_full_roundtrip(&mut engine);
    let next = engine.doc().child(0).node_size() + 1;
    engine.set_text_selection(next, next);
    assert!(engine.insert_text("new"));
    let cache = engine.cached_markdown.as_ref().unwrap();
    let candidate = engine.splice(engine.doc(), true);
    assert!(
        cache
            .verified
            .as_ref()
            .unwrap()
            .validate_edit(&engine.markdown, engine.doc(), &cache.text, &candidate)
            .is_none()
    );
    check_full_roundtrip(&mut engine);
}

#[test]
fn visual_search_scope_preserves_full_block_context_and_utf16_positions() {
    let mut engine = ProseEngine::from_markdown("before\n\n- foo\n- 🙂fo**o**x\n\nafter foo");
    let opts = crate::search::SearchOptions::default();
    let matches = engine.find_visual_matches(&opts, false, "foo").unwrap();
    assert_eq!(matches.len(), 3);
    let target = matches[1].clone();
    assert!(engine.set_text_selection(target.start, target.end));
    assert_eq!(engine.selected_text(), "foo");
    assert_eq!(
        engine.find_visual_matches(&opts, true, "foo").unwrap(),
        matches[1..2]
    );
    let regex = crate::search::SearchOptions {
        regex: true,
        ..Default::default()
    };
    assert!(
        engine
            .find_visual_matches(&regex, true, "^foo$")
            .unwrap()
            .is_empty()
    );
    let re = crate::search::compile_pattern("(f)(oo)", regex).unwrap();
    let replacements = engine
        .expand_visual_matches(&re, &matches[1..2], "$2$1")
        .unwrap();
    assert_eq!(replacements, ["oof"]);
}

#[test]
fn markdown_roundtrip_preserves_tables_tasks_code_and_headings() {
    let src = "# MarkType\n\n**bold** and `code`\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n- [x] done\n- [ ] todo\n\n```rust\nlet x = 1;\n```\n";
    let mut engine = ProseEngine::from_markdown(src);
    assert_eq!(engine.headings().len(), 1);
    assert_eq!(engine.headings()[0].2, "MarkType");
    let md = engine.to_markdown();
    assert!(md.contains("# MarkType"));
    assert!(md.contains("**bold**"));
    assert!(md.contains("| A | B |"));
    assert!(md.contains("let x = 1;"));
}

#[test]
fn input_rules_convert_heading_and_bold_and_undo() {
    let mut engine = ProseEngine::from_markdown("");
    assert!(engine.insert_text("#"));
    assert!(engine.insert_text(" "));
    assert_eq!(engine.active_heading_level(), Some(1));
    assert!(engine.insert_text("Hello"));
    assert!(engine.to_markdown().starts_with("# Hello"));
    assert!(engine.undo());
}

#[test]
fn visual_sort_stable_and_undoable() {
    let md = "| A | B |\n| --- | --- |\n| **x** | 10 |\n| y | 2 |\n| z | 2 |\n";
    let mut e = ProseEngine::from_markdown(md);
    assert!(e.select_text_match("10", 0));
    assert!(e.sort_table_column(false));
    let sorted = e.to_markdown();
    assert!(
        sorted.find("y").unwrap() < sorted.find("z").unwrap()
            && sorted.find("z").unwrap() < sorted.find("**x**").unwrap(),
        "{sorted}"
    );
    assert!(e.in_table());
    assert!(e.undo());
    assert_eq!(e.to_markdown(), md);
}

#[test]
fn table_cell_tab_and_row_commands_work_in_prosemirror() {
    let mut engine = ProseEngine::from_markdown("| H1 | H2 |\n| --- | --- |\n| C1 | C2 |\n");
    let first_cell_pos = 4;
    engine.set_text_selection(first_cell_pos, first_cell_pos);
    assert!(engine.in_table());
    assert!(engine.handle_key("Tab"));
    assert!(engine.run_command("addRowAfter", Value::Null));
    let md = engine.to_markdown();
    assert!(md.contains("| H1 | H2 |"));
    assert!(md.contains("| C1 | C2 |"));
}

#[test]
fn smart_wrap_and_url_paste_work() {
    let mut engine = ProseEngine::from_markdown("hello world");
    engine.set_text_selection(1, 6);
    assert_eq!(engine.selected_text(), "hello");
    assert!(engine.insert_text("*"));
    assert!(engine.is_mark_active("italic"));
    assert!(engine.paste_text("https://marktype.dev"));
    assert!(engine.is_mark_active("link"));
    assert!(engine.to_markdown().contains("https://marktype.dev"));
}

#[test]
fn backspace_and_delete_remove_graphemes_inside_textblocks_and_join_blocks() {
    let mut engine = ProseEngine::from_markdown("你好👩‍💻ab");
    // Put caret at end of paragraph
    let end = engine.doc().child(0).content().size() + 1;
    engine.set_text_selection(end, end);
    assert!(engine.delete_backward());
    assert_eq!(engine.doc().text_content(), "你好👩‍💻a");
    assert!(engine.delete_backward());
    assert_eq!(engine.doc().text_content(), "你好👩‍💻");
    // Deletes the entire multi-codepoint emoji grapheme in one press!
    assert!(engine.delete_backward());
    assert_eq!(engine.doc().text_content(), "你好");
    // Move to start and forward-delete one Chinese character
    engine.set_text_selection(1, 1);
    assert!(engine.delete_forward());
    assert_eq!(engine.doc().text_content(), "好");
}

#[test]
fn right_arrow_at_end_exits_inline_code_mark() {
    let mut engine = ProseEngine::from_markdown("`code`");
    let end = engine.doc().child(0).content().size() + 1;
    engine.set_text_selection(end, end);
    assert!(engine.is_mark_active("code"));
    assert!(engine.move_horizontal(true, false));
    assert!(!engine.is_mark_active("code"));
    assert!(engine.insert_text(" plain"));
    assert!(engine.to_markdown().contains("`code` plain"));
}

#[test]
fn move_top_block_to_reorders_blocks_and_undoes_cleanly() {
    let mut engine = ProseEngine::from_markdown("111\n\n222\n\n333\n");
    assert_eq!(engine.top_block_preview(0), "111");
    assert!(engine.move_top_block_to(0, 2));
    assert_eq!(engine.doc().child(0).text_content(), "222");
    assert_eq!(engine.doc().child(1).text_content(), "111");
    assert_eq!(engine.doc().child(2).text_content(), "333");
    assert!(engine.undo());
    assert_eq!(engine.doc().child(0).text_content(), "111");
}

#[test]
fn copy_and_paste_preserve_full_markdown_formatting_and_crlf() {
    let src = "# 主标题\r\n\r\n包含**加粗**、*斜体*、`行内代码` 与 [链接](https://marktype.dev)。\r\n\r\n- [x] 已完成\r\n- [ ] 待办\r\n\r\n| 列A | 列B |\r\n| --- | --- |\r\n| 一 | 二 |\r\n\r\n```rust\r\nlet x = 1;\r\n```\r\n";
    let mut src_doc = ProseEngine::from_markdown(src);
    src_doc.select_all();
    let copied = src_doc.selected_markdown();
    assert!(copied.contains("# 主标题"), "copied={copied:?}");
    assert!(copied.contains("**加粗**"), "copied={copied:?}");
    assert!(copied.contains("| 列A | 列B |"), "copied={copied:?}");
    assert!(copied.contains("```rust"), "copied={copied:?}");

    // Paste into a brand-new empty document
    let mut dst = ProseEngine::from_markdown("");
    assert!(dst.paste_text(&copied));
    let out = dst.to_markdown();
    assert!(out.contains("# 主标题"), "out={out:?}");
    assert!(out.contains("**加粗**"), "out={out:?}");
    assert!(out.contains("`行内代码`"), "out={out:?}");
    assert!(out.contains("[链接](https://marktype.dev)"), "out={out:?}");
    assert!(out.contains("- [x] 已完成"), "out={out:?}");
    assert!(out.contains("| 列A | 列B |"), "out={out:?}");
    assert!(out.contains("```rust"), "out={out:?}");

    // Also test pasting raw Windows CRLF Markdown directly into an empty document
    let mut dst_crlf = ProseEngine::from_markdown("");
    assert!(dst_crlf.paste_text(src));
    assert_eq!(dst_crlf.headings().len(), 1);
    assert!(dst_crlf.to_markdown().contains("**加粗**"));

    // Partial inline selection copy -> paste into another paragraph preserves marks
    let mut partial = ProseEngine::from_markdown("前缀 **重要** 后缀");
    partial.set_text_selection(4, 6); // "重要"
    let inline_copied = partial.selected_markdown();
    assert_eq!(inline_copied, "**重要**");
    let mut target = ProseEngine::from_markdown("你好");
    let end = target.doc().child(0).content().size() + 1;
    target.set_text_selection(end, end);
    assert!(target.insert_text(" "));
    assert!(target.paste_text(&inline_copied));
    let merged = target.to_markdown();
    assert!(merged.contains("你好 **重要**"), "merged={merged:?}");
}

#[test]
fn move_drag_unit_handles_lists_cross_lists_and_splits() {
    // Units: 0="Intro", 1="- A", 2="- B", 3="- C", 4="- [x] T1", 5="- [ ] T2"
    let src = "Intro\n\n- A\n- B\n- C\n\n- [x] T1\n- [ ] T2\n";
    let mut engine = ProseEngine::from_markdown(src);
    assert_eq!(engine.drag_unit_count(), 6);
    assert_eq!(engine.drag_unit_preview(1), "A");
    assert_eq!(engine.drag_unit_preview(4), "T1");

    // Scenario 2: Reorder individual bullet item `- C` (unit 3) before `- A` (unit 1)
    assert!(engine.move_drag_unit_to(3, 1));
    assert_eq!(engine.drag_unit_preview(1), "C");
    assert_eq!(engine.drag_unit_preview(2), "A");
    assert_eq!(engine.drag_unit_preview(3), "B");
    assert!(engine.undo());
    assert_eq!(engine.drag_unit_preview(1), "A");

    // Scenario 3: Drag bullet `- B` (unit 2) directly between task items T1 (4) and T2 (5)
    // -> adapts seamlessly into an unchecked taskItem inside the taskList!
    assert!(engine.move_drag_unit_to(2, 5));
    let md_cross = engine.to_markdown();
    assert!(
        md_cross.contains("- [x] T1\n- [ ] B\n- [ ] T2"),
        "cross-list adapt failed: {md_cross:?}"
    );
    assert!(engine.undo());

    // Scenario 4: Drag bullet `- B` (unit 2) out to very top (before "Intro", unit 0)
    assert!(engine.move_drag_unit_to(2, 0));
    let md_out = engine.to_markdown();
    assert!(md_out.starts_with("- B\n\nIntro"), "md_out={md_out:?}");
    assert!(engine.undo());

    // Scenario 5: Drag paragraph "Intro" (unit 0) between `- A` (1) and `- B` (2) -> splits list!
    assert!(engine.move_drag_unit_to(0, 2));
    let md_split = engine.to_markdown();
    assert!(
        md_split.contains("- A\n\nIntro\n\n- B"),
        "split failed: {md_split:?}"
    );
    assert!(engine.undo());
    assert!(engine.to_markdown().starts_with("Intro"));
}

#[test]
fn drag_and_heading_jump_place_caret_at_target_end() {
    // 1. Heading TOC jump lands at the end of the heading text (`标题|`)
    let mut engine = ProseEngine::from_markdown("# 主标题\n\n正文段落\n\n## 二级标题\n\n尾部\n");
    let headings = engine.headings();
    assert_eq!(headings.len(), 2);
    let h2_pos = headings[1].0;
    let h2_end = engine.textblock_end(h2_pos);
    assert!(h2_end > h2_pos);
    engine.set_text_selection(h2_end, h2_end);
    assert!(engine.insert_text("（续）"));
    assert!(
        engine.to_markdown().contains("## 二级标题（续）"),
        "heading jump should append at end: {:?}",
        engine.to_markdown()
    );

    // 2. Dragging a paragraph lands caret at the end of the moved paragraph
    let mut drag_doc = ProseEngine::from_markdown("第一段\n\n第二段\n\n- 列表甲\n- 列表乙\n");
    assert!(drag_doc.move_drag_unit_to(0, 2));
    assert!(drag_doc.insert_text("！"));
    assert!(
        drag_doc.to_markdown().contains("第二段\n\n第一段！"),
        "dragged paragraph caret should land at end: {:?}",
        drag_doc.to_markdown()
    );

    // 3. Dragging a list item lands caret at the end of the moved list item
    assert!(drag_doc.move_drag_unit_to(3, 2));
    assert!(drag_doc.insert_text("✓"));
    assert!(
        drag_doc.to_markdown().contains("- 列表乙✓\n- 列表甲"),
        "dragged list item caret should land at end: {:?}",
        drag_doc.to_markdown()
    );
}

#[test]
fn insert_image_creates_standalone_block_and_undoes_cleanly() {
    // 1. Inserting into an empty document places the image block + writable paragraph below
    let mut empty = ProseEngine::from_markdown("");
    assert!(empty.insert_image("./assets/demo.png", "封面图"));
    assert!(empty.insert_text("图片说明"));
    let md = empty.to_markdown();
    assert!(
        md.contains("![封面图](./assets/demo.png)") && md.contains("图片说明"),
        "md={md:?}"
    );

    // 2. Inserting from a non-empty paragraph creates a standalone image block below & undoes in one step
    let mut doc = ProseEngine::from_markdown("第一段文字\n");
    let end = doc.textblock_end(1);
    doc.set_text_selection(end, end);
    assert!(doc.insert_image("https://img.example.com/a.webp", "架构图"));
    let after = doc.to_markdown();
    assert!(
        after.contains("第一段文字") && after.contains("![架构图](https://img.example.com/a.webp)"),
        "after={after:?}"
    );
    assert!(doc.undo());
    assert_eq!(doc.to_markdown().trim(), "第一段文字");

    // 3. Two-step protective deletion: caret below image detects adjacent image block
    //    (1st Backspace selects it in Writer; 2nd Backspace deletes it via delete_block_at)
    assert!(doc.insert_image("./assets/pic.png", "示例"));
    assert!(doc.to_markdown().contains("![示例](./assets/pic.png)"));
    let img_block = doc.adjacent_image_block(false);
    assert!(
        img_block.is_some(),
        "caret below image should detect image block"
    );
    assert!(doc.delete_block_at(img_block.unwrap()));
    assert!(
        !doc.to_markdown().contains("pic.png"),
        "deleting selected image block should remove it: {:?}",
        doc.to_markdown()
    );
    assert!(doc.undo());
    assert!(doc.to_markdown().contains("![示例](./assets/pic.png)"));

    // 4. Caret at end of paragraph above image detects adjacent image block for Delete too
    let p1_end = doc.textblock_end(1);
    doc.set_text_selection(p1_end, p1_end);
    let next_img = doc.adjacent_image_block(true);
    assert!(
        next_img.is_some(),
        "caret above image should detect image block"
    );
    assert!(doc.delete_forward());
    assert!(
        !doc.to_markdown().contains("pic.png"),
        "delete before image should delete it: {:?}",
        doc.to_markdown()
    );

    // 5. Select All (Ctrl+A) + Copy (Ctrl+C) + Paste (Ctrl+V) preserves images cleanly
    let mut img_doc = ProseEngine::from_markdown("# 封面\n");
    assert!(img_doc.insert_image("C:/Users/demo/images/test.png", "示例图"));
    assert!(img_doc.select_all());
    let copied = img_doc.selected_markdown();
    assert!(
        copied.contains("![示例图](C:/Users/demo/images/test.png)"),
        "Ctrl+A copy must include image markdown: {copied:?}"
    );
    // Paste into an empty document
    let mut target_empty = ProseEngine::from_markdown("");
    assert!(target_empty.paste_text(&copied));
    assert!(
        target_empty
            .to_markdown()
            .contains("![示例图](C:/Users/demo/images/test.png)"),
        "paste into empty doc lost image: {:?}",
        target_empty.to_markdown()
    );
    // Paste over an AllSelection in a non-empty document
    let mut target_all = ProseEngine::from_markdown("旧内容\n");
    assert!(target_all.select_all());
    assert!(target_all.paste_text(&copied));
    assert!(
        target_all
            .to_markdown()
            .contains("![示例图](C:/Users/demo/images/test.png)"),
        "paste over Ctrl+A lost image: {:?}",
        target_all.to_markdown()
    );
    // Copy & paste a document containing ONLY an image
    let mut solo = ProseEngine::from_markdown("");
    assert!(solo.insert_image("./assets/only.png", ""));
    assert!(solo.select_all());
    let solo_md = solo.selected_markdown();
    assert!(
        solo_md.contains("![](./assets/only.png)"),
        "solo image Ctrl+A copy failed: {solo_md:?}"
    );
    let mut solo_dest = ProseEngine::from_markdown("段落文字\n");
    let end = solo_dest.textblock_end(1);
    solo_dest.set_text_selection(end, end);
    assert!(solo_dest.paste_text(&solo_md));
    assert!(
        solo_dest.to_markdown().contains("![](./assets/only.png)"),
        "pasting solo image markdown into text doc failed: {:?}",
        solo_dest.to_markdown()
    );

    // 6. Image alignment & width round-trip cleanly through GFM HTML and revert to pure Markdown
    let mut aligned = ProseEngine::from_markdown("");
    assert!(aligned.insert_image("./assets/fig.png", "结构图"));
    assert!(aligned.set_image_align(1, Some("center")));
    assert!(aligned.set_image_width(1, Some(480)));
    let md_html = aligned.to_markdown();
    assert!(
        md_html.contains(
            "<p align=\"center\"><img src=\"./assets/fig.png\" alt=\"结构图\" width=\"480\" /></p>"
        ),
        "aligned/resized image markdown={md_html:?}"
    );
    let reparsed = ProseEngine::from_markdown(&md_html);
    let img_node = reparsed.doc().child(0).child(0);
    assert_eq!(img_node.ty().name(), "image");
    assert_eq!(
        img_node.attrs().get("align").and_then(Value::as_str),
        Some("center")
    );
    assert_eq!(
        img_node.attrs().get("width").and_then(Value::as_u64),
        Some(480)
    );
    // Resetting back to default left + auto width returns to pure Markdown `![...](...)`
    assert!(aligned.set_image_align(1, None));
    assert!(aligned.set_image_width(1, None));
    assert!(
        aligned
            .to_markdown()
            .contains("![结构图](./assets/fig.png)"),
        "default align/width should stay pure markdown: {:?}",
        aligned.to_markdown()
    );
}

#[test]
fn visual_search_ignores_hidden_urls_matches_unescaped_text_and_undoes_once() {
    let md = "访问 [官网链接](https://secret-url.example) 并查看 a\\_b 和 **本地**优先。\n";
    let mut eng = ProseEngine::from_markdown(md);
    let opts = crate::search::SearchOptions::default();

    // Hidden link URL is NOT matched in visual mode.
    assert!(
        eng.find_visual_matches(&opts, false, "secret-url")
            .unwrap()
            .is_empty()
    );
    // Escaped underscore `a\_b` IS matched as visible `a_b`.
    let u_matches = eng.find_visual_matches(&opts, false, "a_b").unwrap();
    assert_eq!(u_matches.len(), 1);
    // Cross-mark bold text `**本地**优先` IS matched as visible `本地优先`.
    let bold_matches = eng.find_visual_matches(&opts, false, "本地优先").unwrap();
    assert_eq!(bold_matches.len(), 1);

    // Visual replace commits in ONE undoable step and preserves link URL untouched.
    assert!(eng.replace_visual_matches(&bold_matches, "原生极速"));
    let after = eng.to_markdown();
    assert!(after.contains("https://secret-url.example"));
    assert!(after.contains("原生极速"));
    assert!(eng.undo());
    assert!(eng.to_markdown().contains("本地"));
}

#[test]
fn visual_regex_uses_the_original_context_for_single_and_batch_replacement() {
    let mut eng = ProseEngine::from_markdown("foo oo");
    let opts = crate::search::SearchOptions {
        regex: true,
        ..Default::default()
    };
    let pattern = r"(\boo)|(o+)";
    let re = crate::search::compile_pattern(pattern, opts.clone()).unwrap();
    let ranges = eng.find_visual_matches(&opts, false, pattern).unwrap();
    let expand =
        |ranges: &[std::ops::Range<usize>]| eng.expand_visual_matches(&re, ranges, "$1-$2");
    assert_eq!(expand(&ranges[..1]).unwrap(), ["-oo"]);
    assert_eq!(expand(&ranges[1..]).unwrap(), ["oo-"]);
    assert_eq!(expand(&[2..4, 5..6]), None);
    let replacements = expand(&ranges).unwrap();
    assert!(eng.replace_visual_matches_expanded(&ranges, &replacements));
    assert_eq!(eng.doc().text_content(), "f-oo oo-");
    assert!(eng.undo());
    assert_eq!(eng.doc().text_content(), "foo oo");
    assert!(eng.redo());
    assert_eq!(eng.doc().text_content(), "f-oo oo-");
}

#[test]
fn visual_matches_stop_at_images_and_share_one_undo_step() {
    let md = "🙂**前**缀![示意](foo.jpg)后";
    let mut eng = ProseEngine::from_markdown(md);
    let opts = crate::search::SearchOptions {
        regex: true,
        ..Default::default()
    };
    assert!(
        eng.find_visual_matches(&opts, false, "缀后")
            .unwrap()
            .is_empty()
    );
    let ranges = eng.find_visual_matches(&opts, false, "前缀|后").unwrap();
    assert_eq!(ranges, [3..5, 6..7]);
    assert!(eng.select_text_match("后", 0));
    assert_eq!(eng.selection().from()..eng.selection().to(), 6..7);
    let scoped = eng
        .find_visual_matches_in_scope(&opts, true, "前缀|后", Some(6..7))
        .unwrap();
    assert_eq!(scoped, ranges[1..]);
    let before = eng.revision();
    assert!(!eng.replace_visual_matches_expanded(&ranges, &["only one".into()]));
    assert!(!eng.replace_visual_matches(&[3..5, 4..7], "bad"));
    assert!(eng.replace_visual_matches_expanded(&ranges, &["新的🙂".into(), String::new()]));
    assert_eq!(eng.revision(), before + 1);
    assert_eq!(eng.doc().text_content(), "🙂新的🙂");
    let after = eng.to_markdown();
    assert!(after.contains("![示意](foo.jpg)"));
    assert!(eng.undo());
    assert_eq!(eng.to_markdown().trim(), md);
    assert!(eng.redo());
    assert_eq!(eng.to_markdown(), after);
}

#[test]
fn backspace_and_caret_step_cleanly_in_paragraph_with_hard_break_and_inline_image() {
    let mut eng = ProseEngine::from_markdown("Line 1\\\nLine 2");
    let end = eng.doc().child(0).content().size() + 1;
    eng.set_text_selection(end, end);
    // Backspace at the end must delete only '2', never the entire paragraph!
    assert!(eng.delete_backward());
    assert_eq!(eng.doc().text_content(), "Line 1\nLine ");
    assert_eq!(eng.doc().child(0).child_count(), 3);

    let before_hb = 1 + "Line 1".len();
    eng.set_text_selection(before_hb, before_hb);
    assert!(eng.move_horizontal(true, false));
    assert_eq!(eng.selection().head(), before_hb + 1);
    assert!(eng.move_horizontal(false, false));
    assert_eq!(eng.selection().head(), before_hb);

    let mut with_img = ProseEngine::from_markdown("See ![a](x.png) [[NoteOne]] and[^fn1]!");
    let end_img = with_img.doc().child(0).content().size() + 1;
    with_img.set_text_selection(end_img, end_img);
    assert!(with_img.delete_backward());
    assert!(with_img.doc().text_content().contains("NoteOne"));
    let wiki_pos = 1 + "See ".len() + 1 + " [[No".len();
    assert_eq!(with_img.wikilink_at(wiki_pos).as_deref(), Some("NoteOne"));
    let fn_pos = 1 + "See ".len() + 1 + " [[NoteOne]] and[^f".len();
    assert_eq!(with_img.footnote_at(fn_pos).as_deref(), Some("fn1"));

    // Non-ASCII inline HTML comment inside styled span parses safely with textStyle active.
    let styled = ProseEngine::from_markdown("<span style=\"color:red\">前 <!--注--> 后</span>");
    assert!(styled.doc().text_content().contains("前"));
    assert!(styled.doc().text_content().contains("后"));
}

#[test]
fn ime_inline_objects_breaks_and_surrogates_keep_document_positions() {
    use crate::mv_core::document::native_text_range;

    let md = "甲![图](a.png)乙🙂\\\n尾![末](b.png)";
    let mut engine = ProseEngine::from_markdown(md);
    let (start, end, text) = engine.active_textblock_snapshot().unwrap();
    assert_eq!(text, "甲\u{fffc}乙🙂\n尾\u{fffc}");
    assert_eq!(end - start, 8);
    assert_eq!(engine.active_textblock_range(), Some(start..end));
    for (request, units, expected) in [
        (1..2, 1..2, "\u{fffc}"),
        (2..3, 2..3, "乙"),
        (3..4, 3..5, "🙂"),
        (4..4, 3..3, ""),
        (4..6, 3..6, "🙂\n"),
        (6..7, 6..7, "尾"),
        (7..usize::MAX, 7..8, "\u{fffc}"),
        (usize::MAX..usize::MAX, 8..8, ""),
    ] {
        let (bytes, actual) = native_text_range(&text, request.clone());
        assert_eq!(actual, units);
        assert_eq!(&text[bytes], expected);
        assert_eq!(
            engine.ime_document_range(request),
            Some(start + units.start..start + units.end)
        );
    }
    let replace = engine.ime_document_range(2..3).unwrap();
    engine.set_text_selection(replace.start, replace.end);
    engine.set_preedit("ni");
    let marked = engine.preedit().unwrap();
    assert_eq!(marked.from..marked.to, start + 2..start + 4);
    assert_eq!(engine.selection().head(), start + 4);
    assert_eq!(
        engine.active_textblock_snapshot().unwrap().2,
        "甲\u{fffc}ni🙂\n尾\u{fffc}"
    );
    assert!(engine.commit_preedit("你"));
    assert_eq!(engine.doc().text_content(), "甲你🙂\n尾");
    assert!(engine.to_markdown().contains("甲![图](a.png)你🙂"));
    assert!(engine.undo());
    assert_eq!(engine.to_markdown().trim(), md);

    engine.set_text_selection(end, end);
    engine.set_preedit("hao");
    assert_eq!(engine.preedit().unwrap().from, end);
    assert!(engine.commit_preedit("好"));
    assert!(engine.to_markdown().trim_end().ends_with("![末](b.png)好"));
    assert_eq!(engine.selection().head(), end + 1);
}

#[test]
fn ime_commit_adds_one_step_and_cancelling_preserves_redo() {
    let mut eng = ProseEngine::from_markdown("foo");
    assert!(eng.insert_text("A"));
    assert!(eng.select_all());
    eng.set_preedit("p");
    eng.set_preedit("pin");
    assert!(eng.commit_preedit("拼"));
    assert_eq!(eng.doc().text_content(), "拼");
    assert!(eng.undo());
    assert_eq!(eng.doc().text_content(), "Afoo");
    assert!(eng.undo());
    assert_eq!(eng.doc().text_content(), "foo");
    assert!(eng.select_all());
    eng.set_preedit("ni");
    eng.cancel_preedit();
    assert!(eng.redo());
    assert_eq!(eng.doc().text_content(), "Afoo");
    assert!(eng.redo());
    assert_eq!(eng.doc().text_content(), "拼");
}

#[test]
fn visual_replace_does_not_apply_preedit_offsets_to_the_original_document() {
    let mut engine = ProseEngine::from_markdown("abcdef\n");
    engine.set_text_selection(1, 1);
    engine.set_preedit("x");
    let ranges = engine
        .find_visual_matches(&Default::default(), false, "b")
        .unwrap();
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0], 3..4);
    assert!(!engine.replace_visual_matches(&ranges, "B"));
    assert!(engine.preedit().is_some());
    engine.cancel_preedit();
    assert_eq!(engine.markdown(), "abcdef\n");
    let ranges = engine
        .find_visual_matches(&Default::default(), false, "b")
        .unwrap();
    assert!(engine.replace_visual_matches(&ranges, "B"));
    assert_eq!(engine.markdown(), "aBcdef\n");
}

#[test]
fn preedit_cancel_restores_selection_paste_cancels_preedit_and_snapshots_exclude_preedit() {
    let mut eng = ProseEngine::from_markdown("hello world");
    eng.set_text_selection(1, 6); // "hello"
    eng.set_preedit("ni");
    assert_eq!(eng.snapshot_markdown().trim(), "hello world");
    eng.set_preedit("nihao");
    assert_eq!(eng.snapshot_markdown().trim(), "hello world");
    eng.cancel_preedit();
    assert_eq!(eng.doc().text_content(), "hello world");
    assert_eq!(eng.selection().from(), 1);
    assert_eq!(eng.selection().to(), 6);

    eng.set_preedit("ni");
    assert!(eng.commit_preedit("你好"));
    assert_eq!(eng.doc().text_content(), "你好 world");
    assert!(eng.undo());
    assert_eq!(eng.doc().text_content(), "hello world");

    let end = eng.doc().child(0).content().size() + 1;
    eng.set_text_selection(end, end);
    eng.set_preedit("pinyin");
    assert_eq!(eng.snapshot_markdown().trim(), "hello world");
    assert!(eng.paste_text("!"));
    assert_eq!(eng.doc().text_content(), "hello world!");
    assert!(!eng.to_markdown().contains("pinyin"));

    // Single-paragraph AllSelection + preedit cancel / commit / undo must not corrupt blocks.
    let mut all_eng = ProseEngine::from_markdown("hello world");
    assert!(all_eng.select_all());
    all_eng.set_preedit("ni");
    assert_eq!(all_eng.snapshot_markdown().trim(), "hello world");
    all_eng.cancel_preedit();
    assert_eq!(all_eng.doc().child_count(), 1);
    assert_eq!(all_eng.doc().text_content(), "hello world");
    all_eng.set_preedit("ni");
    assert!(all_eng.commit_preedit("你好"));
    assert_eq!(all_eng.doc().text_content(), "你好");
    assert!(all_eng.undo());
    assert_eq!(all_eng.doc().text_content(), "hello world");

    // Commands during active preedit cancel preedit and do not freeze write_markdown().
    let mut cmd_eng = ProseEngine::from_markdown("abc");
    cmd_eng.set_text_selection(4, 4);
    cmd_eng.set_preedit("xyz");
    assert!(cmd_eng.insert_image("./a.png", "a"));
    assert!(cmd_eng.to_markdown().contains("![a](./a.png)"));
    assert!(!cmd_eng.to_markdown().contains("xyz"));
}

#[test]
fn table_cross_cell_drag_keeps_multi_cell_selection_and_copies_all_cells() {
    let mut eng = ProseEngine::from_markdown(
        "Before\n\n| A | B |\n| --- | --- |\n| C | D |\n| E | F |\n\nAfter\n",
    );
    // Find exact text positions for cells A, C, D, E, F and outside paragraphs.
    let doc = eng.doc().clone();
    let mut positions = std::collections::HashMap::new();
    let mut walk = |node: &Node, offset: usize| {
        if node.is_text()
            && let Some(t) = node.text()
        {
            positions.insert(t.to_owned(), offset);
        }
    };
    fn visit(node: &Node, base: usize, f: &mut impl FnMut(&Node, usize)) {
        let mut pos = base;
        for i in 0..node.child_count() {
            let child = node.child(i);
            f(child, pos);
            if !child.is_leaf() {
                visit(child, pos + 1, f);
            }
            pos += child.node_size();
        }
    }
    visit(&doc, 0, &mut walk);

    let pos_before = positions["Before"];
    let pos_a = positions["A"];
    let pos_c = positions["C"];
    let pos_d = positions["D"];
    let pos_e = positions["E"];
    let pos_f = positions["F"];

    // `table_pos_at` returns None outside the table and Some(table_pos) inside.
    assert_eq!(eng.table_pos_at(pos_before), None);
    let table_pos = eng.table_pos_at(pos_a).expect("A must be inside table");
    assert_eq!(eng.table_pos_at(pos_f), Some(table_pos));

    // Dragging from middle of cell A ("A") into cell C ("C") keeps character-level
    // TextSelection (NOT whole-cell block selection), preserving A through C.
    assert!(eng.set_text_selection(pos_a, pos_c + 1));
    assert!(
        eng.selection().as_custom::<CellSelection>().is_none(),
        "cross-cell drag must remain character-level TextSelection, not block CellSelection"
    );
    assert_eq!(eng.selection().from(), pos_a);
    assert_eq!(eng.selection().to(), pos_c + 1);
    assert_eq!(eng.selected_text(), "A\tB\nC");
    assert_eq!(eng.selected_markdown(), "A\tB\nC");

    // Subsequent drag move using `selection_anchor_pos()` extends down to E without dropping A!
    let anchor = eng.selection_anchor_pos();
    assert_eq!(anchor, pos_a);
    assert!(eng.set_text_selection(anchor, pos_e + 1));
    assert!(eng.selection().as_custom::<CellSelection>().is_none());
    assert_eq!(eng.selected_text(), "A\tB\nC\tD\nE");

    // Deleting a cross-cell text selection clears only the selected text and keeps the table intact.
    assert!(eng.set_text_selection(pos_c, pos_d + 1));
    assert_eq!(eng.selected_text(), "C\tD");
    assert!(eng.delete_selection());
    assert!(eng.to_markdown().contains("| A | B |"));
    assert!(eng.to_markdown().contains("| E | F |"));

    // Dragging back into a single cell selects just that cell's characters.
    let _ = pos_d;
    assert!(eng.set_text_selection(pos_a, pos_a + 1));
    assert!(eng.selection().as_custom::<CellSelection>().is_none());
    assert_eq!(eng.selected_text(), "A");
}

#[test]
fn backspace_at_heading_start_deletes_preceding_horizontal_rule_without_stripping_heading() {
    let mut eng = ProseEngine::from_markdown("Above\n\n---\n\n# 121\n");
    // Find the start of heading "121"
    let doc = eng.doc().clone();
    let mut heading_start = None;
    let mut pos = 0usize;
    for i in 0..doc.child_count() {
        let child = doc.child(i);
        if child.ty().name() == "heading" {
            heading_start = Some(pos + 1);
            break;
        }
        pos += child.node_size();
    }
    let heading_start = heading_start.expect("heading must exist");
    eng.set_text_selection(heading_start, heading_start);
    assert!(eng.delete_backward());
    let md = eng.to_markdown();
    assert!(
        !md.contains("---"),
        "horizontal rule should be deleted: {md}"
    );
    assert!(
        md.contains("# 121"),
        "heading format must stay intact after deleting horizontal rule: {md}"
    );
    // Single undo restores the horizontal rule cleanly.
    assert!(eng.undo());
    assert!(eng.to_markdown().contains("---"));
}

#[test]
fn horizontal_rule_requires_space_or_enter_and_never_fires_on_bare_dashes() {
    // Bare `---` stays plain text until Space or Enter confirms it.
    let mut eng = ProseEngine::from_markdown("");
    for ch in ["-", "-", "-"] {
        assert!(eng.insert_text(ch));
    }
    assert_eq!(eng.doc().child(0).ty().name(), "paragraph");
    assert_eq!(eng.doc().child(0).text_content(), "---");

    // Pressing Enter converts `---` into a horizontalRule + fresh paragraph below.
    assert!(eng.handle_key("Enter"));
    assert_eq!(eng.doc().child(0).ty().name(), "horizontalRule");
    assert_eq!(eng.doc().child(1).ty().name(), "paragraph");
    assert!(eng.insert_text("Next"));
    assert_eq!(eng.doc().child(1).text_content(), "Next");

    // Typing `--- ` (with trailing space) also converts to horizontalRule.
    let mut eng_space = ProseEngine::from_markdown("");
    for ch in ["-", "-", "-", " "] {
        assert!(eng_space.insert_text(ch));
    }
    assert_eq!(eng_space.doc().child(0).ty().name(), "horizontalRule");

    // `___` and `***` with Enter also convert cleanly.
    let mut eng_stars = ProseEngine::from_markdown("");
    for ch in ["*", "*", "*"] {
        assert!(eng_stars.insert_text(ch));
    }
    assert_eq!(eng_stars.doc().child(0).ty().name(), "paragraph");
    assert!(eng_stars.handle_key("Enter"));
    assert_eq!(eng_stars.doc().child(0).ty().name(), "horizontalRule");
}

#[test]
fn select_all_progressive_selects_block_first_then_whole_doc_including_diagrams() {
    let md = "# 标题\n\n```mermaid\nflowchart TD\n  A --> B\n```\n\n正文段落\n";
    let mut eng = ProseEngine::from_markdown(md);
    // Place caret inside heading (pos 2).
    eng.set_text_selection(2, 2);
    let mermaid_pos = eng.doc().child(0).node_size();
    assert!(!eng.is_block_selected(mermaid_pos));

    // 1st Ctrl+A selects only the current heading block.
    assert!(eng.select_all_progressive());
    assert_eq!(eng.selected_markdown().trim(), "标题");
    assert!(!eng.is_block_selected(mermaid_pos));

    // 2nd Ctrl+A expands to the entire document, covering the Mermaid diagram.
    assert!(eng.select_all_progressive());
    assert!(eng.is_block_selected(mermaid_pos));
    let all_md = eng.selected_markdown();
    assert!(all_md.contains("```mermaid"));
    assert!(all_md.contains("正文段落"));
}

#[test]
fn line_edge_delete_active_block_delete_and_duplicate_undo_cleanly() {
    let mut eng = ProseEngine::from_markdown("Hello world!\n\nSecond paragraph.\n");
    // Place caret after "Hello " (doc pos 1 + 6 = 7).
    eng.set_text_selection(7, 7);
    assert!(eng.delete_to_line_edge(false));
    assert_eq!(eng.doc().child(0).text_content(), "world!");
    assert!(eng.undo());
    assert_eq!(eng.doc().child(0).text_content(), "Hello world!");

    // Delete to line end from pos 6 ("Hello| world!").
    eng.set_text_selection(6, 6);
    assert!(eng.delete_to_line_edge(true));
    assert_eq!(eng.doc().child(0).text_content(), "Hello");
    assert!(eng.undo());
    assert_eq!(eng.doc().child(0).text_content(), "Hello world!");

    // Delete entire active block in one undoable transaction.
    eng.set_text_selection(3, 3);
    assert!(eng.delete_active_block());
    assert_eq!(eng.doc().child_count(), 1);
    assert_eq!(eng.doc().child(0).text_content(), "Second paragraph.");
    assert!(eng.undo());
    assert_eq!(eng.doc().child_count(), 2);

    // Duplicate active block below and undo cleanly.
    eng.set_text_selection(3, 3);
    assert!(eng.duplicate_active_block(false));
    assert_eq!(eng.doc().child_count(), 3);
    assert_eq!(eng.doc().child(0).text_content(), "Hello world!");
    assert_eq!(eng.doc().child(1).text_content(), "Hello world!");
    assert!(eng.undo());
    assert_eq!(eng.doc().child_count(), 2);
}

#[test]
fn live_markdown_typing_converts_all_common_constructs_without_escaping() {
    fn type_chars(s: &str) -> ProseEngine {
        let mut eng = ProseEngine::from_markdown("");
        for ch in s.chars() {
            assert!(eng.insert_text(&ch.to_string()), "failed inserting {ch:?}");
        }
        eng
    }

    // Headings (char-by-char and multi-char IME commits)
    let mut e = type_chars("## 标题");
    assert_eq!(e.doc().child(0).ty().name(), "heading");
    assert!(e.to_markdown().starts_with("## 标题"));

    let mut ime_h = ProseEngine::from_markdown("");
    assert!(ime_h.insert_text("## 标题"));
    assert_eq!(ime_h.doc().child(0).ty().name(), "heading");
    assert!(ime_h.to_markdown().starts_with("## 标题"));

    let mut split_h = ProseEngine::from_markdown("");
    assert!(split_h.insert_text("#"));
    assert!(split_h.insert_text(" 标题"));
    assert_eq!(split_h.doc().child(0).ty().name(), "heading");
    assert!(split_h.to_markdown().starts_with("# 标题"));

    // Bold / Italic / Bold-Italic / Strike / Highlight / Code (including punctuation, CJK & IME)
    for (typed, expected_md) in [
        ("**加粗**", "**加粗**"),
        ("(**括号加粗**)", "(**括号加粗**)"),
        ("中**中**", "中**中**"),
        ("中文__粗体__", "中文**粗体**"),
        ("*斜体*", "*斜体*"),
        ("中文_斜体_", "中文*斜体*"),
        ("***粗斜体***", "***粗斜体***"),
        ("~~删除~~", "~~删除~~"),
        ("(~~删除~~)", "(~~删除~~)"),
        ("==高亮==", "==高亮=="),
        ("(==高亮==)", "(==高亮==)"),
        ("`code`", "`code`"),
    ] {
        let mut eng = type_chars(typed);
        let md = eng.to_markdown();
        assert!(
            md.contains(expected_md),
            "typed={typed:?} expected={expected_md:?} got={md:?}"
        );
        assert!(
            !md.contains('\\'),
            "typed={typed:?} unexpectedly escaped: {md:?}"
        );
    }

    // Multi-char IME commits closing inline marks
    let mut ime_bold = ProseEngine::from_markdown("");
    assert!(ime_bold.insert_text("**"));
    assert!(ime_bold.insert_text("你好**"));
    assert_eq!(ime_bold.to_markdown().trim(), "**你好**");

    let mut ime_italic = ProseEngine::from_markdown("");
    assert!(ime_italic.insert_text("*"));
    assert!(ime_italic.insert_text("你好*"));
    assert_eq!(ime_italic.to_markdown().trim(), "*你好*");

    let mut ime_code = ProseEngine::from_markdown("");
    assert!(ime_code.insert_text("`"));
    assert!(ime_code.insert_text("代码`"));
    assert_eq!(ime_code.to_markdown().trim(), "`代码`");

    // Negative checks: arithmetic and snake_case identifiers stay plain text
    let math_plain = type_chars("2 * 3 * 4");
    assert_eq!(math_plain.doc().text_content(), "2 * 3 * 4");
    let snake_plain = type_chars("foo_bar_baz");
    assert_eq!(snake_plain.doc().text_content(), "foo_bar_baz");

    // Inline links (with auto_pairs=true) + URI safety check
    let mut link = type_chars("[MarkType](https://marktype.dev)");
    assert_eq!(link.doc().text_content(), "MarkType");
    assert_eq!(
        link.to_markdown().trim(),
        "[MarkType](https://marktype.dev)"
    );

    let mut link_title = type_chars("[Guide](https://marktype.dev \"Docs\")");
    assert_eq!(link_title.doc().text_content(), "Guide");
    assert!(
        link_title
            .to_markdown()
            .contains("[Guide](https://marktype.dev \"Docs\")"),
        "got {:?}",
        link_title.to_markdown()
    );

    let bad_link = type_chars("[bad](javascript:alert(1))");
    assert_eq!(bad_link.doc().text_content(), "[bad](javascript:alert(1))");
    assert!(
        bad_link
            .doc()
            .child(0)
            .content()
            .iter()
            .all(|n| !n.marks().iter().any(|m| m.ty().name() == "link"))
    );

    // Inline images with width suffix and empty alt (with auto_pairs=true, zero stray ')')
    let mut img = type_chars("![河谷|640](river.jpg)");
    let img_node = img.doc().child(0).child(0);
    assert_eq!(img_node.ty().name(), "image");
    assert_eq!(
        img_node.attrs().get("alt").and_then(Value::as_str),
        Some("河谷")
    );
    assert_eq!(
        img_node.attrs().get("width").and_then(Value::as_u64),
        Some(640)
    );
    assert!(
        !img.to_markdown().contains("))"),
        "unexpected trailing paren? {}",
        img.to_markdown()
    );

    let empty_img = type_chars("![](a.png)");
    assert_eq!(empty_img.doc().child(0).child(0).ty().name(), "image");
    assert_eq!(empty_img.doc().child(0).child_count(), 1);

    // Task lists typed via "- [ ] ", "- [x] ", "- [X] " (with auto_pairs=true)
    for (typed, expected_prefix) in [
        ("- [ ] 待办", "- [ ] 待办"),
        ("- [x] 完成", "- [x] 完成"),
        ("- [X] 大写", "- [x] 大写"),
    ] {
        let mut task = type_chars(typed);
        assert_eq!(
            task.doc().child(0).ty().name(),
            "taskList",
            "typed={typed:?}"
        );
        assert_eq!(
            task.doc().child(0).child(0).ty().name(),
            "taskItem",
            "typed={typed:?}"
        );
        let md = task.to_markdown();
        assert!(
            md.trim_start().starts_with(expected_prefix),
            "typed={typed:?} got={md:?}"
        );
        assert!(!md.contains("\\["), "typed={typed:?} escaped: {md:?}");
    }

    // Fenced code blocks with symbols, digits, and uppercase
    for (fence, expected_lang) in [
        ("```c++ ", "c++"),
        ("```python3 ", "python3"),
        ("```Rust ", "Rust"),
    ] {
        let eng = type_chars(fence);
        let block = eng.doc().child(0);
        assert_eq!(block.ty().name(), "codeBlock", "fence={fence:?}");
        assert_eq!(
            block.attrs().get("language").and_then(Value::as_str),
            Some(expected_lang),
            "fence={fence:?}"
        );
    }

    // Inline math & display math block (plus currency negative check)
    let mut inline_math = type_chars("$E=mc^2$");
    let md = inline_math.to_markdown();
    assert_eq!(md.trim(), "$E=mc^2$");
    assert!(!md.contains("\\$"), "unexpected escape in {md:?}");

    let mut display_math = type_chars("$$");
    assert!(display_math.handle_key("Enter"));
    assert_eq!(display_math.doc().child(0).ty().name(), "codeBlock");
    assert_eq!(
        display_math
            .doc()
            .child(0)
            .attrs()
            .get("raw")
            .and_then(Value::as_str),
        Some("math")
    );

    let price = type_chars("$10 and $20");
    assert_eq!(price.doc().text_content(), "$10 and $20");
}

#[test]
fn inline_markdown_converts_on_cursor_exit_prepaired_delimiters_and_ime() {
    let type_chars = |eng: &mut ProseEngine, s: &str| {
        for ch in s.chars() {
            let mut buf = [0u8; 4];
            assert!(eng.insert_text(ch.encode_utf8(&mut buf)));
        }
    };

    // 1. Exact user screenshot flow:
    //    `点： ` + `` ` `` (auto-paired) + `dad` + `→` + ` asd ` + `****` + `←←` + `dsf` + `→→`
    let mut eng = ProseEngine::from_markdown("");
    type_chars(&mut eng, "点： ");
    type_chars(&mut eng, "`dad");
    assert!(eng.move_horizontal(true, false)); // step past auto-paired '`'
    let after_code = eng.to_markdown();
    assert_eq!(
        after_code, "点： `dad`\n",
        "auto-paired code must convert on Right arrow without escaping: {after_code:?}"
    );
    assert!(
        eng.doc()
            .child(0)
            .content()
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "code")),
        "expected inline code mark after exiting backtick pair"
    );

    type_chars(&mut eng, " asd ****");
    assert!(eng.move_horizontal(false, false));
    assert!(eng.move_horizontal(false, false));
    type_chars(&mut eng, "dsf");
    // Caret is strictly inside `**dsf|**`: must stay unconverted until cursor exits.
    assert!(
        !eng.doc()
            .child(0)
            .content()
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "bold")),
        "must not prematurely convert while caret is strictly inside **dsf|**"
    );
    assert!(eng.move_horizontal(true, false)); // still inside `**dsf*|`
    assert!(eng.move_horizontal(true, false)); // exits at `**dsf**|`
    let final_md = eng.to_markdown();
    assert_eq!(final_md, "点： `dad` asd **dsf**\n");
    assert!(!final_md.contains('\\'));
    assert!(
        eng.doc()
            .child(0)
            .content()
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "bold")),
        "expected bold mark after exiting **dsf**"
    );

    // 2. Pre-paired delimiters exited by re-typing closing `**`
    let mut retype = ProseEngine::from_markdown("");
    type_chars(&mut retype, "****");
    assert!(retype.move_horizontal(false, false));
    assert!(retype.move_horizontal(false, false));
    type_chars(&mut retype, "dsf**");
    assert_eq!(retype.to_markdown(), "**dsf**\n");
    assert!(
        retype
            .doc()
            .child(0)
            .content()
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "bold"))
    );

    // 3. Auto-paired link & image exited via Right arrow
    let mut link_eng = ProseEngine::from_markdown("");
    type_chars(&mut link_eng, "[Rust](https://rust-lang.org");
    assert!(link_eng.move_horizontal(true, false));
    assert_eq!(link_eng.to_markdown(), "[Rust](https://rust-lang.org)\n");
    assert!(
        link_eng
            .doc()
            .child(0)
            .content()
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "link"))
    );

    let mut img_eng = ProseEngine::from_markdown("");
    type_chars(&mut img_eng, "![cap|320](a.png");
    assert!(img_eng.move_horizontal(true, false));
    let img_node = img_eng.doc().child(0).child(0);
    assert_eq!(img_node.ty().name(), "image");
    assert_eq!(
        img_node.attrs().get("width").and_then(Value::as_u64),
        Some(320)
    );
    assert_eq!(
        img_node.attrs().get("alt").and_then(Value::as_str),
        Some("cap")
    );

    // 4. IME commit_preedit inside auto-paired `` `|` `` (no stray trailing backtick)
    let mut ime_pair = ProseEngine::from_markdown("");
    assert!(ime_pair.insert_text("`"));
    ime_pair.set_preedit("dad");
    assert!(ime_pair.commit_preedit("dad`"));
    let ime_md = ime_pair.to_markdown();
    assert_eq!(ime_md, "`dad`\n");
    assert!(!ime_md.contains('\\'));

    // 5. IME multi-char commit with trailing punctuation converts both spans immediately
    let mut ime_multi = ProseEngine::from_markdown("");
    assert!(ime_multi.commit_preedit("`dad` 和 **重点**。"));
    let multi_md = ime_multi.to_markdown();
    assert_eq!(multi_md, "`dad` 和 **重点**。\n");
    assert!(!multi_md.contains('\\'));
    let para_children: Vec<_> = ime_multi.doc().child(0).content().iter().collect();
    assert!(
        para_children
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "code"))
    );
    assert!(
        para_children
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "bold"))
    );

    // 6. Exit via move_line_edge, word_move, Enter, and cross-block click
    let mut edge_eng = ProseEngine::from_markdown("");
    type_chars(&mut edge_eng, "`code");
    assert!(edge_eng.move_line_edge(true, false));
    assert_eq!(edge_eng.to_markdown(), "`code`\n");

    let mut word_eng = ProseEngine::from_markdown("");
    type_chars(&mut word_eng, "`word");
    assert!(word_eng.word_move(true, false));
    assert_eq!(word_eng.to_markdown(), "`word`\n");

    let mut enter_eng = ProseEngine::from_markdown("");
    type_chars(&mut enter_eng, "****");
    assert!(enter_eng.move_horizontal(false, false));
    assert!(enter_eng.move_horizontal(false, false));
    type_chars(&mut enter_eng, "bold");
    assert!(enter_eng.move_horizontal(true, false)); // at `**bold*|` -> still inside
    // Press Enter while caret is at `**bold*|` -> still inside, move to end first
    assert!(enter_eng.move_line_edge(true, false));
    assert_eq!(enter_eng.to_markdown(), "**bold**\n");

    let mut enter_exit = ProseEngine::from_markdown("");
    type_chars(&mut enter_exit, "****");
    assert!(enter_exit.move_horizontal(false, false));
    assert!(enter_exit.move_horizontal(false, false));
    type_chars(&mut enter_exit, "line");
    let prev = enter_exit.selection().head();
    assert!(enter_exit.move_line_edge(true, false));
    assert!(enter_exit.handle_key("Enter"));
    let _ = prev;
    assert_eq!(enter_exit.doc().child(0).text_content(), "line");
    assert!(
        enter_exit
            .doc()
            .child(0)
            .content()
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "bold"))
    );

    // Cross-block exit: click from block 0 (`**hi|**`) into block 1
    let mut cross = ProseEngine::from_markdown("seed\n\nsecond");
    assert!(cross.set_text_selection(1, 5));
    assert!(cross.delete_selection());
    type_chars(&mut cross, "****");
    assert!(cross.move_horizontal(false, false));
    assert!(cross.move_horizontal(false, false));
    type_chars(&mut cross, "hi");
    let prev_head = cross.selection().head();
    let other_block_pos = cross.doc().content().size().saturating_sub(1);
    assert!(cross.set_text_selection(other_block_pos, other_block_pos));
    assert!(cross.commit_inline_markdown_at(prev_head, Some(other_block_pos)));
    assert_eq!(cross.doc().child(0).text_content(), "hi");
    assert!(
        cross
            .doc()
            .child(0)
            .content()
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "bold"))
    );

    // 7. Undo safety: undoing cursor-exit conversion MUST NOT re-convert on navigation/space
    let mut undo_eng = ProseEngine::from_markdown("");
    type_chars(&mut undo_eng, "`dad");
    assert!(undo_eng.move_horizontal(true, false));
    assert_eq!(undo_eng.to_markdown(), "`dad`\n");
    assert!(undo_eng.undo());
    assert_eq!(undo_eng.doc().text_content(), "`dad`");
    assert!(undo_eng.move_horizontal(true, false));
    assert!(undo_eng.insert_text(" "));
    assert!(
        !undo_eng
            .doc()
            .child(0)
            .content()
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "code")),
        "undone literal backticks must NOT re-convert after cursor movement"
    );

    // 8. Loaded document with escaped literal syntax stays literal on navigation/edits/Enter
    let mut loaded = ProseEngine::from_markdown(r"Keep \*foo\* literal");
    let end = loaded.doc().content().size().saturating_sub(1);
    assert!(loaded.set_text_selection(1, 1));
    assert!(loaded.move_horizontal(true, false));
    assert!(loaded.set_text_selection(end, end));
    type_chars(&mut loaded, " today");
    assert!(loaded.handle_key("Enter"));
    assert_eq!(
        loaded.doc().child(0).text_content(),
        "Keep *foo* literal today"
    );
    assert!(
        !loaded
            .doc()
            .child(0)
            .content()
            .iter()
            .any(|n| n.marks().iter().any(|m| m.ty().name() == "italic")),
        "loaded literal escaped syntax must stay plain text"
    );

    // 9. Math, identifiers, equality, and code blocks stay plain text
    for literal in ["2 * 3 * 4", "foo_bar_baz", "a == b == c"] {
        let mut plain = ProseEngine::from_markdown("");
        type_chars(&mut plain, literal);
        assert!(plain.move_line_edge(false, false));
        assert!(plain.move_line_edge(true, false));
        assert!(plain.handle_key("Enter"));
        assert_eq!(
            plain.doc().child(0).text_content(),
            literal,
            "literal={literal:?}"
        );
        assert!(
            plain
                .doc()
                .child(0)
                .content()
                .iter()
                .all(|n| n.marks().is_empty()),
            "unexpected mark in {literal:?}"
        );
    }

    let mut code_blk = ProseEngine::from_markdown("```rs\nlet x = **a**;\n```\n");
    assert!(code_blk.set_text_selection(1, 1));
    type_chars(&mut code_blk, " ");
    assert!(code_blk.move_line_edge(true, false));
    assert!(code_blk.doc().child(0).text_content().contains("**a**"));
}

#[test]
fn valid_gfm_container_edge_cases_open_without_load_error() {
    let cases = [
        ("empty blockquote", ">\n\nBody\n"),
        ("list starting with code", "- ```sh\n  echo hi\n  ```\n"),
        ("list starting with heading", "- #### Title\n"),
        ("list starting with blockquote", "- > quote\n"),
        ("list starting with nested list", "- - nested\n"),
        ("task starting with code", "- [x] ```sh\n  ok\n  ```\n"),
        ("malformed single-line html table", "<table></table>\n"),
        (
            "screenshot excerpt",
            concat!(
                "> - 目标主机：`platform07` **(**`192.168.52.73`**)**，仅在安全主机浏览器访问。\n",
                "> - 服务器已收紧 `docker` 用户组，**只有** `docker_mgr` **账号可执行 Docker 命令**\n",
                "> - **第 1~4 步**用个人账号完成，**无需 Docker 权限**。\n",
                "\n",
                "---\n",
                "\n",
                "#### 1\\. 拉取离线模板到自己目录（普通账号执行）\n",
                "\n",
                "```sh\n",
                "mkdir -p ~/my-todo-ui/releases\n",
                "```\n",
                "\n",
                "#### 2\\. 启动 Harness 改代码（普通账号执行）\n",
                "\n",
                "```text\n",
                "请先阅读当前目录的 README.md。\n",
                "```\n",
            ),
        ),
    ];

    for (name, md) in cases {
        let engine = ProseEngine::from_markdown(md);
        assert!(
            engine.load_error().is_none(),
            "case {name:?} unexpectedly failed to load: {:?}",
            engine.load_error()
        );
    }
}

#[test]
fn backspace_deleting_nested_list_items_keeps_remaining_siblings_nested_and_undoes() {
    fn caret_at_end_of(engine: &mut ProseEngine, needle: &str) {
        let mut found = None;
        engine.doc().descendants(&mut |node, pos, _, _| {
            if found.is_none()
                && node.is_text()
                && let Some(byte_idx) = node.text().unwrap_or_default().find(needle)
            {
                let prefix_u16: usize = node.text().unwrap()[..byte_idx + needle.len()]
                    .chars()
                    .map(char::len_utf16)
                    .sum();
                found = Some(pos + prefix_u16);
            }
            found.is_none()
        });
        let pos = found.unwrap_or_else(|| panic!("no text {needle:?}"));
        assert!(engine.set_text_selection(pos, pos));
    }

    // 1. Two-level bullet list: delete 2nd nested item ("二级2").
    let bullet_md = "- 一级1\n  - 二级1\n  - 二级2\n  - 二级3\n  - 二级4\n- 一级2\n";
    let mut engine = ProseEngine::from_markdown(bullet_md);
    caret_at_end_of(&mut engine, "二级2");
    for _ in 0.."二级2".chars().count() {
        assert!(engine.delete_backward());
    }
    assert!(engine.delete_backward());
    let top = engine.doc().child(0);
    assert_eq!(top.ty().name(), "bulletList");
    assert_eq!(top.child_count(), 2);
    let nested = top.child(0).child(1);
    assert_eq!(nested.ty().name(), "bulletList");
    assert_eq!(nested.child_count(), 3);
    let nested_texts: Vec<String> = (0..nested.child_count())
        .map(|i| nested.child(i).text_content())
        .collect();
    assert_eq!(nested_texts, vec!["二级1", "二级3", "二级4"]);
    assert_eq!(
        engine.to_markdown(),
        "- 一级1\n\n  - 二级1\n  - 二级3\n  - 二级4\n\n- 一级2\n"
    );

    // Undo restores the 4-item level-2 list structure.
    assert!(engine.undo());
    assert_eq!(
        engine.doc().child(0).child(0).child(1).child_count(),
        4,
        "undo must restore all 4 level-2 items"
    );
    assert_eq!(engine.to_markdown(), bullet_md);

    // 2. Delete 1st nested item ("二级1").
    let mut engine = ProseEngine::from_markdown(bullet_md);
    caret_at_end_of(&mut engine, "二级1");
    for _ in 0.."二级1".chars().count() {
        assert!(engine.delete_backward());
    }
    assert!(engine.delete_backward());
    assert_eq!(
        engine.to_markdown(),
        "- 一级1\n\n  - 二级2\n  - 二级3\n  - 二级4\n\n- 一级2\n"
    );

    // 3. Two-level ordered list: deleting "二级2" keeps "二级3" and "二级4" at level 2.
    let ordered_md = "1. 一级1\n   1. 二级1\n   2. 二级2\n   3. 二级3\n   4. 二级4\n2. 一级2\n";
    let mut engine = ProseEngine::from_markdown(ordered_md);
    caret_at_end_of(&mut engine, "二级2");
    for _ in 0.."二级2".chars().count() {
        assert!(engine.delete_backward());
    }
    assert!(engine.delete_backward());
    let top = engine.doc().child(0);
    assert_eq!(top.ty().name(), "orderedList");
    assert_eq!(top.child_count(), 2);
    let nested = top.child(0).child(1);
    assert_eq!(nested.ty().name(), "orderedList");
    assert_eq!(nested.child_count(), 3);
    let nested_texts: Vec<String> = (0..nested.child_count())
        .map(|i| nested.child(i).text_content())
        .collect();
    assert_eq!(nested_texts, vec!["二级1", "二级3", "二级4"]);
    assert_eq!(
        engine.to_markdown(),
        "1. 一级1\n\n   1. 二级1\n   2. 二级3\n   3. 二级4\n\n2. 一级2\n"
    );
}
