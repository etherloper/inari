//! The window's own title bar. The window is frameless (the video runs to
//! the top edge), so this draws a drag strip across the top and the
//! minimise, maximise and close buttons, which fade with the controls.

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, ElementId, InteractiveElement, IntoElement,
    MouseMoveEvent, ParentElement, Styled, Window, WindowControlArea, div, ease_out_quint,
    linear_color_stop, linear_gradient, prelude::FluentBuilder, px, rgb, rgba,
};

use super::view::icon;
use super::{PlayerView, theme};
use crate::assets::Icon;

const TITLE_BAR_HEIGHT: f32 = 36.0;
const BUTTON_WIDTH: f32 = 46.0;
const SCRIM_HEIGHT: f32 = 110.0;

impl PlayerView {
    /// Room the title bar takes at the top of the window: none in fullscreen,
    /// where it's gone.
    pub(super) fn title_bar_height(window: &Window) -> f32 {
        if window.is_fullscreen() { 0.0 } else { TITLE_BAR_HEIGHT }
    }

    /// `buttons`: whether the window buttons show (they come and go with the
    /// controls). `fade`: the controls' fade, as (from, to, duration), when
    /// they're fading in or out; None when the buttons just stay put.
    /// `scrim`: a shadow along the top edge, so the buttons stay readable
    /// over bright video.
    pub(super) fn title_bar(
        &self,
        window: &Window,
        buttons: bool,
        fade: Option<(f32, f32, std::time::Duration)>,
        scrim: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if window.is_fullscreen() {
            return None;
        }
        let maximized = window.is_maximized();
        let view = cx.entity().downgrade();
        let button = |id: &'static str, glyph: Icon, area: WindowControlArea, danger: bool| {
            let view = view.clone();
            div()
                .id(id)
                .w(px(BUTTON_WIDTH))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(area)
                // Windows runs the button on mouse up only if nothing in the
                // app handled the press, so nothing beneath may see it.
                .block_mouse_except_scroll()
                // That includes the view's own pointer tracking, so keep the
                // controls (and these buttons) up while the pointer is here.
                .on_mouse_move(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.show_controls(cx));
                })
                .hover(move |s| if danger { s.bg(rgb(0xc42b1c)) } else { s.bg(theme::hover()) })
                .child(icon(glyph, 12.))
        };

        let decorations = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .when(scrim, |el| {
                el.child(div().absolute().top_0().left_0().right_0().h(px(SCRIM_HEIGHT)).bg(
                    linear_gradient(
                        180.,
                        linear_color_stop(rgba(0x00000099), 0.),
                        linear_color_stop(rgba(0x00000000), 1.),
                    ),
                ))
            })
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .h(px(TITLE_BAR_HEIGHT))
                    .flex()
                    .child(button("window-min", Icon::WindowMin, WindowControlArea::Min, false))
                    .child(button(
                        "window-max",
                        if maximized { Icon::WindowRestore } else { Icon::WindowMax },
                        WindowControlArea::Max,
                        false,
                    ))
                    .child(button(
                        "window-close",
                        Icon::WindowClose,
                        WindowControlArea::Close,
                        true,
                    )),
            );
        let decorations = match fade {
            Some((from, to, duration)) => decorations
                .with_animation(
                    ElementId::NamedInteger("title-bar-fade".into(), self.controls_generation),
                    Animation::new(duration).with_easing(ease_out_quint()),
                    move |el, delta| el.opacity(from + (to - from) * delta),
                )
                .into_any_element(),
            None => decorations.into_any_element(),
        };

        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(TITLE_BAR_HEIGHT))
                // Dragging anywhere along the top moves the window, and a
                // double-click maximises it, as on a native title bar.
                .child(
                    div()
                        .id("title-bar-drag")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        // Stop short of the buttons. Windows asks which control
                        // area the pointer is in, and GPUI answers with the first
                        // one drawn under it, even beneath a button that blocks
                        // the mouse; a strip running under the buttons would turn
                        // every click on them into a title-bar press.
                        .right(px(if buttons { 3.0 * BUTTON_WIDTH } else { 0.0 }))
                        .window_control_area(WindowControlArea::Drag)
                        // GPUI offers presses here to the app before Windows, and the
                        // player view claims every press it sees (to take focus), which
                        // would stop the drag. Keep it from seeing them.
                        .block_mouse_except_scroll()
                        // Blocking the view also hides pointer moves from it, so wake
                        // the controls here.
                        .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                            this.show_controls(cx);
                        })),
                )
                .when(buttons, |el| el.child(decorations))
                .into_any_element(),
        )
    }
}
