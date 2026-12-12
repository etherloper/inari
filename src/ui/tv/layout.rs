//! How a channel list is arranged: favourite channels, and its categories'
//! order and which are hidden. Saved per list.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, AppContext as _, Context, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollStrategy, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgba,
};

use super::{Page, Tv};
use crate::assets::Icon;
use crate::iptv::ChannelList;
use crate::storage::{self, ListLayout};
use crate::ui::osd::Osd;
use crate::ui::view::{icon, icon_button};
use crate::ui::{PlayerView, theme};

/// Which channels the sidebar and the guide list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum Filter {
    /// Every channel, but those in hidden categories.
    #[default]
    All,
    Favourites,
    Group(String),
}

impl Filter {
    /// Its name in a menu, `all` being what "everything" is called there.
    pub(in crate::ui) fn label(&self, all: &str) -> String {
        match self {
            Filter::All => all.to_owned(),
            Filter::Favourites => "Favourites".to_owned(),
            Filter::Group(group) => group.clone(),
        }
    }
}

/// The saved layout, and what's worked out from it.
pub(in crate::ui) struct Layout {
    saved: ListLayout,
    favourites: HashSet<String>,
    hidden: HashSet<String>,
    /// The categories A to Z, with their channel counts.
    natural: Vec<(String, usize)>,
    /// Every category, in the viewer's order.
    ordered: Vec<(String, usize)>,
    /// The categories not hidden, in order.
    pub(in crate::ui) shown: Rc<Vec<(String, usize)>>,
    rank: HashMap<String, usize>,
    /// Channels not in a hidden category.
    all_count: usize,
    favourite_count: usize,
    /// Goes up with every change, for caches to notice.
    pub(in crate::ui) revision: u64,
}

impl Layout {
    pub(super) fn new(list: &ChannelList, saved: ListLayout) -> Self {
        // A to Z (ignoring case) until the viewer puts them in their own order.
        let mut natural: Vec<(String, usize)> =
            list.group_counts().into_iter().map(|(g, n)| (g.to_owned(), n)).collect();
        natural.sort_by_cached_key(|(g, _)| g.to_lowercase());
        let mut layout = Self {
            saved,
            favourites: HashSet::new(),
            hidden: HashSet::new(),
            natural,
            ordered: Vec::new(),
            shown: Rc::default(),
            rank: HashMap::new(),
            all_count: 0,
            favourite_count: 0,
            revision: 0,
        };
        layout.rebuild(list);
        layout
    }

    fn rebuild(&mut self, list: &ChannelList) {
        self.favourites = self.saved.favourites.iter().cloned().collect();
        self.hidden = self.saved.hidden_groups.iter().cloned().collect();
        let counts: HashMap<&str, usize> =
            self.natural.iter().map(|(g, n)| (g.as_str(), *n)).collect();
        let mut seen = HashSet::new();
        let mut ordered: Vec<(String, usize)> = Vec::new();
        for group in &self.saved.group_order {
            if let Some(&n) = counts.get(group.as_str())
                && seen.insert(group.clone())
            {
                ordered.push((group.clone(), n));
            }
        }
        ordered.extend(self.natural.iter().filter(|(g, _)| !seen.contains(g)).cloned());
        self.rank = ordered.iter().enumerate().map(|(i, (g, _))| (g.clone(), i)).collect();
        self.shown =
            Rc::new(ordered.iter().filter(|(g, _)| !self.hidden.contains(g)).cloned().collect());
        self.ordered = ordered;
        self.all_count = list.channels.iter().filter(|c| !self.hides(c.group.as_deref())).count();
        self.favourite_count =
            list.channels.iter().filter(|c| self.favourites.contains(&c.url)).count();
        self.revision += 1;
    }

    fn hides(&self, group: Option<&str>) -> bool {
        group.is_some_and(|g| self.hidden.contains(g))
    }

    pub(in crate::ui) fn hidden_count(&self) -> usize {
        self.hidden.len()
    }

