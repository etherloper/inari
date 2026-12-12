//! The programme guide as a TV-style grid over the player: channels down
//! the side, time across the top, a block per programme, and a line at
//! the current time. A search finds channels and programmes; a menu picks
//! the category; a panel slides in with a programme's details.
//!
//! Only the rows on screen are built (a uniform list), and each row only
//! the stretch of time on screen, so guides of thousands of channels over
//! several days stay quick. Moving through time shifts `start` rather than
//! scrolling a very wide canvas.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Animation, AnimationExt as _, AnyElement, AppContext as _, ClickEvent, Context, ElementId,
    Entity, FocusHandle, Focusable as _, FontWeight, InteractiveElement, IntoElement, KeyBinding,
    MouseButton, ParentElement, ScrollDelta, ScrollHandle, ScrollStrategy, ScrollWheelEvent,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, actions, deferred, div,
    ease_out_quint, prelude::FluentBuilder, px, relative, rgba, uniform_list,
};

use super::{Filter, GuideState, channel_logo};
use crate::assets::Icon;
use crate::epg::{self, Programme};
use crate::iptv::Channel;
use crate::ui::scrollbar::scrollbar;
use crate::ui::text_field::TextField;
use crate::ui::view::{icon, icon_button};
use crate::ui::{PlayerView, theme};

actions!(
    guide,
    [
        CloseGuide,
        GuideEarlier,
        GuideLater,
        GuideNow,
        GuideUp,
        GuideDown,
        GuideEnter,
        FocusSearch,
        LeaveSearch,
        CloseGroups,
        PickGroup
    ]
);

const CONTEXT: &str = "Guide";
const SEARCH_CONTEXT: &str = "GuideSearch";
const GROUPS_CONTEXT: &str = "GuideGroups";

pub(in crate::ui) fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some(CONTEXT);
    vec![
        KeyBinding::new("escape", CloseGuide, ctx),
        KeyBinding::new("tab", CloseGuide, ctx),
        KeyBinding::new("left", GuideEarlier, ctx),
        KeyBinding::new("right", GuideLater, ctx),
        KeyBinding::new("home", GuideNow, ctx),
        KeyBinding::new("up", GuideUp, ctx),
        KeyBinding::new("down", GuideDown, ctx),
        KeyBinding::new("enter", GuideEnter, ctx),
        KeyBinding::new("secondary-f", FocusSearch, ctx),
        KeyBinding::new("escape", LeaveSearch, Some(SEARCH_CONTEXT)),
        KeyBinding::new("enter", LeaveSearch, Some(SEARCH_CONTEXT)),
        KeyBinding::new("escape", CloseGroups, Some(GROUPS_CONTEXT)),
        KeyBinding::new("enter", PickGroup, Some(GROUPS_CONTEXT)),
    ]
}

const CHANNEL_COLUMN: f32 = 240.0;
const ROW_HEIGHT: f32 = 64.0;
const HEADER_HEIGHT: f32 = 32.0;
/// Pixels per hour of programmes.
const HOUR_WIDTH: f32 = 320.0;
const SIDE_PADDING: f32 = 16.0;
const DETAILS_WIDTH: f32 = 400.0;
/// A row of the category menu, and the most of its list shown at once.
const GROUP_ROW: f32 = 36.0;
const GROUP_LIST_HEIGHT: f32 = 360.0;
const DETAILS_SLIDE: std::time::Duration = std::time::Duration::from_millis(260);
/// How far the arrow keys and buttons move through time.
const STEP: i64 = 30 * 60;

/// The earliest the guide goes back to: the start of the half hour
/// before now, so what's on now is always there.
fn earliest() -> i64 {
    start_before(epg::now())
}

fn seconds_per_pixel() -> f32 {
    3600.0 / HOUR_WIDTH
}

/// Half an hour before `time`, on the half hour: a little of what's on is
/// already behind the left edge, so it reads as running.
fn start_before(time: i64) -> i64 {
    let offset = epg::local_offset(time);
    let local = time + offset;
    local - local.rem_euclid(STEP) - STEP - offset
}

