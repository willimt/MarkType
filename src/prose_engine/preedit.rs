//! IME composition (preedit) staging without polluting undo history or saved snapshots.

use super::ProseEngine;
use crate::rich_editor::{model::utf16_len, state::TextSelection};

#[derive(Clone, Debug)]
pub struct Preedit {
    pub from: usize,
    pub to: usize,
    pub text: String,
}

impl ProseEngine {
    /// Stage IME composition text without polluting undo history until committed.
    pub fn set_preedit(&mut self, text: &str) {
        if text.is_empty() {
            self.cancel_preedit();
            return;
        }
        if let Some(prev) = self.preedit.take() {
            let mut tr = self.state.tr();
            tr.set_add_to_history(false);
            let doc_size = tr.doc().content().size();
            let from = prev.from.min(doc_size);
            let to = prev.to.min(doc_size);
            tr.insert_text(text, Some(from), Some(to));
            let new_to = (from + utf16_len(text)).min(tr.doc().content().size());
            let sel = TextSelection::create(tr.doc(), new_to, Some(new_to));
            tr.set_selection(sel);
            if self.apply(tr) {
                self.preedit = Some(Preedit {
                    from,
                    to: new_to,
                    text: text.to_owned(),
                });
            } else {
                self.preedit = Some(prev);
            }
            return;
        }
        // Even a non-history transaction remaps existing undo and redo steps.
        // Keep a cheap immutable snapshot including selection and plugin states.
        let before = self.state.clone();
        let mut tr = self.state.tr();
        tr.set_add_to_history(false);
        tr.insert_text(text, None, None);
        let new_to = tr.selection().to();
        let from = new_to.saturating_sub(utf16_len(text));
        if self.apply(tr) {
            self.preedit = Some(Preedit {
                from,
                to: new_to,
                text: text.to_owned(),
            });
            self.preedit_saved = Some(before);
        }
    }

    /// Commit IME composition text as a single undoable input transaction.
    pub fn commit_preedit(&mut self, text: &str) -> bool {
        if self.preedit.is_some() {
            self.cancel_preedit();
            self.close_history();
        }
        if text.is_empty() {
            return true;
        }
        // The IME has already finalized the candidate. Do not synthesize
        // a second delimiter or re-interpret it as a wrapping shortcut.
        self.insert_text_with_pairs(text, false)
    }

    pub fn cancel_preedit(&mut self) {
        self.preedit = None;
        if let Some(before) = self.preedit_saved.take() {
            self.state = before;
            // A new revision prevents returning stale text. Keep the last verified
            // Markdown as a comparison point for the upcoming IME commit.
            self.revision += 1;
        }
    }
}