    pub(in crate::ui) fn is_favourite(&self, url: &str) -> bool {
        self.favourites.contains(url)
    }
}

impl Tv {
    /// The channels the filter lets through, by index, in order.
    pub(in crate::ui) fn filtered(&self) -> Vec<usize> {
        let channels = self.list.channels.iter().enumerate();
        let layout = &self.layout;
        match &self.filter {
            Filter::All => {
                let mut rows: Vec<usize> = channels
                    .filter(|(_, c)| !layout.hides(c.group.as_deref()))
                    .map(|(i, _)| i)
                    .collect();
                if !layout.saved.group_order.is_empty() {
                    // Categories in the viewer's order; a sort that keeps
                    // each category's channels as the list has them.
                    rows.sort_by_key(|&i| {
                        self.list.channels[i]
                            .group
                            .as_ref()
                            .and_then(|g| layout.rank.get(g))
                            .copied()
                            .unwrap_or(usize::MAX)
                    });
                }
                rows
            }
            Filter::Favourites => channels
                .filter(|(_, c)| layout.favourites.contains(&c.url))
                .map(|(i, _)| i)
                .collect(),
            Filter::Group(group) => {
                channels.filter(|(_, c)| c.group.as_ref() == Some(group)).map(|(i, _)| i).collect()
            }
        }
    }

    /// The menus' choices: everything, favourites once there are some,
    /// then the categories shown, with how many channels each has.
    pub(in crate::ui) fn filter_choices(&self) -> Vec<(Filter, usize)> {
        let layout = &self.layout;
        let mut choices = vec![(Filter::All, layout.all_count)];
        if layout.favourite_count > 0 {
            choices.push((Filter::Favourites, layout.favourite_count));
        }
        choices.extend(layout.shown.iter().map(|(g, n)| (Filter::Group(g.clone()), *n)));
        choices
    }

    /// Whether there's anything to pick between.
    pub(in crate::ui) fn has_choices(&self) -> bool {
        !self.layout.natural.is_empty() || self.layout.favourite_count > 0
    }

    fn change_layout(&mut self, change: impl FnOnce(&mut ListLayout)) {
        change(&mut self.layout.saved);
        storage::save_layout(&self.source, &self.layout.saved);
        self.layout.rebuild(&self.list);
        // A filter that's gone shows everything instead.
        let gone = match &self.filter {
            Filter::All => false,
            Filter::Favourites => self.layout.favourite_count == 0,
            Filter::Group(g) => self.layout.hidden.contains(g),
        };
        if gone {
            self.filter = Filter::All;
        }
    }
}

/// A category being dragged to a new place.
#[derive(Clone)]
struct DraggedGroup {
    name: String,
}

impl Render for DraggedGroup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py(px(7.))
            .rounded(px(8.))
            .bg(rgba(0x2a2a2ef0))
            .border_1()
            .border_color(rgba(0xffffff33))
            .shadow(theme::menu_shadow())
            .text_sm()
            .text_color(theme::text())
            .child(self.name.clone())
    }
}

impl PlayerView {
    /// Stars or unstars a channel.
    pub(in crate::ui) fn toggle_favourite(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(tv) = self.tv.as_mut() else { return };
        let Some(channel) = tv.list.channels.get(index).cloned() else { return };
        let starred = !tv.layout.is_favourite(&channel.url);
        tv.change_layout(|saved| {
            saved.favourites.retain(|url| *url != channel.url);
            if starred {
                saved.favourites.push(channel.url.clone());
            }
        });
        let (glyph, title) = if starred {
            (Icon::StarFilled, "Added to Favourites")
        } else {
            (Icon::Star, "Removed from Favourites")
        };
        self.show_osd(Osd::new(glyph, title).value(channel.name), cx);
        cx.notify();
    }