/// "1 h 5 min", "35 min".
fn span(seconds: i64) -> String {
    let minutes = (seconds.max(0) + 59) / 60;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn matches(p: &Programme, query: &str) -> bool {
    p.title.to_lowercase().contains(query)
        || p.subtitle.as_deref().is_some_and(|s| s.to_lowercase().contains(query))
}

/// What the rows were last worked out for.
#[derive(Clone, PartialEq)]
struct RowsKey {
    query: String,
    filter: Filter,
    layout: u64,
    guide: usize,
}

pub(in crate::ui) struct Grid {
    /// The time at the left edge, in Unix seconds.
    start: i64,
    scroll: UniformListScrollHandle,
    /// The programme open in the details, as (channel, start).
    selected: Option<(usize, i64)>,
    /// The channel the arrow keys are on, by index.
    cursor: Option<usize>,
    groups_open: bool,
    /// When a press outside the menu last closed it.
    groups_closed_at: Option<std::time::Instant>,
    focus: FocusHandle,
    search: Entity<TextField>,
    group_search: Entity<TextField>,
    groups_scroll: UniformListScrollHandle,
    details_scroll: ScrollHandle,
    /// Leftover sideways scrolling, in pixels, below a minute's worth.
    scroll_rest: f32,
    rows: RefCell<Option<(RowsKey, Rc<Vec<usize>>)>>,
}

impl Grid {
    pub(in crate::ui) fn scroll_to_top(&mut self) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Scrolls just enough to show a row, as arrow keys in a list do.
    fn reveal_row(&self, row: usize) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let view = handle.bounds().size.height / px(1.);
        let top = -handle.offset().y / px(1.);
        let row_top = row as f32 * ROW_HEIGHT;
        if row_top < top {
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
        } else if row_top + ROW_HEIGHT > top + view {
            self.scroll.scroll_to_item(row, ScrollStrategy::Bottom);
        }
    }

    fn query(&self, cx: &gpui::App) -> String {
        self.search.read(cx).text().trim().to_lowercase()
    }
}

impl PlayerView {
    pub(in crate::ui) fn guide_open(&self) -> bool {
        self.tv.as_ref().is_some_and(|tv| tv.grid.is_some())
    }

    pub(in crate::ui) fn toggle_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.guide_open() {
            return self.close_guide(window, cx);
        }
        if self.tv.is_none() {
            return;
        }
        let field = |placeholder: &'static str, cx: &mut Context<Self>| {
            let field = cx.new(|cx| TextField::new(placeholder, cx));
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        let search = field("Search channels and programmes", cx);
        let group_search = field("Find a category", cx);
        let focus = cx.focus_handle();
        window.focus(&focus);
        let grid = Grid {
            start: start_before(epg::now()),
            scroll: UniformListScrollHandle::new(),
            selected: None,
            cursor: None,
            groups_open: false,
            groups_closed_at: None,
            focus,
            search,
            group_search,
            groups_scroll: UniformListScrollHandle::new(),
            details_scroll: ScrollHandle::new(),
            scroll_rest: 0.0,
            rows: RefCell::new(None),
        };
        let Some(tv) = self.tv.as_mut() else { return };
        tv.grid = Some(grid);
        let current = tv.current;
        if let Some(grid) = tv.grid.as_mut() {
            grid.cursor = Some(current);
        }
        let rows = self.grid_rows(cx);
        if let Some(row) = rows.iter().position(|&i| i == current)
            && let Some(grid) = self.tv.as_ref().and_then(|tv| tv.grid.as_ref())
        {
            grid.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        self.panel = crate::ui::Panel::None;
        cx.notify();
    }

