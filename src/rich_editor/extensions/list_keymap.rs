//! Tiptap's `ListKeymap`: Backspace, Delete and Tab around list items join
//! paragraphs into items instead of lifting and sinking them as
//! ProseMirror's defaults would. Ported from `@tiptap/extension-list`'s
//! `keymap/`.

use super::{
    helpers::{
        Step, chain, find_parent_node, is_at_end_of_node, is_at_start_of_node, join_item_forward,
    },
    input_rules::undo_input_rule,
};
use crate::rich_editor::{
    commands::{
        BoxCommand, Dispatch, command, is_node_active, join_backward, join_textblock_backward,
        join_textblock_forward, lift, lift_list_item,
    },
    model::{Fragment, Node, NodeType, ResolvedPos},
    state::{EditorState, Selection, TextSelection},
    transform::can_join,
};

/// A list item type and the list types that hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListType {
    /// The item type's name (`listItem`).
    pub item_name: String,
    /// The names of the list types holding it (`bulletList`, `orderedList`).
    pub wrapper_names: Vec<String>,
}

impl ListType {
    /// Items of `item_name` in lists of `wrapper_names`.
    pub fn new(item_name: &str, wrapper_names: &[&str]) -> Self {
        Self {
            item_name: item_name.into(),
            wrapper_names: wrapper_names.iter().map(|&n| n.into()).collect(),
        }
    }
}

/// The options of [`list_keymap`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListKeymapOptions {
    /// The item types and their lists: Tiptap's `listItem` in `bulletList`
    /// and `orderedList`, and `taskItem` in `taskList`, by default.
    pub list_types: Vec<ListType>,
}

impl Default for ListKeymapOptions {
    fn default() -> Self {
        Self {
            list_types: vec![
                ListType::new("listItem", &["bulletList", "orderedList"]),
                ListType::new("taskItem", &["taskList"]),
            ],
        }
    }
}

/// The bindings of Tiptap's `ListKeymap` for the item types `options` names
/// that the schema has: `Backspace` / `Mod-Backspace`, `Delete` /
/// `Mod-Delete` and `Tab`.
pub fn list_keymap(options: &ListKeymapOptions) -> Vec<(String, BoxCommand)> {
    let types = options.list_types.clone();
    let backspace = {
        let types = types.clone();
        command(move |state, mut dispatch| {
            types.iter().any(|list| {
                let Some(item) = state.schema().node_type(&list.item_name) else {
                    return false;
                };
                handle_backspace(state, reborrow(&mut dispatch), &item, &list.wrapper_names)
            })
        })
    };
    let delete = {
        let types = types.clone();
        command(move |state, mut dispatch| {
            types.iter().any(|list| {
                let Some(item) = state.schema().node_type(&list.item_name) else {
                    return false;
                };
                hoist_branching_nested_list(
                    state,
                    reborrow(&mut dispatch),
                    &item,
                    &list.wrapper_names,
                ) || handle_delete(state, reborrow(&mut dispatch), &item)
            })
        })
    };
    let tab = command(move |state, mut dispatch| {
        types.iter().any(|list| {
            let Some(item) = state.schema().node_type(&list.item_name) else {
                return false;
            };
            handle_tab(state, reborrow(&mut dispatch), &item, &list.wrapper_names)
        })
    });
    vec![
        ("Delete".into(), delete.clone()),
        ("Mod-Delete".into(), delete),
        ("Backspace".into(), backspace.clone()),
        ("Mod-Backspace".into(), backspace),
        ("Tab".into(), tab),
    ]
}

fn reborrow<'a>(dispatch: &'a mut Dispatch<'_>) -> Dispatch<'a> {
    match dispatch {
        Some(dispatch) => Some(&mut **dispatch),
        None => None,
    }
}

// Whether the node right before the cursor's textblock is a list of
// `wrappers` (Tiptap's `hasListBefore`).
fn has_list_before(state: &EditorState, wrappers: &[String]) -> bool {
    let anchor = state.selection().anchor();
    let Ok(at) = state.doc().resolve(anchor.saturating_sub(2)) else {
        return false;
    };
    wrappers.iter().any(|w| w == at.parent().ty().name())
}

