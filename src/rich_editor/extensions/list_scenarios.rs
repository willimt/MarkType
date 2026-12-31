//! Lists edited as a person edits them: the starter kit's keys and
//! commands on nested lists, each step checked against the document Tiptap
//! leaves.

use serde_json::{Value, json};

use super::{ExtensionManager, kit::starter_kit};
use crate::rich_editor::{
    model::Node,
    state::{EditorState, EditorStateConfig, KeyEvent, TextSelection, Transaction},
};

struct Ed {
    manager: ExtensionManager,
    state: EditorState,
}

impl Ed {
    fn new(doc: Value) -> Self {
        let manager = ExtensionManager::with_core(vec![starter_kit()]).unwrap();
        let schema = manager.schema().clone();
        let doc = Node::from_json(&schema, &doc).unwrap();
        let state = EditorState::create(
            EditorStateConfig::new(schema)
                .doc(doc)
                .plugins(manager.plugins()),
        )
        .unwrap();
        Self { manager, state }
    }

    /// Puts the caret at the start of the first text `at`, or selects from
    /// there to the end of the first text `to`.
    fn select(&mut self, at: &str, to: Option<&str>) {
        let find = |needle: &str| -> usize {
            let mut found = None;
            self.state.doc().descendants(&mut |node, pos, _, _| {
                if found.is_none()
                    && node.is_text()
                    && let Some(i) = node.text().unwrap_or_default().find(needle)
                {
                    found = Some(pos + i);
                }
                found.is_none()
            });
            found.unwrap_or_else(|| panic!("no {needle:?}"))
        };
        let anchor = find(at);
        let head = to.map_or(anchor, |t| find(t) + t.len());
        let mut tr = self.state.tr();
        tr.set_selection(TextSelection::create(self.state.doc(), anchor, Some(head)));
        self.apply(tr);
    }

    fn apply(&mut self, tr: Transaction) {
        self.state = self.state.apply(tr).unwrap();
    }

    fn key(&mut self, key: &str, shift: bool) -> bool {
        let event = KeyEvent {
            shift,
            ..KeyEvent::new(key)
        };
        let mut out = None;
        let handled =
            self.state.plugins().iter().any(|plugin| {
                plugin.handle_key_down(&self.state, &event, &mut |tr| out = Some(tr))
            });
        if let Some(tr) = out {
            self.apply(tr);
        }
        handled
    }

    fn run(&mut self, name: &str, args: Value) -> bool {
        let command = self
            .manager
            .commands()
            .make(name, &args, self.state.schema())
            .unwrap();
        let mut out = None;
        let ok = command(&self.state, Some(&mut |tr| out = Some(tr)));
        if let Some(tr) = out {
            self.apply(tr);
        }
        ok
    }

    fn select_pos(&mut self, pos: usize) {
        let mut tr = self.state.tr();
        tr.set_selection(TextSelection::create(self.state.doc(), pos, None));
        self.apply(tr);
    }

    /// Finds the position inside the first empty paragraph inside a list item or task item.
    fn select_empty_item(&mut self) {
        let mut found = None;
        self.state.doc().descendants(&mut |node, pos, parent, _| {
            if found.is_none()
                && node.ty().name() == "paragraph"
                && node.content().size() == 0
                && parent.is_some_and(|p| matches!(p.ty().name(), "listItem" | "taskItem"))
            {
                found = Some(pos + 1);
            }
            found.is_none()
        });
        let pos = found.expect("no empty list item");
        self.select_pos(pos);
    }

    fn caret_text_in_parent(&self) -> (String, String) {
        let sel = self.state.selection();
        let from = sel.resolved_from();
        let parent = from.parent();
        let before = parent.text_between(0, from.parent_offset, None, None);
        let after = parent.text_between(from.parent_offset, parent.content().size(), None, None);
        (before, after)
    }