    fn close_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tv) = self.tv.as_mut()
            && tv.grid.take().is_some()
        {
            window.focus(&self.focus);
            cx.notify();
        }
    }

    fn grid_mut(&mut self) -> Option<&mut Grid> {
        self.tv.as_mut().and_then(|tv| tv.grid.as_mut())
    }

    fn shift_guide(&mut self, seconds: i64, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid_mut() {
            let earliest = earliest();
            grid.start = (grid.start + seconds).max(earliest);
            if grid.start == earliest {
                // Against the edge: no leftover to work off before
                // scrolling the other way responds.
                grid.scroll_rest = grid.scroll_rest.max(0.0);
            }
            cx.notify();
        }
    }

    fn guide_to(&mut self, start: i64, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid_mut() {
            grid.start = start.max(earliest());
            cx.notify();
        }
    }

    fn on_guide_scroll(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        // Sideways: a trackpad, a tilting wheel, or Shift with a wheel.
        let dx = match event.delta {
            ScrollDelta::Lines(lines) => lines.x * 40.0,
            ScrollDelta::Pixels(pixels) => pixels.x / px(1.),
        };
        if dx == 0.0 {
            return;
        }
        let Some(grid) = self.grid_mut() else { return };
        grid.scroll_rest -= dx;
        let seconds = (grid.scroll_rest * seconds_per_pixel() / 60.0).trunc() as i64 * 60;
        if seconds != 0 {
            grid.scroll_rest -= seconds as f32 / seconds_per_pixel();
            self.shift_guide(seconds, cx);
        }
    }

    /// The channels in the guide, by index: the category, the search
    /// (a channel's name, or any of its programmes), and only those with
    /// programmes when that's on. Kept until one of those changes.
    fn grid_rows(&self, cx: &gpui::App) -> Rc<Vec<usize>> {
        let Some(tv) = self.tv.as_ref() else { return Rc::default() };
        let Some(grid) = tv.grid.as_ref() else { return Rc::default() };
        let guide = tv.guide();
        let key = RowsKey {
            query: grid.query(cx),
            filter: tv.filter.clone(),
            layout: tv.layout.revision,
            guide: guide.map_or(0, |g| g as *const _ as usize),
        };
        if let Some((cached, rows)) = grid.rows.borrow().as_ref()
            && *cached == key
        {
            return rows.clone();
        }
        let now = epg::now();
        let query = key.query.as_str();
        let mut rows = tv.filtered();
        if !query.is_empty() {
            rows.retain(|&i| {
                let c = &tv.list.channels[i];
                let schedule = guide.map_or(&[][..], |g| g.schedule(c));
                c.name.to_lowercase().contains(query)
                    || schedule.iter().any(|p| p.stop > now && matches(p, query))
            });
        }
        let rows = Rc::new(rows);
        *grid.rows.borrow_mut() = Some((key, rows.clone()));
        rows
    }

    fn watch_from_guide(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_guide(window, cx);
        self.play_channel(index, cx);
    }

    fn select_programme(&mut self, pick: Option<(usize, i64)>, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid_mut() {
            grid.selected = pick;
            if let Some((channel, _)) = pick {
                grid.cursor = Some(channel);
            }
            grid.details_scroll.set_offset(gpui::point(px(0.), px(0.)));
        }
        cx.notify();
    }

    /// The programme on a channel at the guide's time: now, or the left
    /// edge when that's later. Else the next one.
    fn programme_at(&self, index: usize) -> Option<i64> {
        let tv = self.tv.as_ref()?;
        let grid = tv.grid.as_ref()?;
        let channel = tv.list.channels.get(index)?;
        let schedule = tv.guide()?.schedule(channel);
        let time = epg::now().max(grid.start);
        let at = schedule.partition_point(|p| p.stop <= time);
        schedule.get(at).map(|p| p.start)
    }

    /// Up or down a channel. With a programme's details open, they follow
    /// to the same time on the new channel.
    fn move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = self.grid_rows(cx);
        if rows.is_empty() {
            return;
        }
        let Some(grid) = self.tv.as_ref().and_then(|tv| tv.grid.as_ref()) else { return };
        let row = match grid.cursor.and_then(|c| rows.iter().position(|&i| i == c)) {
            Some(row) => (row as isize + delta).clamp(0, rows.len() as isize - 1) as usize,
            None => 0,
        };
        let index = rows[row];
        let details_open = grid.selected.is_some();
        let pick = details_open.then(|| self.programme_at(index).map(|start| (index, start)));
        let Some(grid) = self.grid_mut() else { return };
        grid.cursor = Some(index);
        if let Some(pick) = pick {
            grid.selected = pick;
            grid.details_scroll.set_offset(gpui::point(px(0.), px(0.)));
        }
        grid.reveal_row(row);
        cx.notify();
    }

    /// Enter: a channel's programme details, and from them, watching it.
    fn guide_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.tv.as_ref().and_then(|tv| tv.grid.as_ref()) else { return };
        let Some(index) = grid.cursor else { return };
        if grid.selected.is_some_and(|(channel, _)| channel == index) {
            return self.watch_from_guide(index, window, cx);
        }
        match self.programme_at(index) {
            Some(start) => self.select_programme(Some((index, start)), cx),
            // Nothing to show about it: just watch it.
            None => self.watch_from_guide(index, window, cx),
        }
    }

    pub(in crate::ui) fn guide_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = self.grid_rows(cx);
        let tv = self.tv.as_ref()?;
        let grid = tv.grid.as_ref()?;
        let now = epg::now();
        let start = grid.start;
        let viewport = window.viewport_size();
        let strip = (viewport.width / px(1.) - CHANNEL_COLUMN - SIDE_PADDING * 2.0).max(120.0);
        let end = start + (strip * seconds_per_pixel()) as i64;
        let focus = grid.focus.clone();
        let scroll = grid.scroll.clone();
        let rows_scroll = grid.scroll.0.borrow().base_handle.clone();
        let selected = grid.selected;
        let query: Rc<str> = grid.query(cx).into();
        let status = match &tv.guide {
            GuideState::None => Some("This playlist doesn't come with a guide.".to_owned()),
            GuideState::Loading => Some("Loading the guide…".to_owned()),
            GuideState::Failed(err) => Some(format!("The guide couldn't be loaded: {err}")),
            GuideState::Ready(_) => None,
        };
        let row_count = rows.len();
        let top = Self::title_bar_height(window);

        let header = self.guide_header(start, now, row_count, cx);
        let timeline = timeline(start, end);
        let list = {
            let query = query.clone();
            uniform_list(
                "guide-rows",
                row_count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|r| rows.get(r).copied())
                        .map(|index| this.guide_row(index, start, end, now, selected, &query, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(scroll)
            .size_full()
            .map(|mut list| {
                // Sideways scrolling moves through time (on the body),
                // not down the list as well.
                list.style().restrict_scroll_to_axis = Some(true);
                list
            })
        };

        // The current time, down the grid from just under the times.
        let now_line = (now >= start && now < end).then(|| {
            let x = SIDE_PADDING + CHANNEL_COLUMN + (now - start) as f32 / seconds_per_pixel();
            div()
                .absolute()
                .top(px(HEADER_HEIGHT))
                .bottom_0()
                .left(px(x - 1.0))
                .w(px(2.))
                .bg(theme::text())
                .child(
                    div()
                        .absolute()
                        .top(px(-3.))
                        .left(px(-3.))
                        .size(px(8.))
                        .rounded_full()
                        .bg(theme::text()),
                )
        });

        let empty = match (&status, row_count) {
            (Some(status), _) => Some(status.clone()),
            (None, 0) if !query.is_empty() => {
                Some(format!("Nothing matches \u{201c}{query}\u{201d}."))
            }
            (None, 0) => Some("No channels.".to_owned()),
            _ => None,
        };
        let body = div()
            .id("guide-body")
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px(px(SIDE_PADDING))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                this.on_guide_scroll(e, cx);
                // Not the player's: the wheel mustn't change the volume.
                cx.stop_propagation();
            }))
            .child(timeline)
            .map(|el| match empty {
                Some(note) => el.child(empty_note(note)),
                None => el.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(list)
                        .child(scrollbar("guide-rows-bar", rows_scroll)),
                ),
            })
            .children(now_line.filter(|_| status.is_none()))
            .children(
                selected.and_then(|(index, start)| self.guide_details(index, start, now, cx)),
            );

        Some(
            div()
                .id("guide")
                .key_context(CONTEXT)
                .track_focus(&focus)
                .on_action(cx.listener(|this, _: &CloseGuide, window, cx| {
                    // Esc closes what's on top first.
                    let details = this
                        .tv
                        .as_ref()
                        .and_then(|tv| tv.grid.as_ref())
                        .is_some_and(|g| g.selected.is_some());
                    if details {
                        this.select_programme(None, cx);
                    } else {
                        this.close_guide(window, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &GuideEarlier, _, cx| this.shift_guide(-STEP, cx)))
                .on_action(cx.listener(|this, _: &GuideLater, _, cx| this.shift_guide(STEP, cx)))
                .on_action(cx.listener(|this, _: &GuideUp, _, cx| this.move_cursor(-1, cx)))
                .on_action(cx.listener(|this, _: &GuideDown, _, cx| this.move_cursor(1, cx)))
                .on_action(
                    cx.listener(|this, _: &GuideEnter, window, cx| this.guide_enter(window, cx)),
                )
                .on_action(cx.listener(|this, _: &GuideNow, _, cx| {
                    this.guide_to(start_before(epg::now()), cx)
                }))
                .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                    if let Some(grid) = this.tv.as_ref().and_then(|tv| tv.grid.as_ref()) {
                        window.focus(&grid.search.read(cx).focus_handle(cx));
                    }
                }))
                .occlude()
                .absolute()
                .inset_0()
                .pt(px(top))
                .bg(rgba(0x0b0b0cf7))
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(header)
                .child(body)
                .into_any_element(),
        )
    }

    fn guide_header(
        &self,
        start: i64,
        now: i64,
        shown: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tv) = self.tv.as_ref() else { return div().into_any_element() };
        let Some(grid) = tv.grid.as_ref() else { return div().into_any_element() };
        let day = epg::day_label(epg::local_day(start.max(now - 3600)), epg::local_day(now));
        let total = tv.list.channels.len();
        let count = if shown == total {
            format!("{total} channels")
        } else {
            format!("{shown} of {total} channels")
        };
        let group_label = tv.filter.label("All categories");
        let has_groups = tv.has_choices();
        let groups_open = grid.groups_open;
        let search = grid.search.clone();
        let searching = !search.read(cx).text().is_empty();

        // GPUI allows one hover style per element, so a chip that's on
        // gets its look here rather than on top.
        let chip = |id: &'static str, on: bool| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(34.))
                .px_3()
                .rounded(px(8.))
                .cursor_pointer()
                .text_sm()
                .map(|el| {
                    if on {
                        el.bg(theme::active())
                            .text_color(theme::on_active())
                            .hover(|s| s.opacity(0.9))
                    } else {
                        el.bg(theme::hover()).hover(|s| s.bg(theme::pressed()))
                    }
                })
        };

        let search_box = div()
            .key_context(SEARCH_CONTEXT)
            .on_action(cx.listener(|this, _: &LeaveSearch, window, cx| {
                if let Some(grid) = this.tv.as_ref().and_then(|tv| tv.grid.as_ref()) {
                    window.focus(&grid.focus.clone());
                }
                cx.notify();
            }))
            .relative()
            .w(px(300.))
            .flex_none()
            .child(search)
            .when(!searching, |el| {
                el.child(
                    div()
                        .absolute()
                        .right(px(12.))
                        .top(px(12.))
                        .opacity(0.5)
                        .child(icon(Icon::Search, 16.)),
                )
            })
            .when(searching, |el| {
                el.child(div().absolute().right(px(4.)).top(px(4.)).child(
                    icon_button("guide-search-clear", Icon::Close, 12.).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(grid) = this.tv.as_ref().and_then(|tv| tv.grid.as_ref()) {
                                grid.search.update(cx, |f, cx| f.set_text("", cx));
                            }
                        },
                    )),
                ))
            });

        let groups = has_groups.then(|| {
            div()
                .relative()
                .flex_none()
                .child(
                    chip("guide-groups", false)
                        .max_w(px(240.))
                        .child(icon(Icon::Playlist, 14.))
                        .child(div().truncate().child(group_label))
                        .child(icon(Icon::ChevronRight, 12.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let Some(grid) = this.grid_mut() else { return };
                            // The press that lands here has just closed the
                            // menu (it was outside it): leave it closed.
                            if grid.groups_closed_at.take().is_some_and(|at| {
                                at.elapsed() < std::time::Duration::from_millis(400)
                            }) {
                                return;
                            }
                            grid.groups_open = !grid.groups_open;
                            if grid.groups_open {
                                let field = grid.group_search.clone();
                                field.update(cx, |f, cx| f.set_text("", cx));
                                window.focus(&field.read(cx).focus_handle(cx));
                            }
                            cx.notify();
                        })),
                )
                .when(groups_open, |el| el.child(self.guide_groups(cx)))
        });

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px(px(SIDE_PADDING))
            .pt_2()
            .pb_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .mr_2()
                    .child(
                        div()
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Guide"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(format!("{day} · {count}")),
                    ),
            )
            .child(search_box)
            .children(groups)
            .child(div().flex_1())
            .child(
                icon_button("guide-earlier", Icon::ChevronLeft, 16.)
                    .on_click(cx.listener(|this, _, _, cx| this.shift_guide(-2 * STEP, cx))),
            )
            .child(chip("guide-now", false).child("Now").on_click(
                cx.listener(|this, _, _, cx| this.guide_to(start_before(epg::now()), cx)),
            ))
            .child(
                icon_button("guide-later", Icon::ChevronRight, 16.)
                    .on_click(cx.listener(|this, _, _, cx| this.shift_guide(2 * STEP, cx))),
            )
            .child(div().w(px(6.)))
            .child(
                icon_button("guide-close", Icon::Close, 16.)
                    .on_click(cx.listener(|this, _, window, cx| this.close_guide(window, cx))),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn guide_row(
        &mut self,
        index: usize,
        start: i64,
        end: i64,
        now: i64,
        selected: Option<(usize, i64)>,
        query: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tv) = self.tv.as_ref() else { return div().into_any_element() };
        let Some(channel) = tv.list.channels.get(index).cloned() else {
            return div().into_any_element();
        };
        let current = tv.current == index;
        let cursor = tv.grid.as_ref().and_then(|g| g.cursor) == Some(index);
        let favourite = tv.layout.is_favourite(&channel.url);
        let all: &[Programme] = tv.guide().map_or(&[][..], |g| g.schedule(&channel));
        let first = all.partition_point(|p| p.stop <= start);
        let schedule: Vec<Programme> =
            all[first..].iter().take_while(|p| p.start < end).cloned().collect();
        let no_information = tv.guide().is_some() && all.is_empty();
        // With a search on, the next programme that matches, unless the
        // channel's own name is the match.
        let next_match = (!query.is_empty() && !channel.name.to_lowercase().contains(query))
            .then(|| all.iter().find(|p| p.stop > now && matches(p, query)).cloned())
            .flatten();
        let logo = channel.logo.as_deref().and_then(|url| self.logo(url, cx));

        let cell = div()
            .id(ElementId::named_usize("guide-channel", index))
            .group("guide-channel")
            .w(px(CHANNEL_COLUMN))
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .pr_3()
            .pl_1()
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()))
            .child(div().size(px(40.)).flex_none().child(channel_logo(index, &channel.name, logo)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(channel.name.clone()),
                    )
                    .map(|el| {
                        if current {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(icon(Icon::Play, 9.))
                                    .child("Watching"),
                            )
                        } else if let Some(group) = channel.group.clone() {
                            el.child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(group),
                            )
                        } else {
                            el
                        }
                    }),
            )
            // A favourite's star stays; the rest show one on hover.
            .child(
                div()
                    .when(!favourite, |el| {
                        el.invisible().group_hover("guide-channel", |s| s.visible())
                    })
                    .child(
                        icon_button(
                            ElementId::named_usize("guide-favourite", index),
                            if favourite { Icon::StarFilled } else { Icon::Star },
                            12.,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_favourite(index, cx);
                        })),
                    ),
            )
            .on_click(
                cx.listener(move |this, _, window, cx| this.watch_from_guide(index, window, cx)),
            );

        // A search match off screen: a link to it under the row.
        let match_link = next_match.filter(|p| p.start >= end || p.stop <= start).map(|p| {
            let at = p.start;
            div()
                .id(ElementId::named_usize("guide-match", index))
                .absolute()
                .right(px(6.))
                .top(px(6.))
                .bottom(px(6.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(6.))
                .cursor_pointer()
                .bg(theme::active())
                .text_color(theme::on_active())
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .hover(|s| s.opacity(0.9))
                .child(format!(
                    "{} {} · {}",
                    epg::day_label(epg::local_day(p.start), epg::local_day(now)),
                    epg::clock(p.start),
                    p.title
                ))
                .child(icon(Icon::ChevronRight, 10.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.guide_to(start_before(at + STEP), cx);
                    this.select_programme(Some((index, at)), cx);
                }))
        });

        let spp = seconds_per_pixel();
        let blocks = schedule.into_iter().map(|p| {
            let from = p.start.max(start);
            let to = p.stop.min(end);
            let left = (from - start) as f32 / spp;
            let width = ((to - from) as f32 / spp - 3.0).max(2.0);
            let on = p.is_on(now);
            let past = p.stop <= now;
            let chosen = selected == Some((index, p.start));
            let hit = !query.is_empty() && matches(&p, query);
            let programme_start = p.start;
            // A programme that began off to the left says so.
            let continues = p.start < start;
            let time = format!("{}–{}", epg::clock(p.start), epg::clock(p.stop));
            div()
                .id(ElementId::NamedInteger(format!("programme-{index}").into(), p.start as u64))
                .absolute()
                .top(px(4.))
                .bottom(px(4.))
                .left(px(left))
                .w(px(width))
                .px_2()
                .flex()
                .flex_col()
                .justify_center()
                .overflow_hidden()
                .rounded(px(6.))
                .cursor_pointer()
                .border_1()
                .border_color(if chosen {
                    theme::text()
                } else if hit {
                    rgba(0xffffff99)
                } else {
                    rgba(0x00000000)
                })
                .bg(if hit {
                    rgba(0xffffff40)
                } else if on {
                    rgba(0xffffff2e)
                } else if past {
                    rgba(0xffffff0a)
                } else {
                    rgba(0xffffff17)
                })
                .hover(|s| s.bg(rgba(0xffffff4d)))
                .when(past && !hit, |el| el.text_color(theme::text_muted()))
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .when(on || hit, |el| el.font_weight(FontWeight::MEDIUM))
                        .child(if continues {
                            format!("‹ {}", p.title)
                        } else {
                            p.title.clone()
                        }),
                )
                .when(width > 96.0, |el| {
                    el.child(div().truncate().text_xs().text_color(theme::text_muted()).child(time))
                })
                .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if e.click_count() == 2 {
                        return this.watch_from_guide(index, window, cx);
                    }
                    let pick = (index, programme_start);
                    let open =
                        this.tv.as_ref().and_then(|tv| tv.grid.as_ref()).and_then(|g| g.selected);
                    this.select_programme((open != Some(pick)).then_some(pick), cx);
                }))
        });
        let strip = div()
            .relative()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .children(blocks)
            .when(no_information, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset(px(4.))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .bg(rgba(0xffffff08))
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("No programme information"),
                )
            })
            .children(match_link);

        div()
            .id(ElementId::named_usize("guide-row", index))
            // List rows are sized to their content unless told otherwise,
            // and the programme strip has none of its own.
            .w_full()
            .h(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgba(0xffffff0f))
            .relative()
            .when(current || cursor, |el| el.bg(rgba(0xffffff0f)))
            .child(cell)
            .child(strip)
            // The channel playing: a soft ring around its whole row, drawn
            // over it so programme blocks don't cover it.
            .when(current, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset(px(1.))
                        .rounded(px(10.))
                        .border_2()
                        .border_color(rgba(0xffffff8c)),
                )
            })
            // Where the arrow keys are, more faintly, when that's not the
            // channel playing.
            .when(cursor && !current, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset(px(1.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgba(0xffffff40)),
                )
            })
            .into_any_element()
    }

    /// The programme's details, sliding in from the right over the grid.
    fn guide_details(
        &mut self,
        index: usize,
        programme_start: i64,
        now: i64,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tv = self.tv.as_ref()?;
        let grid = tv.grid.as_ref()?;
        let details_scroll = grid.details_scroll.clone();
        let channel: Channel = tv.list.channels.get(index)?.clone();
        let guide = match &tv.guide {
            GuideState::Ready(guide) => Arc::clone(guide),
            _ => return None,
        };
        let schedule = guide.schedule(&channel);
        let at = schedule.iter().position(|p| p.start == programme_start)?;
        let p = schedule[at].clone();
        let later: Vec<Programme> = schedule[at + 1..].iter().take(4).cloned().collect();
        let has_later = !later.is_empty();
        let logo = channel.logo.as_deref().and_then(|url| self.logo(url, cx));

        let today = epg::local_day(now);
        let on = p.is_on(now);
        let past = p.stop <= now;
        let when = format!(
            "{} · {}–{}",
            epg::day_label(epg::local_day(p.start), today),
            epg::clock(p.start),
            epg::clock(p.stop)
        );
        let status = if on {
            format!("Started {} · {} left", epg::clock(p.start), span(p.stop - now))
        } else if past {
            format!("Ended {} ago", span(now - p.stop))
        } else {
            format!("Starts in {}", span(p.start - now))
        };
        let pill = |text: String| {
            div().px_2().py(px(3.)).rounded(px(6.)).bg(rgba(0xffffff14)).text_xs().child(text)
        };

        let later_rows = later.into_iter().map(|next| {
            let next_start = next.start;
            div()
                .id(ElementId::NamedInteger("guide-later".into(), next.start as u64))
                .flex()
                .gap_3()
                .px_2()
                .py(px(7.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .child(
                    div()
                        .w(px(44.))
                        .flex_none()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child(epg::clock(next.start)),
                )
                .child(div().flex_1().min_w_0().truncate().text_sm().child(next.title.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_programme(Some((index, next_start)), cx)
                }))
        });

        let content = div()
            .id("guide-details-scroll")
            .track_scroll(&details_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_5()
            .pb_4()
            .flex()
            .flex_col()
            .gap_3()
            // The channel.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().size(px(40.)).flex_none().child(channel_logo(
                        index,
                        &channel.name,
                        logo,
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(channel.name.clone()),
                            )
                            .children(channel.group.clone().map(|g| {
                                div().truncate().text_xs().text_color(theme::text_muted()).child(g)
                            })),
                    ),
            )
            // The programme.
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(24.))
                            .line_height(px(30.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.title.clone()),
                    )
                    .children(
                        p.subtitle
                            .clone()
                            .map(|s| div().text_base().text_color(rgba(0xffffffcc)).child(s)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(pill(when))
                    .child(pill(span(p.stop - p.start)))
                    .children(p.category.clone().map(pill)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .when(on, |el| {
                        el.child(
                            div().h(px(4.)).w_full().rounded_full().bg(theme::track()).child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .w(relative(p.progress(now)))
                                    .bg(theme::text()),
                            ),
                        )
                    })
                    .child(div().text_xs().text_color(theme::text_muted()).child(status)),
            )
            .child(match p.description.clone() {
                Some(description) => div()
                    .text_sm()
                    .line_height(px(21.))
                    .text_color(rgba(0xffffffd9))
                    .child(description),
                None => div()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child("No description in the guide."),
            })
            .when(has_later, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pt_2()
                        .child(
                            div()
                                .px_2()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_muted())
                                .child(format!("LATER ON {}", channel.name.to_uppercase())),
                        )
                        .children(later_rows),
                )
            });

        let drawer = div()
            .id("guide-details")
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(DETAILS_WIDTH))
            .flex()
            .flex_col()
            .bg(theme::sidebar())
            .border_l_1()
            .border_color(rgba(0xffffff1f))
            .shadow(theme::menu_shadow())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .child(
                div().flex().flex_none().justify_end().px_3().pt_3().child(
                    icon_button("guide-details-close", Icon::Close, 14.)
                        .on_click(cx.listener(|this, _, _, cx| this.select_programme(None, cx))),
                ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(content)
                    .child(scrollbar("guide-details-bar", details_scroll)),
            )
            .child(
                div().flex_none().p_4().border_t_1().border_color(rgba(0xffffff14)).child(
                    div()
                        .id("guide-watch")
                        .w_full()
                        .py(px(9.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .rounded(px(8.))
                        .cursor_pointer()
                        .bg(theme::active())
                        .text_color(theme::on_active())
                        .font_weight(FontWeight::MEDIUM)
                        .hover(|s| s.opacity(0.9))
                        .child(if on {
                            "Watch now".to_owned()
                        } else {
                            format!("Watch {}", channel.name)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.watch_from_guide(index, window, cx)
                        })),
                ),
            )
            .with_animation(
                ElementId::NamedInteger(
                    format!("guide-details-{index}").into(),
                    programme_start as u64,
                ),
                Animation::new(DETAILS_SLIDE).with_easing(ease_out_quint()),
                |el, t| el.opacity(t).right(px(-32.0 * (1.0 - t))),
            );
        Some(drawer.into_any_element())
    }

    /// The categories, under their button: a filter, then the list, of
    /// which only the rows on screen are built.
    fn guide_groups(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(tv) = self.tv.as_ref() else { return div().into_any_element() };
        let Some(grid) = tv.grid.as_ref() else { return div().into_any_element() };
        let filter = grid.group_search.read(cx).text().trim().to_lowercase();
        let scroll = grid.groups_scroll.clone();
        let bar = scroll.0.borrow().base_handle.clone();
        let groups: Vec<(Filter, usize)> = tv
            .filter_choices()
            .into_iter()
            .filter(|(choice, _)| match choice {
                Filter::Group(g) => filter.is_empty() || g.to_lowercase().contains(&filter),
                Filter::All | Filter::Favourites => filter.is_empty(),
            })
            .collect();
        let selected = tv.filter.clone();
        let count = groups.len();
        let groups = Rc::new(groups);
        let height = (count as f32 * GROUP_ROW).min(GROUP_LIST_HEIGHT);

        let list = uniform_list(
            "guide-group-list",
            count,
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| groups.get(i).cloned().map(|g| (i, g)))
                    .map(|(i, (group, count))| {
                        let chosen = group == selected;
                        let label = group.label("All categories");
                        let favourites = group == Filter::Favourites;
                        div()
                            .id(ElementId::named_usize("guide-group", i))
                            .w_full()
                            .h(px(GROUP_ROW))
                            .pb(px(2.))
                            .pr(px(10.))
                            .child(
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .text_sm()
                                    .map(|el| {
                                        if chosen {
                                            el.bg(theme::selected())
                                        } else {
                                            el.hover(|s| s.bg(theme::hover()))
                                        }
                                    })
                                    .when(favourites, |el| el.child(icon(Icon::StarFilled, 12.)))
                                    .child(div().flex_1().min_w_0().truncate().child(label))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child(count.to_string()),
                                    )
                                    .when(chosen, |el| el.child(icon(Icon::Check, 12.))),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pick_group(group.clone(), window, cx)
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(scroll)
        .w_full()
        .h(px(height));

        deferred(
            div()
                .id("guide-group-menu")
                .key_context(GROUPS_CONTEXT)
                .on_action(
                    cx.listener(|this, _: &CloseGroups, window, cx| this.close_groups(window, cx)),
                )
                .on_action(cx.listener(|this, _: &PickGroup, window, cx| {
                    // Enter takes the first match.
                    let first = this.tv.as_ref().and_then(|tv| {
                        let grid = tv.grid.as_ref()?;
                        let filter = grid.group_search.read(cx).text().trim().to_lowercase();
                        if filter.is_empty() {
                            return None;
                        }
                        tv.layout
                            .shown
                            .iter()
                            .find(|(g, _)| g.to_lowercase().contains(&filter))
                            .map(|(g, _)| Filter::Group(g.clone()))
                    });
                    if let Some(group) = first {
                        this.pick_group(group, window, cx);
                    }
                }))
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_groups(window, cx)))
                // Not the guide's: the wheel scrolls the menu, not time.
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .occlude()
                .absolute()
                .top(px(40.))
                .left_0()
                .w(px(300.))
                .p(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(px(12.))
                .bg(rgba(0x141416fa))
                .border_1()
                .border_color(rgba(0xffffff33))
                .shadow(theme::menu_shadow())
                .child(
                    div().relative().child(grid.group_search.clone()).child(
                        div()
                            .absolute()
                            .right(px(12.))
                            .top(px(12.))
                            .opacity(0.5)
                            .child(icon(Icon::Search, 14.)),
                    ),
                )
                .map(|el| {
                    if count == 0 {
                        el.child(
                            div()
                                .px_3()
                                .py_4()
                                .text_sm()
                                .text_color(theme::text_muted())
                                .child("No categories match."),
                        )
                    } else {
                        el.child(
                            div().relative().child(list).child(scrollbar("guide-group-bar", bar)),
                        )
                    }
                }),
        )
        .with_priority(1)
        .into_any_element()
    }

    fn pick_group(&mut self, filter: Filter, window: &mut Window, cx: &mut Context<Self>) {
        self.set_filter(filter);
        self.close_groups(window, cx);
        // Picking isn't a press outside the menu to undo.
        if let Some(grid) = self.grid_mut() {
            grid.groups_closed_at = None;
        }
    }

    fn close_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid_mut()
            && grid.groups_open
        {
            grid.groups_open = false;
            grid.groups_closed_at = Some(std::time::Instant::now());
            let focus = grid.focus.clone();
            window.focus(&focus);
            cx.notify();
        }
    }
}