/// Tiptap's list Backspace: takes back an input rule; at the start of a
/// paragraph right after a list, moves the paragraph into the list's last
/// item and joins it with that item's text; at the start of an item's
/// first child, merges into the previous sibling item when present,
/// deletes an empty first nested item (or empty nested list), and lifts
/// only for non-empty first nested items or first top-level items.
pub fn handle_backspace(
    state: &EditorState,
    mut dispatch: Dispatch<'_>,
    item: &NodeType,
    wrappers: &[String],
) -> bool {
    if undo_input_rule(state, reborrow(&mut dispatch)) {
        return true;
    }
    let selection = state.selection();
    if selection.from() != selection.to() {
        return false;
    }
    if !is_node_active(state, item, None) && has_list_before(state, wrappers) {
        let anchor = selection.resolved_anchor().clone();
        if anchor.depth == 0 {
            return false;
        }
        let Ok(list_pos) = state.doc().resolve(anchor.before(anchor.depth) - 1) else {
            return false;
        };
        let mut last = None;
        list_pos.parent().descendants(&mut |node, pos, _, _| {
            if node.ty() == item {
                last = Some(pos);
            }
            true
        });
        let Some(last) = last else {
            return false;
        };
        let Ok(last_item) = state
            .doc()
            .resolve(list_pos.start(list_pos.depth) + last + 1)
        else {
            return false;
        };
        let target = last_item.end(last_item.depth);
        let block = anchor.parent().clone();
        let (before, after) = (anchor.before(anchor.depth), anchor.after(anchor.depth));
        let move_in = move |state: &EditorState, dispatch: Dispatch<'_>| {
            let mut tr = state.tr();
            if tr.delete(before, after).is_err()
                || tr.insert(target, Fragment::from(block.clone())).is_err()
            {
                return false;
            }
            tr.set_selection(TextSelection::create(tr.doc(), target + 1, None));
            if let Some(dispatch) = dispatch {
                dispatch(tr);
            }
            true
        };
        let join = |state: &EditorState, dispatch: Dispatch<'_>| {
            join_textblock_backward(state, dispatch);
            true
        };
        return chain(state, dispatch, &[&move_in, &join]);
    }
    if !is_node_active(state, item, None) || !is_at_start_of_node(state) {
        return false;
    }
    let from = selection.resolved_from();
    if from.depth < 2 {
        return false;
    }
    let item_depth = from.depth - 1;
    let list_depth = item_depth - 1;
    if from.node(item_depth).ty() != item || from.index(item_depth) != 0 {
        return false;
    }
    let item_index = from.index(list_depth);
    if item_index > 0 {
        return join_list_item_backward(state, dispatch, item, from, item_depth, list_depth);
    }
    let is_nested = list_depth >= 2
        && (from.node(list_depth - 1).ty() == item
            || from.node(list_depth - 2).ty().is_in_group("list"));
    if is_nested && from.parent().content().size() == 0 {
        return delete_empty_first_nested_item(state, dispatch, from, item_depth, list_depth);
    }
    lift_list_item(item.clone())(state, dispatch)
}

// Walks down `last_child()` from `node` (whose content ends at `content_end`)
// to find the trailing textblock and the position at the end of its content.
fn trailing_textblock(node: &Node, content_end: usize) -> Option<(usize, Node)> {
    let mut cur = node.clone();
    let mut end_pos = content_end;
    while !cur.is_textblock() {
        if cur.ty().spec().isolating {
            return None;
        }
        let last = cur.last_child()?.clone();
        if last.is_leaf() && !last.is_textblock() {
            return None;
        }
        end_pos = end_pos.checked_sub(1)?;
        cur = last;
    }
    Some((end_pos, cur))
}

