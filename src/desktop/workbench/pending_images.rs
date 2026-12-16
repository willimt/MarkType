//! Images waiting for insertion have no entry in the recovery journal.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingImageAction {
    Quit,
    Update,
}

impl OverlayKind {
    /// A temporary quit/update confirmation does not close the tool beneath it.
    pub(super) fn underlying(&self) -> &Self {
        if let Self::PendingImages { previous, .. } = self {
            previous
        } else {
            self
        }
    }

    pub(super) fn confirm_pending_images(
        &mut self,
        queued: bool,
        action: PendingImageAction,
    ) -> bool {
        // The destination picker (or its settings form) can be the only owner
        // of a pasted screenshot. Keep it alive while confirming, even on Alt+F4.
        let pending = match self {
            Self::PendingImages { .. } => return true,
            Self::ImageDrop(_) | Self::ImageUploadResult => true,
            Self::S3Config(form) => {
                matches!(form.back(), Self::ImageDrop(_) | Self::ImageUploadResult)
            }
            _ => false,
        };
        if !queued && !pending {
            return false;
        }
        let previous = Box::new(std::mem::replace(self, Self::None));
        *self = Self::PendingImages { action, previous };
        true
    }

    pub(super) fn restore_pending_images(&mut self) -> Option<PendingImageAction> {
        let Self::PendingImages { action, previous } = self else {
            return None;
        };
        let action = *action;
        *self = std::mem::replace(previous.as_mut(), Self::None);
        Some(action)
    }
}

impl Workbench {
    pub(super) fn guard_pending_images(
        &mut self,
        action: PendingImageAction,
        cx: &mut Context<Self>,
    ) -> bool {
        let blocked = self.overlay.confirm_pending_images(
            self.image_drops.has_pending() || self.image_tools.has_pending(),
            action,
        );
        if blocked {
            cx.notify();
        }
        blocked
    }

    fn cancel_image_exit(&mut self, cx: &mut Context<Self>) {
        if self.overlay.restore_pending_images().is_some() {
            cx.notify();
        }
    }

    fn discard_images_and_continue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.overlay.restore_pending_images() else {
            return;
        };
        self.image_drops.discard_pending();
        self.image_tools.discard_pending();
        // Never return to a result dialog after clearing its backing queue.
        match action {
            PendingImageAction::Quit => {
                self.overlay = OverlayKind::None;
                self.request_quit(cx);
            }
            PendingImageAction::Update => {
                self.overlay = OverlayKind::UpdateDialog;
                self.apply_staged_update(false, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn render_pending_images(&self, pal: Palette, cx: &mut Context<Self>) -> UiDialog {
        let lang = self.prefs.language;
        let ent = cx.entity();
        UiDialog::new(
            "pending-images",
            tr(lang, "dialogs.pending_images_title"),
            pal,
        )
        .width(460.0)
        .on_dismiss(move |_, cx| ent.update(cx, |wb, cx| wb.cancel_image_exit(cx)))
        .child(UiInlineNotice::new(
            FeedbackTone::Warning,
            tr(lang, "dialogs.pending_images_message"),
            pal,
        ))
        .footer_action(
            UiButton::new("images-discard", tr(lang, "dialogs.discard_images"), pal)
                .tone(ButtonTone::Danger)
                .on_click(cx.listener(|wb, _, w, cx| wb.discard_images_and_continue(w, cx))),
        )
        .footer_action(
            UiButton::new("images-return", tr(lang, "dialogs.return_to_images"), pal)
                .tone(ButtonTone::Primary)
                .on_click(cx.listener(|wb, _, _, cx| wb.cancel_image_exit(cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn only_pending_images_interrupt_quit() {
        let mut overlay = OverlayKind::None;
        assert!(!overlay.confirm_pending_images(false, PendingImageAction::Quit));
        assert!(overlay.confirm_pending_images(true, PendingImageAction::Quit));
        assert!(Workbench::is_blocking_overlay(&overlay));
        assert!(step_escape_overlay(&mut overlay, &mut None, &mut None));
        assert!(matches!(overlay, OverlayKind::None));
        assert!(!overlay.confirm_pending_images(false, PendingImageAction::Quit));
    }

    #[::core::prelude::v1::test]
    fn exit_confirmation_retains_tool_state() {
        for tool in [
            OverlayKind::Writing,
            OverlayKind::Revisions,
            OverlayKind::Publish,
            OverlayKind::Export,
        ] {
            let mut overlay = tool.clone();
            assert!(overlay.confirm_pending_images(true, PendingImageAction::Quit));
            assert!(overlay.underlying() == &tool);
            assert!(step_escape_overlay(&mut overlay, &mut None, &mut None));
            assert!(overlay == tool);
        }
    }

    #[::core::prelude::v1::test]
    fn repeated_close_preserves_original_prompt_and_action() {
        let mut overlay = OverlayKind::UpdateDialog;
        assert!(overlay.confirm_pending_images(true, PendingImageAction::Update));
        assert!(overlay.confirm_pending_images(true, PendingImageAction::Quit));
        assert!(overlay.restore_pending_images() == Some(PendingImageAction::Update));
        assert!(matches!(overlay, OverlayKind::UpdateDialog));
        assert!(!overlay.confirm_pending_images(false, PendingImageAction::Update));
        assert!(overlay.restore_pending_images().is_none());
    }
}