    /// Lists only these channels, in the sidebar and the guide.
    pub(in crate::ui) fn set_filter(&mut self, filter: Filter) {
        let Some(tv) = self.tv.as_mut() else { return };
        tv.filter = filter;
        tv.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        if let Some(grid) = tv.grid.as_mut() {
            grid.scroll_to_top();
        }
    }

    fn toggle_hidden(&mut self, group: &str) {
        let Some(tv) = self.tv.as_mut() else { return };
        tv.change_layout(|saved| {
            if saved.hidden_groups.iter().any(|g| g == group) {
                saved.hidden_groups.retain(|g| g != group);
            } else {
                saved.hidden_groups.push(group.to_owned());
            }
        });
    }

    /// Puts a category where another one is.
    fn move_group(&mut self, group: &str, to: usize) {
        let Some(tv) = self.tv.as_mut() else { return };
        let mut order: Vec<String> = tv.layout.ordered.iter().map(|(g, _)| g.clone()).collect();
        let Some(from) = order.iter().position(|g| g == group) else { return };
        let name = order.remove(from);
        order.insert(to.min(order.len()), name);
        tv.change_layout(|saved| saved.group_order = order);
    }

    fn reset_groups(&mut self) {
        let Some(tv) = self.tv.as_mut() else { return };
        tv.change_layout(|saved| {
            saved.group_order.clear();
            saved.hidden_groups.clear();
        });
    }

    /// The sidebar page for hiding categories and putting them in order.
    pub(super) fn edit_groups(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(tv) = self.tv.as_ref() else { return div().into_any_element() };
        let ordered = tv.layout.ordered.clone();
        let hidden = tv.layout.hidden.clone();
        let changed = !tv.layout.saved.group_order.is_empty() || !hidden.is_empty();
        let subtitle = match hidden.len() {
            0 => format!("{} categories", ordered.len()),
            n => format!("{} categories · {n} hidden", ordered.len()),
        };
        let header = self.panel_header("Edit Categories", subtitle, Some(Page::Groups), cx);

        let rows = ordered.into_iter().enumerate().map(|(i, (group, count))| {
            let off = hidden.contains(&group);
            let dragged = DraggedGroup { name: group.clone() };
            let toggle = group.clone();
            div()
                .id(ElementId::named_usize("edit-group", i))
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(38.))
                .pl_1()
                .pr_1()
                .rounded(px(8.))
                .cursor_grab()
                .hover(|s| s.bg(theme::hover()))
                .drag_over::<DraggedGroup>(|s, _, _, _| s.bg(theme::selected()))
                .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                .on_drop(cx.listener(move |this, dragged: &DraggedGroup, _, cx| {
                    this.move_group(&dragged.name, i);
                    cx.notify();
                }))
                .child(div().opacity(0.45).child(icon(Icon::Grip, 14.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .when(off, |el| el.text_color(theme::text_muted()))
                        .child(group),
                )
                .child(div().text_xs().text_color(theme::text_muted()).child(count.to_string()))
                .child(
                    div().when(off, |el| el.opacity(0.5)).child(
                        icon_button(
                            ElementId::named_usize("edit-group-hide", i),
                            if off { Icon::EyeOff } else { Icon::Eye },
                            14.,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_hidden(&toggle);
                            cx.notify();
                        })),
                    ),
                )
        });

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .child(
                div()
                    .px_4()
                    .pb_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Drag to reorder. Hidden categories leave All channels and the guide."),
            )
            .child(
                div()
                    .id("edit-group-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .pb_2()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(rows),
            )
            .when(changed, |el| {
                el.child(
                    div()
                        .flex_none()
                        .px_4()
                        .py_3()
                        .border_t_1()
                        .border_color(rgba(0xffffff14))
                        .child(
                            div()
                                .id("edit-groups-reset")
                                .px_3()
                                .py(px(5.))
                                .rounded(px(7.))
                                .cursor_pointer()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .bg(theme::hover())
                                .hover(|s| s.bg(theme::pressed()))
                                .text_center()
                                .child("Show All, A to Z")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_groups();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .into_any_element()
    }
}