// Merges a non-first list item backward into its previous sibling item without
// disturbing subsequent sibling items in the same list.
fn join_list_item_backward(
    state: &EditorState,
    dispatch: Dispatch<'_>,
    item: &NodeType,
    from: &ResolvedPos,
    item_depth: usize,
    list_depth: usize,
) -> bool {
    let list_node = from.node(list_depth);
    let item_index = from.index(list_depth);
    let prev_item = list_node.child(item_index - 1);
    let cur_item = from.node(item_depth);
    if prev_item.ty() != item {
        return false;
    }
    let item_from = from.before(item_depth);
    let item_to = from.after(item_depth);
    let prev_item_end = item_from - 1;
    let cur_first_content = from.parent().content();
    let cur_rest: Vec<Node> = (1..cur_item.child_count())
        .map(|i| cur_item.child(i).clone())
        .collect();
    let trailing = trailing_textblock(prev_item, prev_item_end);
    let can_merge_inline = trailing.as_ref().is_some_and(|(_, tb)| {
        !tb.ty().spec().code
            && (cur_first_content.size() == 0
                || tb.can_replace(
                    tb.child_count(),
                    tb.child_count(),
                    cur_first_content,
                    0,
                    cur_first_content.child_count(),
                ))
    });
    let mut tr = state.tr();
    if can_merge_inline {
        let (prev_text_end, _) = trailing.unwrap();
        if tr.delete(item_from, item_to).is_err() {
            return false;
        }
        if cur_first_content.size() > 0
            && tr.insert(prev_text_end, cur_first_content.clone()).is_err()
        {
            return false;
        }
        if !cur_rest.is_empty() {
            let insert_rest_at = tr.mapping.map(prev_item_end, 1);
            if tr.insert(insert_rest_at, Fragment::from(cur_rest)).is_err() {
                return false;
            }
            if let Ok(join_at) = tr.doc().resolve(insert_rest_at)
                && can_join(tr.doc(), join_at.pos)
                && let (Some(before), Some(after)) = (join_at.node_before(), join_at.node_after())
                && before.ty() == after.ty()
                && before.ty().is_in_group("list")
            {
                let _ = tr.join(join_at.pos, 1);
            }
        }
        tr.set_selection(TextSelection::create(tr.doc(), prev_text_end, None));
    } else if cur_first_content.size() == 0 {
        if tr.delete(item_from, item_to).is_err() {
            return false;
        }
        if !cur_rest.is_empty() {
            if tr.insert(prev_item_end, Fragment::from(cur_rest)).is_err() {
                return false;
            }
            if let Ok(join_at) = tr.doc().resolve(prev_item_end)
                && can_join(tr.doc(), join_at.pos)
                && let (Some(before), Some(after)) = (join_at.node_before(), join_at.node_after())
                && before.ty() == after.ty()
                && before.ty().is_in_group("list")
            {
                let _ = tr.join(join_at.pos, 1);
            }
        }
        if let Ok(at) = tr.doc().resolve(prev_item_end) {
            tr.set_selection(Selection::near(&at, -1));
        }
    } else {
        if !can_join(state.doc(), item_from) || tr.join(item_from, 1).is_err() {
            return false;
        }
        tr.set_selection(TextSelection::create(tr.doc(), item_from, None));
    }
    tr.scroll_into_view();
    if let Some(dispatch) = dispatch {
        dispatch(tr);
    }
    true
}