/// The times along the top, every half hour.
fn timeline(start: i64, end: i64) -> AnyElement {
    let spp = seconds_per_pixel();
    let offset = epg::local_offset(start);
    let first = {
        let local = start + offset;
        local - local.rem_euclid(STEP) + STEP - offset
    };
    let ticks = (0..).map(|i| first + i * STEP).take_while(|t| *t < end).map(|t| {
        let left = (t - start) as f32 / spp;
        let hour = (t + epg::local_offset(t)).rem_euclid(3600) == 0;
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(left))
            .pl(px(6.))
            .border_l_1()
            .border_color(rgba(0xffffff26))
            .flex()
            .items_center()
            .text_xs()
            .text_color(if hour { theme::text() } else { theme::text_muted() })
            .child(epg::clock(t))
    });
    div()
        .flex()
        .flex_none()
        .h(px(HEADER_HEIGHT))
        .border_b_1()
        .border_color(rgba(0xffffff1f))
        .child(div().w(px(CHANNEL_COLUMN)).flex_none())
        .child(div().relative().flex_1().h_full().overflow_hidden().children(ticks))
        .into_any_element()
}

fn empty_note(text: String) -> impl IntoElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme::text_muted())
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_on_a_half_hour_before_now() {
        let now = epg::parse_time("20250101201700 +0000").unwrap();
        let start = start_before(now);
        let local = start + epg::local_offset(start);
        assert_eq!(local.rem_euclid(STEP), 0);
        assert!(now - start > STEP / 2 && now - start <= 2 * STEP);
    }

    #[test]
    fn spells_out_spans() {
        assert_eq!(span(35 * 60), "35 min");
        assert_eq!(span(3600), "1 h");
        assert_eq!(span(3900), "1 h 5 min");
        assert_eq!(span(10), "1 min");
    }
}