    /// The document as an outline: `ul`/`ol`/`tl` and `-` / `[x]` / `[ ]` per item, indented.
    fn outline(&self) -> String {
        fn walk(node: &Node, depth: usize, out: &mut String) {
            for child in node.content().iter() {
                let pad = "  ".repeat(depth);
                match child.ty().name() {
                    "bulletList" | "orderedList" | "taskList" => {
                        let tag = match child.ty().name() {
                            "bulletList" => "ul",
                            "orderedList" => "ol",
                            _ => "tl",
                        };
                        out.push_str(&format!("{pad}{tag}\n"));
                        walk(child, depth + 1, out);
                    }
                    "listItem" => {
                        out.push_str(&format!("{pad}-\n"));
                        walk(child, depth + 1, out);
                    }
                    "taskItem" => {
                        let checked = child
                            .attrs()
                            .get("checked")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let marker = if checked { "[x]" } else { "[ ]" };
                        out.push_str(&format!("{pad}{marker}\n"));
                        walk(child, depth + 1, out);
                    }
                    _ => out.push_str(&format!("{pad}{}\n", child.text_content())),
                }
            }
        }
        let mut out = String::new();
        walk(self.state.doc(), 0, &mut out);
        out
    }
}

fn p(text: &str) -> Value {
    if text.is_empty() {
        return json!({ "type": "paragraph" });
    }
    json!({ "type": "paragraph", "content": [{ "type": "text", "text": text }] })
}

fn li(content: Vec<Value>) -> Value {
    json!({ "type": "listItem", "content": content })
}

fn list(ty: &str, items: Vec<Value>) -> Value {
    json!({ "type": ty, "content": items })
}

fn doc(content: Vec<Value>) -> Value {
    json!({ "type": "doc", "content": content })
}

// ul: one, two (with ul: two.a, two.b), three
fn three_items() -> Value {
    doc(vec![list(
        "bulletList",
        vec![
            li(vec![p("one")]),
            li(vec![
                p("two"),
                list("bulletList", vec![li(vec![p("twoA")]), li(vec![p("twoB")])]),
            ]),
            li(vec![p("three")]),
        ],
    )])
}

const NESTED_UL: &str = "ul\n  -\n    one\n  -\n    two\n    ul\n      -\n        twoA\n      -\n        twoB\n  -\n    three\n\n";

#[test]
fn a_list_changes_type_at_every_level() {
    // From a nested item, an outer one, and selections across levels.
    for (at, to) in [
        ("twoB", None),
        ("one", None),
        ("one", Some("three")),
        ("twoA", Some("three")),
    ] {
        let mut ed = Ed::new(three_items());
        ed.select(at, to);
        assert!(ed.run("toggleOrderedList", json!(null)));
        assert_eq!(ed.outline(), NESTED_UL.replace("ul", "ol"), "{at}..{to:?}");
        assert!(ed.run("toggleBulletList", json!(null)));
        assert_eq!(ed.outline(), NESTED_UL, "{at}..{to:?}");
    }
}

#[test]
fn turning_a_list_off_takes_the_selected_blocks_out_of_every_level() {
    let mut ed = Ed::new(three_items());
    ed.select("one", Some("three"));
    assert!(ed.run("toggleBulletList", json!(null)));
    assert_eq!(ed.outline(), "one\ntwo\ntwoA\ntwoB\nthree\n\n");
    // The selection is on the same text.
    let sel = ed.state.selection();
    assert_eq!(
        ed.state
            .doc()
            .text_between(sel.from(), sel.to(), Some("|"), None),
        "one|two|twoA|twoB|three"
    );
    // A nested item alone leaves the lists, the others stay.
    let mut ed = Ed::new(three_items());
    ed.select("twoA", None);
    assert!(ed.run("toggleBulletList", json!(null)));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    one\n  -\n    two\ntwoA\nul\n  -\n    twoB\n  -\n    three\n\n"
    );
}