// Deletes an empty first item of a nested list (removing the nested list when
// it was the sole item, or hoisting a single child sublist) without hijacking
// subsequent sibling items into it.
fn delete_empty_first_nested_item(
    state: &EditorState,
    dispatch: Dispatch<'_>,
    from: &ResolvedPos,
    item_depth: usize,
    list_depth: usize,
) -> bool {
    let list_node = from.node(list_depth);
    let cur_item = from.node(item_depth);
    let item_from = from.before(item_depth);
    let item_to = from.after(item_depth);
    let list_from = from.before(list_depth);
    let list_to = from.after(list_depth);
    let mut tr = state.tr();
    if cur_item.child_count() == 1 {
        let deleted = if list_node.child_count() > 1 {
            tr.delete(item_from, item_to)
        } else {
            tr.delete(list_from, list_to)
        };
        if deleted.is_err() {
            return false;
        }
        if let Ok(at) = tr.doc().resolve(list_from) {
            tr.set_selection(Selection::near(&at, -1));
        }
    } else if cur_item.child_count() == 2
        && (cur_item.child(1).ty().is_in_group("list") || cur_item.child(1).ty() == list_node.ty())
        && cur_item.child(1).child_count() > 0
        && list_node.can_replace(
            0,
            1,
            cur_item.child(1).content(),
            0,
            cur_item.child(1).child_count(),
        )
    {
        if tr
            .replace_with(item_from, item_to, cur_item.child(1).content().clone())
            .is_err()
        {
            return false;
        }
        if let Ok(at) = tr.doc().resolve(list_from) {
            tr.set_selection(Selection::near(&at, -1));
        }
    } else if cur_item.child_count() > 1 && cur_item.child(1).ty() == from.parent().ty() {
        let para_from = from.before(from.depth);
        if tr.delete(para_from, from.after(from.depth)).is_err() {
            return false;
        }
        tr.set_selection(TextSelection::create(tr.doc(), para_from + 1, None));
    } else {
        return false;
    }
    tr.scroll_into_view();
    if let Some(dispatch) = dispatch {
        dispatch(tr);
    }
    true
}

// The cursor's innermost item of `item` and the position `depth` levels
// out of the cursor (Tiptap's `findListItemPos`).
fn find_list_item_pos(state: &EditorState, item: &NodeType) -> Option<(usize, usize)> {
    let from = state.selection().resolved_from();
    let found = find_parent_node(from, |n| n.ty() == item)?;
    if found.depth == 0 {
        return None;
    }
    Some((from.pos - (from.depth - found.depth), found.depth))
}

// The depth of the innermost item of `item` around the position four after
// the cursor's item position (Tiptap's `getNextListDepth`), 0 for none.
fn next_list_depth(state: &EditorState, item: &NodeType) -> Option<usize> {
    let (pos, _) = find_list_item_pos(state, item)?;
    let at: ResolvedPos = state.doc().resolve(pos + 4).ok()?;
    let depth = (1..=at.depth.min(20))
        .rev()
        .find(|&d| at.node(d).ty() == item)
        .unwrap_or(0);
    (depth > 0).then_some(depth)
}

/// Hoists all list items from a branching nested list immediately after
/// the cursor into the parent list (Tiptap's `hoistBranchingNestedList`).
pub(crate) fn hoist_branching_nested_list(
    state: &EditorState,
    dispatch: Dispatch<'_>,
    item: &NodeType,
    wrappers: &[String],
) -> bool {
    let selection = state.selection();
    if !selection.empty() {
        return false;
    }
    let from = selection.resolved_from();
    if !from.parent().is_textblock() || from.parent_offset != from.parent().content().size() {
        return false;
    }
    let Some(list_item_depth) = (1..=from.depth)
        .rev()
        .find(|&depth| from.node(depth).ty() == item)
    else {
        return false;
    };
    let list_item = from.node(list_item_depth);
    let index_in_list_item = from.index(list_item_depth);
    if index_in_list_item + 1 >= list_item.child_count() {
        return false;
    }
    let next_child = list_item.child(index_in_list_item + 1);
    if !wrappers.iter().any(|w| w == next_child.ty().name()) {
        return false;
    }
    let has_branching = next_child
        .content()
        .iter()
        .any(|child| child.ty() == item && child.child_count() > 1);
    if !has_branching {
        return false;
    }
    let nested_list_pos = from.after(from.depth);
    let Ok(after_resolved) = state.doc().resolve(nested_list_pos) else {
        return false;
    };
    let Some(node_after) = after_resolved.node_after() else {
        return false;
    };
    if !wrappers.iter().any(|w| w == node_after.ty().name()) {
        return false;
    }
    let items: Vec<_> = node_after.content().iter().cloned().collect();
    if items.is_empty() {
        return false;
    }
    let insert_pos = from.after(list_item_depth);
    if let Some(dispatch) = dispatch {
        let mut tr = state.tr();
        if tr
            .delete(nested_list_pos, nested_list_pos + node_after.node_size())
            .is_err()
        {
            return false;
        }
        let mapped_insert_pos = tr.mapping.map(insert_pos, 1);
        if tr.insert(mapped_insert_pos, Fragment::from(items)).is_err() {
            return false;
        }
        let mapped_sel = selection.map(tr.doc(), &tr.mapping);
        tr.set_selection(mapped_sel);
        dispatch(tr);
    }
    true
}

