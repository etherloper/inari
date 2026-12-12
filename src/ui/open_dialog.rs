//! The Open dialog: a link (a video, a stream, a playlist) or an Xtream
//! Codes account to sign in to.

use std::path::PathBuf;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, actions,
    div, prelude::FluentBuilder, px, rgba,
};

use super::text_field::TextField;
use super::{CancelUrl, ConfirmUrl, Panel, PlayerView, is_url, media_target, theme};
use crate::assets::Icon;
use crate::xtream::Account;

actions!(open_dialog, [NextField, PrevField]);

pub(super) fn key_bindings() -> Vec<gpui::KeyBinding> {
    let ctx = Some(super::DIALOG_CONTEXT);
    vec![
        gpui::KeyBinding::new("tab", NextField, ctx),
        gpui::KeyBinding::new("shift-tab", PrevField, ctx),
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Link,
    Xtream,
}

pub(super) struct OpenDialog {
    tab: Tab,
    link: Entity<TextField>,
    server: Entity<TextField>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    /// Keep the sign-in for next time.
    remember: bool,
}

impl OpenDialog {
    fn fields(&self) -> Vec<&Entity<TextField>> {
        match self.tab {
            Tab::Link => vec![&self.link],
            Tab::Xtream => vec![&self.server, &self.username, &self.password],
        }
    }

    fn account(&self, cx: &gpui::App) -> Option<Account> {
        Account::new(
            self.server.read(cx).text(),
            self.username.read(cx).text(),
            self.password.read(cx).text(),
        )
    }

    /// Empties the sign-in form, after signing out.
    pub(super) fn clear_account(&self, cx: &mut gpui::App) {
        for field in [&self.server, &self.username, &self.password] {
            field.update(cx, |f, cx| f.set_text("", cx));
        }
    }

    /// What Open would open, if the form is filled in enough.
    fn target(&self, cx: &gpui::App) -> Option<PathBuf> {
        match self.tab {
            Tab::Link => media_target(self.link.read(cx).text()),
            Tab::Xtream => self.account(cx).map(|a| PathBuf::from(a.url())),
        }
    }
}

impl PlayerView {
    /// Opens the Open dialog, with a link from the clipboard filled in, and
    /// the account playing (if any) on the Xtream tab.
    pub(super) fn open_url_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        // The account playing, else the one signed in to last time.
        let account =
            self.tv_source().and_then(Account::from_url).or_else(crate::storage::load_login);
        let field = |placeholder: &'static str, text: Option<String>, cx: &mut Context<Self>| {
            let field = cx.new(|cx| {
                let mut field = TextField::new(placeholder, cx);
                if let Some(text) = text {
                    field.set_text(text, cx);
                }
                field
            });
            // The Open button follows what's typed.
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        let link_text =
            clipboard.as_deref().map(str::trim).filter(|t| is_url(t)).map(str::to_owned);
        let link = field("https://example.com/stream.m3u8", link_text, cx);
        let server =
            field("http://provider.example:8080", account.as_ref().map(|a| a.server.clone()), cx);
        let username = field("Username", account.as_ref().map(|a| a.username.clone()), cx);
        let password = cx.new(|cx| {
            let mut field = TextField::new("Password", cx).masked();
            if let Some(account) = account.as_ref() {
                field.set_text(account.password.clone(), cx);
            }
            field
        });
        cx.observe(&password, |_, _, cx| cx.notify()).detach();
        window.focus(&link.read(cx).focus_handle(cx));
        self.open_dialog =
            Some(OpenDialog { tab: Tab::Link, link, server, username, password, remember: true });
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
        let Some(target) = dialog.target(cx) else {
            // Enter on an unfinished sign-in moves on to the next field.
            if dialog.tab == Tab::Xtream {
                self.step_field(1, window, cx);
            }
            return;
        };
        if dialog.tab == Tab::Xtream {
            self.remember_login = Some(dialog.remember);
        }
        self.close_url_dialog(window, cx);
        self.open_paths(vec![target], false, cx);
    }

    fn set_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.open_dialog.as_mut() else { return };
        dialog.tab = tab;
        // Start where there's something to type.
        let first = dialog
            .fields()
            .into_iter()
            .find(|f| f.read(cx).text().is_empty())
            .or_else(|| dialog.fields().first().copied())
            .cloned();
        if let Some(field) = first {
            window.focus(&field.read(cx).focus_handle(cx));
        }
        cx.notify();
    }

    fn step_field(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.open_dialog.as_ref() else { return };
        let fields = dialog.fields();
        let focused =
            fields.iter().position(|f| f.read(cx).focus_handle(cx).is_focused(window)).unwrap_or(0);
        let next = (focused as isize + delta).rem_euclid(fields.len() as isize) as usize;
        let handle = fields[next].read(cx).focus_handle(cx);
        window.focus(&handle);
    }

    pub(super) fn url_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.open_dialog.as_ref()?;
        let ready = dialog.target(cx).is_some();
        let tab = dialog.tab;

        let tab_button = |id: &'static str, label: &'static str, this_tab: Tab| {
            let selected = tab == this_tab;
            div()
                .id(id)
                .flex_1()
                .py(px(6.))
                .flex()
                .justify_center()
                .rounded(px(7.))
                .cursor_pointer()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .when(selected, |el| el.bg(rgba(0xffffff26)))
                .when(!selected, |el| {
                    el.text_color(theme::text_muted()).hover(|s| s.text_color(theme::text()))
                })
                .child(label)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.set_tab(this_tab, window, cx)),
                )
        };
        let tabs = div()
            .flex()
            .p(px(3.))
            .gap(px(3.))
            .rounded(px(10.))
            .bg(rgba(0xffffff0f))
            .child(tab_button("tab-link", "Link", Tab::Link))
            .child(tab_button("tab-xtream", "Xtream account", Tab::Xtream));

        let labelled = |label: &'static str, field: &Entity<TextField>| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_xs().text_color(theme::text_muted()).child(label))
                .child(field.clone())
        };
        let signed_in = self.signed_in();
        let (note, form) = match tab {
            Tab::Link => (
                "A video link, a live stream (.m3u8), or a playlist of channels (.m3u).",
                div().child(dialog.link.clone()),
            ),
            Tab::Xtream => (
                if signed_in.is_some() {
                    "Sign in to another provider, or sign out of this one."
                } else {
                    "Sign in with the details from your IPTV provider."
                },
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(signed_in.map(|account| {
                        // The account playing, with a way out of it.
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_3()
                            .rounded(px(10.))
                            .bg(rgba(0xffffff0f))
                            .child(super::view::icon(crate::assets::Icon::Tv, 16.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(account.host().to_owned()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child(format!("Signed in as {}", account.username)),
                                    ),
                            )
                            .child(
                                div()
                                    .id("url-sign-out")
                                    .flex_none()
                                    .px_3()
                                    .py(px(5.))
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .bg(theme::hover())
                                    .hover(|s| s.bg(theme::pressed()))
                                    .child("Sign Out")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.sign_out(window, cx);
                                        this.set_tab(Tab::Xtream, window, cx);
                                    })),
                            )
                    }))
                    .child(labelled("Server", &dialog.server))
                    .child(labelled("Username", &dialog.username))
                    .child(labelled("Password", &dialog.password))
                    .child(remember_box(dialog.remember, cx)),
            ),
        };

        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_4()
                .py(px(7.))
                .rounded(px(8.))
                .font_weight(FontWeight::MEDIUM)
                .child(label)
        };
        let open_label = if tab == Tab::Xtream { "Sign In" } else { "Open" };

        let card = div()
            .id("url-dialog")
            .key_context(super::DIALOG_CONTEXT)
            .on_action(cx.listener(|this, _: &ConfirmUrl, window, cx| this.confirm_url(window, cx)))
            .on_action(
                cx.listener(|this, _: &CancelUrl, window, cx| this.close_url_dialog(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &NextField, window, cx| this.step_field(1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PrevField, window, cx| this.step_field(-1, window, cx)),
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
            .child(tabs)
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

/// "Remember sign-in", ticked or not.
fn remember_box(on: bool, cx: &mut Context<PlayerView>) -> impl IntoElement {
    div()
        .id("remember-sign-in")
        .flex()
        .items_center()
        .gap_2()
        .mt_1()
        .cursor_pointer()
        .text_sm()
        .child(
            div()
                .size(px(18.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .border_1()
                .map(|el| {
                    if on {
                        el.bg(theme::active()).border_color(theme::active())
                    } else {
                        el.border_color(rgba(0xffffff66))
                    }
                })
                .when(on, |el| {
                    el.child(
                        gpui::svg()
                            .path(Icon::Check.path())
                            .size(px(13.))
                            .text_color(theme::on_active()),
                    )
                }),
        )
        .child("Remember sign-in")
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(dialog) = this.open_dialog.as_mut() {
                dialog.remember = !dialog.remember;
            }
            cx.notify();
        }))
}
