//! The Open dialog: a link to a video, a stream or a playlist.

use std::path::PathBuf;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgba,
};

use super::text_field::TextField;
use super::{CancelUrl, ConfirmUrl, Panel, PlayerView, is_url, media_target, theme};

pub(super) struct OpenDialog {
    link: Entity<TextField>,
}

impl OpenDialog {
    /// What Open would open, if there's enough typed.
    fn target(&self, cx: &gpui::App) -> Option<PathBuf> {
        media_target(self.link.read(cx).text())
    }
}

impl PlayerView {
    /// Opens the Open dialog, with a link from the clipboard filled in.
    pub(super) fn open_url_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        let link_text =
            clipboard.as_deref().map(str::trim).filter(|t| is_url(t)).map(str::to_owned);
        let link = cx.new(|cx| {
            let mut field = TextField::new("https://example.com/stream.m3u8", cx);
            if let Some(text) = link_text {
                field.set_text(text, cx);
            }
            field
        });
        // The Open button follows what's typed.
        cx.observe(&link, |_, _, cx| cx.notify()).detach();
        window.focus(&link.read(cx).focus_handle(cx));
        self.open_dialog = Some(OpenDialog { link });
        self.panel = Panel::None;
        cx.notify();
    }

    pub(super) fn close_url_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_dialog.take().is_some() {
            window.focus(&self.focus);
            cx.notify();
        }
    }

    pub(super) fn confirm_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.open_dialog.as_ref() else { return };
        let Some(target) = dialog.target(cx) else { return };

        self.close_url_dialog(window, cx);
        self.open_paths(vec![target], false, cx);
    }

    pub(super) fn url_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.open_dialog.as_ref()?;
        let ready = dialog.target(cx).is_some();
        let note = "A video link, a live stream (.m3u8), or a playlist of channels (.m3u).";
        let form = div().child(dialog.link.clone());

        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_4()
                .py(px(7.))
                .rounded(px(8.))
                .font_weight(FontWeight::MEDIUM)
                .child(label)
        };
        let open_label = "Open";

        let card = div()
            .id("url-dialog")
            .key_context(super::DIALOG_CONTEXT)
            .on_action(cx.listener(|this, _: &ConfirmUrl, window, cx| this.confirm_url(window, cx)))
            .on_action(
                cx.listener(|this, _: &CancelUrl, window, cx| this.close_url_dialog(window, cx)),
            )
            // Clicks inside stay inside, away from the scrim and the player.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .w(px(460.))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_5()
            .rounded(px(12.))
            .bg(theme::sidebar())
            .border_1()
            .border_color(rgba(0xffffff26))
            .shadow(theme::menu_shadow())
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("Open"))
            .child(div().text_color(theme::text_muted()).child(note))
            .child(form)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("url-cancel", "Cancel")
                            .cursor_pointer()
                            .bg(theme::hover())
                            .hover(|s| s.bg(theme::pressed()))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.close_url_dialog(window, cx)
                                }),
                            ),
                    )
                    .child(
                        button("url-open", open_label)
                            .bg(theme::active())
                            .text_color(theme::on_active())
                            .map(|el| {
                                if ready {
                                    el.cursor_pointer().hover(|s| s.opacity(0.9)).on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.confirm_url(window, cx)
                                        }),
                                    )
                                } else {
                                    el.opacity(0.4)
                                }
                            }),
                    ),
            );

        Some(
            div()
                .id("url-scrim")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .bg(rgba(0x00000099))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_url_dialog(window, cx)
                }))
                .child(card)
                .into_any_element(),
        )
    }
}