/// Tiptap's list Delete: at the end of an item, joins the item after it
/// (a branching nested list is hoisted into the parent list; a shallow
/// nested list's first item is lifted and joined, a shallower one's text
/// joined).
pub fn handle_delete(state: &EditorState, mut dispatch: Dispatch<'_>, item: &NodeType) -> bool {
    let list_wrappers: Vec<String> = state
        .schema()
        .node_types()
        .into_iter()
        .filter(|ty| ty.is_in_group("list"))
        .map(|ty| ty.name().to_owned())
        .collect();
    if hoist_branching_nested_list(state, reborrow(&mut dispatch), item, &list_wrappers) {
        return true;
    }
    if !is_node_active(state, item, None)
        || !is_at_end_of_node(state, item)
        || !state.selection().empty()
    {
        return false;
    }
    let (Some(next), Some((_, depth))) = (
        next_list_depth(state, item),
        find_list_item_pos(state, item),
    ) else {
        return join_item_forward(state, dispatch);
    };
    if next > depth {
        let to = state.selection().from() + 4;
        let item = item.clone();
        let focus = move |state: &EditorState, dispatch: Dispatch<'_>| {
            let Ok(at) = state.doc().resolve(to) else {
                return false;
            };
            if let Some(dispatch) = dispatch {
                let mut tr = state.tr();
                tr.set_selection(Selection::near(&at, 1));
                dispatch(tr);
            }
            true
        };
        let lift_item = move |state: &EditorState, dispatch: Dispatch<'_>| {
            is_node_active(state, &item, None) && lift(state, dispatch)
        };
        let steps: [Step<'_>; 3] = [&focus, &lift_item, &join_backward];
        return chain(state, dispatch, &steps);
    }
    if next < depth {
        return join_textblock_forward(state, dispatch);
    }
    join_item_forward(state, dispatch)
}

/// Tiptap's list Tab: at the start of a textblock right after a list (and
/// not in an item), moves the block into the list's last item.
pub fn handle_tab(
    state: &EditorState,
    dispatch: Dispatch<'_>,
    item: &NodeType,
    wrappers: &[String],
) -> bool {
    let selection = state.selection();
    if !selection.empty() {
        return false;
    }
    let from = selection.resolved_from();
    if from.parent_offset != 0 || !from.parent().is_textblock() || from.depth == 0 {
        return false;
    }
    if is_node_active(state, item, None) {
        return false;
    }
    let index = from.index(from.depth - 1);
    if index == 0 {
        return false;
    }
    let previous = from.node(from.depth - 1).child(index - 1);
    if !wrappers.iter().any(|w| w == previous.ty().name()) {
        return false;
    }
    let Some(last) = previous.last_child() else {
        return false;
    };
    if last.ty() != item {
        return false;
    }
    let block = from.parent().clone();
    if !last.can_replace(
        last.child_count(),
        last.child_count(),
        &Fragment::from(block.clone()),
        0,
        1,
    ) {
        return false;
    }
    let (start, end) = (from.before(from.depth), from.after(from.depth));
    let inside = start - 2;
    if let Some(dispatch) = dispatch {
        let mut tr = state.tr();
        if tr.delete(start, end).is_err() || tr.insert(inside, Fragment::from(block)).is_err() {
            return false;
        }
        tr.set_selection(TextSelection::create(tr.doc(), inside + 1, None));
        tr.scroll_into_view();
        dispatch(tr);
    }
    true
}