#[test]
fn tab_and_shift_tab_move_every_selected_item_one_level() {
    let mut ed = Ed::new(three_items());
    ed.select("two", Some("three"));
    assert!(ed.key("Tab", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    one\n    ul\n      -\n        two\n        ul\n          -\n            twoA\n          -\n            twoB\n      -\n        three\n\n"
    );
    assert!(ed.key("Tab", true));
    assert_eq!(ed.outline(), NESTED_UL);
    // The first item of a list cannot go deeper.
    ed.select("twoA", None);
    assert!(!ed.run("sinkListItem", json!({ "name": "listItem" })));
}

#[test]
fn enter_in_empty_items_steps_out_a_level_at_a_time() {
    let mut ed = Ed::new(three_items());
    ed.select("twoB", None);
    let end = ed.state.selection().from() + 4;
    let mut tr = ed.state.tr();
    tr.set_selection(TextSelection::create(ed.state.doc(), end, None));
    ed.apply(tr);
    assert!(ed.key("Enter", false));
    assert!(ed.key("Enter", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    one\n  -\n    two\n    ul\n      -\n        twoA\n      -\n        twoB\n  -\n    \n  -\n    three\n\n"
    );
    assert!(ed.key("Enter", false));
    assert!(
        ed.outline().contains("twoB\n\nul\n  -\n    three"),
        "{}",
        ed.outline()
    );
}

#[test]
fn enter_in_a_checked_task_makes_an_unchecked_one() {
    let task = |checked: bool, text: &str| json!({ "type": "taskItem", "attrs": { "checked": checked }, "content": [p(text)] });
    let mut ed = Ed::new(doc(vec![list("taskList", vec![task(true, "done")])]));
    ed.select("done", None);
    let end = ed.state.selection().from() + 4;
    let mut tr = ed.state.tr();
    tr.set_selection(TextSelection::create(ed.state.doc(), end, None));
    ed.apply(tr);
    assert!(ed.key("Enter", false));
    let tasks = ed.state.doc().child(0);
    let checked = |i: usize| {
        tasks
            .child(i)
            .attrs()
            .get("checked")
            .and_then(Value::as_bool)
    };
    assert_eq!(tasks.child_count(), 2);
    // The task split keeps its state; the new one is still to do.
    assert_eq!((checked(0), checked(1)), (Some(true), Some(false)));
}

#[test]
fn delete_at_end_of_item_hoists_branching_nested_list_and_second_delete_joins() {
    let branching = doc(vec![list(
        "bulletList",
        vec![
            li(vec![
                p("Item 1"),
                list(
                    "bulletList",
                    vec![
                        li(vec![
                            p("Item 1.1"),
                            list(
                                "bulletList",
                                vec![li(vec![p("Item 1.1.1")]), li(vec![p("Item 1.1.2")])],
                            ),
                        ]),
                        li(vec![p("Item 1.2")]),
                    ],
                ),
            ]),
            li(vec![p("Item 2")]),
        ],
    )]);
    let mut ed = Ed::new(branching);
    ed.select("Item 1", None);
    let end = ed.state.selection().from() + "Item 1".len();
    let mut tr = ed.state.tr();
    tr.set_selection(TextSelection::create(ed.state.doc(), end, None));
    ed.apply(tr);

    // First Delete hoists the branching nested list items into the parent list.
    assert!(ed.key("Delete", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    Item 1\n  -\n    Item 1.1\n    ul\n      -\n        Item 1.1.1\n      -\n        Item 1.1.2\n  -\n    Item 1.2\n  -\n    Item 2\n\n"
    );
    assert_eq!(ed.state.selection().from(), end);
    assert!(ed.state.selection().empty());

    // Second Delete joins Item 1 and Item 1.1 without deleting the sublist.
    assert!(ed.key("Delete", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    Item 1Item 1.1\n    ul\n      -\n        Item 1.1.1\n      -\n        Item 1.1.2\n  -\n    Item 1.2\n  -\n    Item 2\n\n"
    );
    assert_eq!(ed.state.selection().from(), end);
}

#[test]
fn delete_at_end_of_item_does_not_hoist_shallow_nested_list() {
    let shallow = doc(vec![list(
        "bulletList",
        vec![li(vec![
            p("Outer"),
            list("bulletList", vec![li(vec![p("Inner")])]),
        ])],
    )]);
    let mut ed = Ed::new(shallow);
    ed.select("Outer", None);
    let end = ed.state.selection().from() + "Outer".len();
    let mut tr = ed.state.tr();
    tr.set_selection(TextSelection::create(ed.state.doc(), end, None));
    ed.apply(tr);

    assert!(ed.key("Delete", false));
    assert_eq!(ed.outline(), "ul\n  -\n    Outer\n    Inner\n\n");
}

fn ti(checked: bool, content: Vec<Value>) -> Value {
    json!({ "type": "taskItem", "attrs": { "checked": checked }, "content": content })
}

#[test]
fn backspace_on_empty_second_nested_item_preserves_following_siblings_at_level_two() {
    let nested = doc(vec![list(
        "bulletList",
        vec![
            li(vec![
                p("1"),
                list(
                    "bulletList",
                    vec![
                        li(vec![p("1.1")]),
                        li(vec![p("")]),
                        li(vec![p("1.3")]),
                        li(vec![p("1.4")]),
                    ],
                ),
            ]),
            li(vec![p("2")]),
        ],
    )]);
    let mut ed = Ed::new(nested);
    ed.select_empty_item();

    assert!(ed.key("Backspace", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    1\n    ul\n      -\n        1.1\n      -\n        1.3\n      -\n        1.4\n  -\n    2\n\n"
    );
    assert!(ed.state.selection().empty());
    assert_eq!(ed.caret_text_in_parent(), ("1.1".into(), "".into()));
}

#[test]
fn backspace_at_start_of_non_empty_second_nested_item_merges_and_keeps_siblings_nested() {
    let bold_12 = json!({
        "type": "paragraph",
        "content": [{ "type": "text", "text": "1.2", "marks": [{ "type": "bold" }] }]
    });
    let nested = doc(vec![list(
        "bulletList",
        vec![
            li(vec![
                p("1"),
                list(
                    "bulletList",
                    vec![
                        li(vec![p("1.1")]),
                        li(vec![bold_12]),
                        li(vec![p("1.3")]),
                        li(vec![p("1.4")]),
                    ],
                ),
            ]),
            li(vec![p("2")]),
        ],
    )]);
    let mut ed = Ed::new(nested);
    ed.select("1.2", None);

    assert!(ed.key("Backspace", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    1\n    ul\n      -\n        1.11.2\n      -\n        1.3\n      -\n        1.4\n  -\n    2\n\n"
    );
    assert!(ed.state.selection().empty());
    assert_eq!(ed.caret_text_in_parent(), ("1.1".into(), "1.2".into()));
    let merged_para = ed.state.selection().resolved_from().parent();
    assert_eq!(merged_para.child_count(), 2);
    assert!(
        merged_para
            .child(1)
            .marks()
            .iter()
            .any(|m| m.ty().name() == "bold")
    );
}

#[test]
fn backspace_on_empty_first_nested_item_deletes_item_or_empty_sublist() {
    let with_siblings = doc(vec![list(
        "bulletList",
        vec![
            li(vec![
                p("1"),
                list(
                    "bulletList",
                    vec![
                        li(vec![p("")]),
                        li(vec![p("1.2")]),
                        li(vec![p("1.3")]),
                        li(vec![p("1.4")]),
                    ],
                ),
            ]),
            li(vec![p("2")]),
        ],
    )]);
    let mut ed = Ed::new(with_siblings);
    ed.select_empty_item();

    assert!(ed.key("Backspace", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    1\n    ul\n      -\n        1.2\n      -\n        1.3\n      -\n        1.4\n  -\n    2\n\n"
    );
    assert!(ed.state.selection().empty());
    assert_eq!(ed.caret_text_in_parent(), ("1".into(), "".into()));

    let sole_child = doc(vec![list(
        "bulletList",
        vec![
            li(vec![p("1"), list("bulletList", vec![li(vec![p("")])])]),
            li(vec![p("2")]),
        ],
    )]);
    let mut ed = Ed::new(sole_child);
    ed.select_empty_item();

    assert!(ed.key("Backspace", false));
    assert_eq!(ed.outline(), "ul\n  -\n    1\n  -\n    2\n\n");
    assert!(ed.state.selection().empty());
    assert_eq!(ed.caret_text_in_parent(), ("1".into(), "".into()));
}

#[test]
fn backspace_on_non_empty_first_nested_item_outdents_then_merges_keeping_sublist_nested() {
    let nested = doc(vec![list(
        "bulletList",
        vec![
            li(vec![
                p("1"),
                list(
                    "bulletList",
                    vec![li(vec![p("1.1")]), li(vec![p("1.2")]), li(vec![p("1.3")])],
                ),
            ]),
            li(vec![p("2")]),
        ],
    )]);
    let mut ed = Ed::new(nested);
    ed.select("1.1", None);

    assert!(ed.key("Backspace", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    1\n  -\n    1.1\n    ul\n      -\n        1.2\n      -\n        1.3\n  -\n    2\n\n"
    );
    assert_eq!(ed.caret_text_in_parent(), ("".into(), "1.1".into()));

    assert!(ed.key("Backspace", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    11.1\n    ul\n      -\n        1.2\n      -\n        1.3\n  -\n    2\n\n"
    );
    assert_eq!(ed.caret_text_in_parent(), ("1".into(), "1.1".into()));
}

#[test]
fn backspace_in_three_level_nested_lists_preserves_deeper_sublists() {
    // Case A: 1.2 has level-3 children, 1.1 has no sublist.
    let case_a = doc(vec![list(
        "bulletList",
        vec![
            li(vec![
                p("1"),
                list(
                    "bulletList",
                    vec![
                        li(vec![p("1.1")]),
                        li(vec![
                            p("1.2"),
                            list(
                                "bulletList",
                                vec![li(vec![p("1.2.1")]), li(vec![p("1.2.2")])],
                            ),
                        ]),
                        li(vec![p("1.3")]),
                    ],
                ),
            ]),
            li(vec![p("2")]),
        ],
    )]);
    let mut ed = Ed::new(case_a);
    ed.select("1.2", None);
    assert!(ed.key("Backspace", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    1\n    ul\n      -\n        1.11.2\n        ul\n          -\n            1.2.1\n          -\n            1.2.2\n      -\n        1.3\n  -\n    2\n\n"
    );
    assert_eq!(ed.caret_text_in_parent(), ("1.1".into(), "1.2".into()));

    // Case B: both 1.1 and 1.2 have level-3 sublists.
    let case_b = doc(vec![list(
        "bulletList",
        vec![
            li(vec![
                p("1"),
                list(
                    "bulletList",
                    vec![
                        li(vec![
                            p("1.1"),
                            list("bulletList", vec![li(vec![p("1.1.1")])]),
                        ]),
                        li(vec![
                            p("1.2"),
                            list("bulletList", vec![li(vec![p("1.2.1")])]),
                        ]),
                        li(vec![p("1.3")]),
                    ],
                ),
            ]),
            li(vec![p("2")]),
        ],
    )]);
    let mut ed = Ed::new(case_b);
    ed.select("1.2", None);
    assert!(ed.key("Backspace", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    1\n    ul\n      -\n        1.1\n        ul\n          -\n            1.1.11.2\n          -\n            1.2.1\n      -\n        1.3\n  -\n    2\n\n"
    );
    assert_eq!(ed.caret_text_in_parent(), ("1.1.1".into(), "1.2".into()));

    // Case C: empty first nested item 1.1 with level-3 children hoists them to level 2.
    let case_c = doc(vec![list(
        "bulletList",
        vec![
            li(vec![
                p("1"),
                list(
                    "bulletList",
                    vec![
                        li(vec![
                            p(""),
                            list(
                                "bulletList",
                                vec![li(vec![p("1.1.1")]), li(vec![p("1.1.2")])],
                            ),
                        ]),
                        li(vec![p("1.2")]),
                    ],
                ),
            ]),
            li(vec![p("2")]),
        ],
    )]);
    let mut ed = Ed::new(case_c);
    ed.select_empty_item();
    assert!(ed.key("Backspace", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    1\n    ul\n      -\n        1.1.1\n      -\n        1.1.2\n      -\n        1.2\n  -\n    2\n\n"
    );
    assert_eq!(ed.caret_text_in_parent(), ("1".into(), "".into()));
}

#[test]
fn backspace_in_ordered_and_mixed_nested_lists_keeps_remaining_items_nested() {
    let cases = [
        (
            "ordered in ordered (2nd)",
            doc(vec![list(
                "orderedList",
                vec![
                    li(vec![
                        p("1"),
                        list(
                            "orderedList",
                            vec![
                                li(vec![p("1.1")]),
                                li(vec![p("")]),
                                li(vec![p("1.3")]),
                                li(vec![p("1.4")]),
                            ],
                        ),
                    ]),
                    li(vec![p("2")]),
                ],
            )]),
            "ol\n  -\n    1\n    ol\n      -\n        1.1\n      -\n        1.3\n      -\n        1.4\n  -\n    2\n\n",
            "1.1",
        ),
        (
            "ordered in ordered (empty 1st)",
            doc(vec![list(
                "orderedList",
                vec![
                    li(vec![
                        p("1"),
                        list(
                            "orderedList",
                            vec![
                                li(vec![p("")]),
                                li(vec![p("1.2")]),
                                li(vec![p("1.3")]),
                                li(vec![p("1.4")]),
                            ],
                        ),
                    ]),
                    li(vec![p("2")]),
                ],
            )]),
            "ol\n  -\n    1\n    ol\n      -\n        1.2\n      -\n        1.3\n      -\n        1.4\n  -\n    2\n\n",
            "1",
        ),
        (
            "bullet in ordered (2nd)",
            doc(vec![list(
                "orderedList",
                vec![
                    li(vec![
                        p("1"),
                        list(
                            "bulletList",
                            vec![
                                li(vec![p("1.1")]),
                                li(vec![p("")]),
                                li(vec![p("1.3")]),
                                li(vec![p("1.4")]),
                            ],
                        ),
                    ]),
                    li(vec![p("2")]),
                ],
            )]),
            "ol\n  -\n    1\n    ul\n      -\n        1.1\n      -\n        1.3\n      -\n        1.4\n  -\n    2\n\n",
            "1.1",
        ),
        (
            "bullet in ordered (empty 1st)",
            doc(vec![list(
                "orderedList",
                vec![
                    li(vec![
                        p("1"),
                        list(
                            "bulletList",
                            vec![
                                li(vec![p("")]),
                                li(vec![p("1.2")]),
                                li(vec![p("1.3")]),
                                li(vec![p("1.4")]),
                            ],
                        ),
                    ]),
                    li(vec![p("2")]),
                ],
            )]),
            "ol\n  -\n    1\n    ul\n      -\n        1.2\n      -\n        1.3\n      -\n        1.4\n  -\n    2\n\n",
            "1",
        ),
        (
            "task in bullet (2nd)",
            doc(vec![list(
                "bulletList",
                vec![
                    li(vec![
                        p("1"),
                        list(
                            "taskList",
                            vec![
                                ti(false, vec![p("1.1")]),
                                ti(false, vec![p("")]),
                                ti(false, vec![p("1.3")]),
                                ti(true, vec![p("1.4")]),
                            ],
                        ),
                    ]),
                    li(vec![p("2")]),
                ],
            )]),
            "ul\n  -\n    1\n    tl\n      [ ]\n        1.1\n      [ ]\n        1.3\n      [x]\n        1.4\n  -\n    2\n\n",
            "1.1",
        ),
        (
            "task in bullet (empty 1st)",
            doc(vec![list(
                "bulletList",
                vec![
                    li(vec![
                        p("1"),
                        list(
                            "taskList",
                            vec![
                                ti(false, vec![p("")]),
                                ti(false, vec![p("1.2")]),
                                ti(false, vec![p("1.3")]),
                                ti(true, vec![p("1.4")]),
                            ],
                        ),
                    ]),
                    li(vec![p("2")]),
                ],
            )]),
            "ul\n  -\n    1\n    tl\n      [ ]\n        1.2\n      [ ]\n        1.3\n      [x]\n        1.4\n  -\n    2\n\n",
            "1",
        ),
        (
            "bullet in task (2nd)",
            doc(vec![list(
                "taskList",
                vec![
                    ti(
                        false,
                        vec![
                            p("1"),
                            list(
                                "bulletList",
                                vec![
                                    li(vec![p("1.1")]),
                                    li(vec![p("")]),
                                    li(vec![p("1.3")]),
                                    li(vec![p("1.4")]),
                                ],
                            ),
                        ],
                    ),
                    ti(false, vec![p("2")]),
                ],
            )]),
            "tl\n  [ ]\n    1\n    ul\n      -\n        1.1\n      -\n        1.3\n      -\n        1.4\n  [ ]\n    2\n\n",
            "1.1",
        ),
        (
            "bullet in task (empty 1st)",
            doc(vec![list(
                "taskList",
                vec![
                    ti(
                        false,
                        vec![
                            p("1"),
                            list(
                                "bulletList",
                                vec![
                                    li(vec![p("")]),
                                    li(vec![p("1.2")]),
                                    li(vec![p("1.3")]),
                                    li(vec![p("1.4")]),
                                ],
                            ),
                        ],
                    ),
                    ti(false, vec![p("2")]),
                ],
            )]),
            "tl\n  [ ]\n    1\n    ul\n      -\n        1.2\n      -\n        1.3\n      -\n        1.4\n  [ ]\n    2\n\n",
            "1",
        ),
    ];

    for (name, input, expected, caret_before) in cases {
        let mut ed = Ed::new(input);
        ed.select_empty_item();
        assert!(ed.key("Backspace", false), "{name}");
        assert_eq!(ed.outline(), expected, "{name}");
        assert_eq!(
            ed.caret_text_in_parent(),
            (caret_before.into(), "".into()),
            "{name}"
        );
    }
}

#[test]
fn backspace_in_top_level_list_merges_non_first_item_and_lifts_first_item() {
    let top = doc(vec![list(
        "bulletList",
        vec![li(vec![p("A")]), li(vec![p("")]), li(vec![p("C")])],
    )]);
    let mut ed = Ed::new(top);
    ed.select_empty_item();

    assert!(ed.key("Backspace", false));
    assert_eq!(ed.outline(), "ul\n  -\n    A\n  -\n    C\n\n");
    assert_eq!(ed.state.doc().child(0).ty().name(), "bulletList");
    assert_eq!(ed.state.doc().child(0).child_count(), 2);
    assert_eq!(ed.caret_text_in_parent(), ("A".into(), "".into()));

    ed.select("A", None);
    assert!(ed.key("Backspace", false));
    assert_eq!(ed.outline(), "A\nul\n  -\n    C\n\n");
}

#[test]
fn backspace_after_item_ending_with_code_block_does_not_merge_into_code_block() {
    let code_block = json!({
        "type": "codeBlock",
        "content": [{ "type": "text", "text": "code" }]
    });
    let nested = doc(vec![list(
        "bulletList",
        vec![
            li(vec![
                p("1"),
                list(
                    "bulletList",
                    vec![
                        li(vec![p("1.1"), code_block]),
                        li(vec![p("after")]),
                        li(vec![p("1.3")]),
                    ],
                ),
            ]),
            li(vec![p("2")]),
        ],
    )]);
    let mut ed = Ed::new(nested);
    ed.select("after", None);

    assert!(ed.key("Backspace", false));
    assert_eq!(
        ed.outline(),
        "ul\n  -\n    1\n    ul\n      -\n        1.1\n        code\n        after\n      -\n        1.3\n  -\n    2\n\n"
    );
    assert_eq!(ed.caret_text_in_parent(), ("".into(), "after".into()));
}

#[test]
fn handle_backspace_dry_run_with_none_dispatch_reports_true() {
    let wrappers = vec!["bulletList".to_owned(), "orderedList".to_owned()];

    // Non-first item (`item_index > 0`).
    let second_empty = doc(vec![list(
        "bulletList",
        vec![li(vec![
            p("1"),
            list("bulletList", vec![li(vec![p("1.1")]), li(vec![p("")])]),
        ])],
    )]);
    let mut ed = Ed::new(second_empty);
    ed.select_empty_item();
    let before = ed.state.doc().clone();
    let item_ty = ed.state.schema().node_type("listItem").unwrap();
    assert!(super::list_keymap::handle_backspace(
        &ed.state, None, &item_ty, &wrappers
    ));
    assert!(ed.state.doc().eq(&before));

    // Empty first nested item (`item_index == 0`).
    let first_empty = doc(vec![list(
        "bulletList",
        vec![li(vec![
            p("1"),
            list("bulletList", vec![li(vec![p("")]), li(vec![p("1.2")])]),
        ])],
    )]);
    let mut ed = Ed::new(first_empty);
    ed.select_empty_item();
    let before = ed.state.doc().clone();
    let item_ty = ed.state.schema().node_type("listItem").unwrap();
    assert!(super::list_keymap::handle_backspace(
        &ed.state, None, &item_ty, &wrappers
    ));
    assert!(ed.state.doc().eq(&before));
}
