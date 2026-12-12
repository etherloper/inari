//! IPTV: playlists of channels, their programme guide (EPG), and the
//! channel sidebar with what's on now and next and each channel's schedule.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight, InteractiveElement,
    IntoElement, KeyBinding, MouseButton, ParentElement, ScrollHandle, ScrollStrategy,
    StatefulInteractiveElement, Styled, StyledImage as _, Task, UniformListScrollHandle, Window,
    actions, div, img, prelude::FluentBuilder, px, relative, rgba, uniform_list,
};

use super::osd::Osd;
use super::scrollbar::scrollbar;
use super::text_field::TextField;
use super::view::{icon, icon_button};
use super::{Panel, PlayerView, theme};
use crate::assets::Icon;
use crate::epg::{self, Guide, Programme};
use crate::iptv::{self, Channel, ChannelList};
use crate::xtream::{self, Account};
use crate::{net, storage};

pub(super) mod guide;
mod layout;

pub(super) use layout::Filter;

pub(super) const CHANNELS_WIDTH: f32 = 380.0;
const CHANNEL_ROW_HEIGHT: f32 = 80.0;
/// Guides are fetched again once they're this old.
const GUIDE_MAX_AGE: Duration = Duration::from_secs(12 * 3600);
/// How often now-and-next moves on.
const TICK: Duration = Duration::from_secs(30);
const LOGO_BATCH: usize = 24;

actions!(tv, [CloseSearch, PlayFirstMatch]);

const SEARCH_CONTEXT: &str = "ChannelSearch";

pub(super) fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("escape", CloseSearch, Some(SEARCH_CONTEXT)),
        KeyBinding::new("enter", PlayFirstMatch, Some(SEARCH_CONTEXT)),
    ]
}

pub(super) struct Tv {
    /// The playlist's path or address.
    source: String,
    list: Arc<ChannelList>,
    /// Favourites, and the categories' order and which are hidden.
    layout: layout::Layout,
    /// The sidebar's channels for a (search, filter), kept until they change.
    visible_cache: RefCell<Option<(VisibleKey, Rc<Vec<usize>>)>>,
    current: usize,
    /// The channel watched before this one, to go back to.
    previous: Option<usize>,
    /// The window has been fitted to a channel's picture already.
    window_fitted: bool,
    guide: GuideState,
    logos: HashMap<String, Logo>,
    logo_queue: Vec<(String, PathBuf)>,
    fetching_logos: bool,
    page: Page,
    filter: Filter,
    search: Entity<TextField>,
    list_scroll: UniformListScrollHandle,
    schedule_scroll: ScrollHandle,
    /// The programme whose description is open in a schedule, by start.
    expanded: Option<i64>,
    /// The full-screen guide, while it's open.
    grid: Option<guide::Grid>,
    _guide_task: Option<Task<()>>,
    _ticker: Task<()>,
}

/// What the sidebar's channels were picked by: the search, the filter, and
/// the layout's revision.
type VisibleKey = (String, Filter, u64);

enum GuideState {
    /// The playlist names no guide.
    None,
    Loading,
    Ready(Arc<Guide>),
    Failed(String),
}

enum Logo {
    Loading,
    Ready(PathBuf),
    Failed,
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Channels,
    Groups,
    EditGroups,
    /// A channel's schedule, by index.
    Schedule(usize),
}

impl Tv {
    fn guide(&self) -> Option<&Guide> {
        match &self.guide {
            GuideState::Ready(guide) => Some(guide),
            _ => None,
        }
    }

    fn now_next(&self, channel: &Channel, now: i64) -> (Option<&Programme>, Option<&Programme>) {
        self.guide().map_or((None, None), |g| g.now_next(channel, now))
    }

    /// The channels the search and group let through, by index.
    fn visible(&self, query: &str) -> Rc<Vec<usize>> {
        let query = query.trim().to_lowercase();
        let key = (query, self.filter.clone(), self.layout.revision);
        if let Some((cached, rows)) = self.visible_cache.borrow().as_ref()
            && *cached == key
        {
            return rows.clone();
        }
        let query = key.0.as_str();
        let mut rows = self.filtered();
        if !query.is_empty() {
            rows.retain(|&i| {
                let c = &self.list.channels[i];
                c.name.to_lowercase().contains(query)
                    || c.group.as_deref().is_some_and(|g| g.to_lowercase().contains(query))
            });
        }
        let rows = Rc::new(rows);
        *self.visible_cache.borrow_mut() = Some((key, rows.clone()));
        rows
    }
}

/// Reads a playlist: a channel list, or None for mpv to play as it is.
/// Xtream accounts are asked through their API; a `get.php` link whose
/// server turns out not to speak it is read as the playlist it also is.
fn read_playlist(source: &str) -> Result<Option<ChannelList>> {
    if let Some(account) = Account::from_url(source) {
        match xtream::load(&account) {
            Ok(list) => return Ok(Some(list).filter(|l| !l.channels.is_empty())),
            Err(err) if source.contains("/player_api.php") => return Err(err),
            Err(err) => eprintln!("inari: not an Xtream server ({err:#}); reading the playlist"),
        }
    }
    let text = if crate::player::is_url(source) {
        let cache = net::cache_path("playlists", source, "m3u")
            .ok_or_else(|| anyhow!("no cache folder"))?;
        // Use the last copy if the provider can't be reached.
        if let Err(err) = net::download(source, &cache, Duration::from_secs(90))
            && !cache.exists()
        {
            return Err(err);
        }
        std::fs::read(&cache).context("couldn't read the playlist")?
    } else {
        std::fs::read(source).with_context(|| format!("couldn't read {source}"))?
    };
    let list = iptv::parse(&String::from_utf8_lossy(&text), source);
    Ok(list.filter(|l| !l.channels.is_empty()))
}

/// Downloads (or reuses) and reads every guide the playlist names.
fn read_guides(urls: &[String], channels: &[Channel]) -> Result<Guide> {
    let mut guide = Guide::default();
    let mut first_error = None;
    for url in urls {
        let result = (|| {
            let path = if crate::player::is_url(url) {
                let path = net::cache_path("guides", url, "xml")
                    .ok_or_else(|| anyhow!("no cache folder"))?;
                if !net::is_fresh(&path, GUIDE_MAX_AGE)
                    && let Err(err) = net::download(url, &path, Duration::from_secs(600))
                    && !path.exists()
                {
                    return Err(err);
                }
                path
            } else {
                PathBuf::from(url)
            };
            epg::parse(net::open_maybe_gzipped(&path)?, channels, epg::now())
        })();
        match result {
            Ok(more) => guide.merge(more),
            Err(err) => {
                eprintln!("inari: guide {url}: {err:#}");
                first_error.get_or_insert(err);
            }
        }
    }
    match first_error {
        Some(err) if guide.is_empty() => Err(err),
        _ => Ok(guide),
    }
}

fn logo_extension(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    ["svg", "jpg", "jpeg", "webp", "gif"]
        .into_iter()
        .find(|ext| path.ends_with(&format!(".{ext}")))
        .unwrap_or("png")
}

fn has_content(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() > 0)
}

impl PlayerView {
    /// Reads a playlist in the background; channel lists start TV, anything
    /// else goes to mpv.
    pub(super) fn load_playlist(&mut self, target: PathBuf, cx: &mut Context<Self>) {
        let source = target.to_string_lossy().into_owned();
        if self.state().is_none_or(|s| s.idle) {
            self.opening = true;
            self.opening_task = None;
        }
        let read = cx.background_executor().spawn({
            let source = source.clone();
            async move { read_playlist(&source) }
        });
        self.playlist_task = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                this.playlist_task = None;
                match result {
                    Ok(Some(list)) => this.start_tv(source, list, cx),
                    Ok(None) => {
                        this.tv = None;
                        this.clear_failure();
                        if let Some(player) = this.player.as_mut() {
                            player.open(&[target], false);
                        }
                        this.begin_opening(cx);
                    }
                    Err(err) => {
                        this.finish_opening(cx);
                        let title = if Account::from_url(&source).is_some() {
                            "Couldn't sign in"
                        } else {
                            "Couldn't load the playlist"
                        };
                        this.show_osd(
                            Osd::new(Icon::Alert, title).value(format!("{err:#}")).error(),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn loading_playlist(&self) -> bool {
        self.playlist_task.is_some()
    }

    fn start_tv(&mut self, source: String, list: ChannelList, cx: &mut Context<Self>) {
        let current = storage::last_channel(&source)
            .and_then(|url| list.channels.iter().position(|c| c.url == url))
            .unwrap_or(0);
        let search = cx.new(|cx| TextField::new("Search channels", cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        // Signed in from the form: remembered (so the Xtream tab is filled
        // in next time) or forgotten, as its tickbox said.
        if let Some(account) = Account::from_url(&source) {
            match self.remember_login.take() {
                Some(true) => storage::save_login(&account),
                Some(false) => storage::forget_login(),
                None => {}
            }
        }
        let layout = layout::Layout::new(&list, storage::load_layout(&source));
        self.tv = Some(Tv {
            source,
            layout,
            visible_cache: RefCell::new(None),
            list: Arc::new(list),
            current,
            previous: None,
            window_fitted: false,
            guide: GuideState::None,
            logos: HashMap::new(),
            logo_queue: Vec::new(),
            fetching_logos: false,
            page: Page::Channels,
            filter: Filter::All,
            search,
            list_scroll: UniformListScrollHandle::new(),
            schedule_scroll: ScrollHandle::new(),
            expanded: None,
            grid: None,
            _guide_task: None,
            _ticker: ticker,
        });
        self.load_guide(cx);
        self.play_channel(current, cx);
        // Show the channels to pick from.
        self.panel = Panel::Playlist;
        self.scroll_to_channel(current, cx);
    }

    fn load_guide(&mut self, cx: &mut Context<Self>) {
        let Some(tv) = self.tv.as_mut() else { return };
        if tv.list.guide_urls.is_empty() {
            tv.guide = GuideState::None;
            return;
        }
        tv.guide = GuideState::Loading;
        let list = tv.list.clone();
        let read = cx
            .background_executor()
            .spawn(async move { read_guides(&list.guide_urls, &list.channels) });
        tv._guide_task = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(tv) = this.tv.as_mut() {
                    tv.guide = match result {
                        Ok(guide) => GuideState::Ready(Arc::new(guide)),
                        Err(err) => GuideState::Failed(format!("{err:#}")),
                    };
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn play_channel(&mut self, index: usize, cx: &mut Context<Self>) {
        self.clear_failure();
        let Some(tv) = self.tv.as_mut() else { return };
        let Some(channel) = tv.list.channels.get(index).cloned() else { return };
        if tv.current != index {
            tv.previous = Some(tv.current);
        }
        tv.current = index;
        storage::save_last_channel(&tv.source, &channel.url);
        let now = tv.now_next(&channel, epg::now()).0.map(|p| p.title.clone());
        let Some(player) = self.player.as_mut() else { return };
        let idle = player.state.idle;
        player.open_channel(&channel.url, &channel.name);
        if idle {
            self.begin_opening(cx);
        }
        let mut osd = Osd::new(Icon::Tv, channel.name);
        if let Some(now) = now {
            osd = osd.value(now);
        }
        self.show_osd(osd, cx);
        self.show_controls(cx);
        cx.notify();
    }

    /// Next or previous channel in the list as it's filtered and ordered,
    /// wrapping around.
    pub(super) fn step_channel(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(tv) = self.tv.as_ref() else { return };
        let rows = tv.filtered();
        let next = match rows.iter().position(|&i| i == tv.current) {
            Some(at) => rows[(at as isize + delta).rem_euclid(rows.len() as isize) as usize],
            None => rows.first().copied().unwrap_or(tv.current),
        };
        self.play_channel(next, cx);
        self.scroll_to_channel(next, cx);
    }

    /// Whether the window was already fitted to a channel of this list.
    pub(super) fn tv_window_fitted(&self) -> bool {
        self.tv.as_ref().is_some_and(|tv| tv.window_fitted)
    }

    pub(super) fn note_tv_window_fitted(&mut self) {
        if let Some(tv) = self.tv.as_mut() {
            tv.window_fitted = true;
        }
    }

    /// Stars or unstars the channel playing.
    pub(super) fn favourite_current(&mut self, cx: &mut Context<Self>) {
        if let Some(current) = self.tv.as_ref().map(|tv| tv.current) {
            self.toggle_favourite(current, cx);
        }
    }

    /// Back to the channel watched before this one.
    pub(super) fn previous_channel(&mut self, cx: &mut Context<Self>) {
        let Some(previous) = self.tv.as_ref().and_then(|tv| tv.previous) else { return };
        self.play_channel(previous, cx);
        self.scroll_to_channel(previous, cx);
    }

    /// Brings a channel into view in the sidebar, if it's listed there.
    fn scroll_to_channel(&self, index: usize, cx: &App) {
        let Some(tv) = self.tv.as_ref() else { return };
        let query = tv.search.read(cx).text().to_owned();
        if let Some(row) = tv.visible(&query).iter().position(|&i| i == index) {
            tv.list_scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
    }

    /// The playlist to remember in the recent list, while TV plays.
    pub(super) fn tv_source(&self) -> Option<&str> {
        self.tv.as_ref().map(|tv| tv.source.as_str())
    }

    /// The Xtream account whose channels are playing.
    pub(super) fn signed_in(&self) -> Option<Account> {
        self.tv_source().and_then(Account::from_url)
    }

    /// Signs out of the Xtream account playing: stops, and forgets it (the
    /// recent list, its last channel, its downloaded channels and guide),
    /// so another provider can be signed in to.
    pub(super) fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.signed_in().is_none() {
            return;
        }
        let Some(tv) = self.tv.take() else { return };
        self.forget_source(&tv.source, &tv.list.guide_urls);
        if let Some(dialog) = self.open_dialog.as_ref() {
            dialog.clear_account(cx);
        }
        self.reset_to_empty(window, cx);
    }

    /// Forgets a playlist or account: off the recent list, its last
    /// channel, and what was downloaded for it (its channels and guides).
    pub(super) fn forget_source(&mut self, source: &str, guide_urls: &[String]) {
        storage::forget_recent(&mut self.recent, std::path::Path::new(source));
        storage::forget_last_channel(source);
        storage::forget_layout(source);
        // An account's saved sign-in goes with it.
        if let Some(account) = Account::from_url(source)
            && storage::load_login().is_some_and(|saved| {
                saved.server == account.server && saved.username == account.username
            })
        {
            storage::forget_login();
        }
        let account_guide = Account::from_url(source).map(|a| a.guide_url());
        let cached = std::iter::once(net::cache_path("playlists", source, "m3u")).chain(
            guide_urls
                .iter()
                .chain(account_guide.as_ref())
                .map(|url| net::cache_path("guides", url, "xml")),
        );
        for path in cached.flatten() {
            if let Err(err) = std::fs::remove_file(&path)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("inari: can't remove {}: {err}", path.display());
            }
        }
    }

    /// What's on the playing channel, for the dock: the title and its times.
    pub(super) fn tv_now_playing(&self) -> Option<String> {
        let tv = self.tv.as_ref()?;
        let channel = tv.list.channels.get(tv.current)?;
        let (now, _) = tv.now_next(channel, epg::now());
        now.map(|p| format!("{} · {}–{}", p.title, epg::clock(p.start), epg::clock(p.stop)))
    }

    /// Opens the playing channel's schedule in the sidebar.
    pub(super) fn show_current_schedule(&mut self, cx: &mut Context<Self>) {
        let Some(tv) = self.tv.as_mut() else { return };
        let current = tv.current;
        self.show_schedule(current, cx);
        self.panel = Panel::Playlist;
    }

    fn show_schedule(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(tv) = self.tv.as_mut() else { return };
        tv.page = Page::Schedule(index);
        tv.expanded = None;
        let now = epg::now();
        // Bring what's on now into view: count the rows above it, day
        // headings included.
        if let Some(channel) = tv.list.channels.get(index)
            && let Some(guide) = tv.guide()
        {
            let schedule = guide.schedule(channel);
            let on = schedule.partition_point(|p| p.stop <= now);
            let mut row: usize = 0;
            let mut day = None;
            for p in &schedule[..on.min(schedule.len())] {
                let d = epg::local_day(p.start);
                if day != Some(d) {
                    day = Some(d);
                    row += 1;
                }
                row += 1;
            }
            if schedule.get(on).is_some_and(|p| day != Some(epg::local_day(p.start))) {
                row += 1;
            }
            tv.schedule_scroll.scroll_to_item(row.saturating_sub(2));
        }
        cx.notify();
    }

    pub(super) fn tv_search_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.tv.as_ref().is_some_and(|tv| {
            use gpui::Focusable as _;
            tv.search.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    /// A channel's logo once it's downloaded; asks for it otherwise.
    fn logo(&mut self, url: &str, cx: &mut Context<Self>) -> Option<PathBuf> {
        let tv = self.tv.as_mut()?;
        match tv.logos.get(url) {
            Some(Logo::Ready(path)) => return Some(path.clone()),
            Some(_) => return None,
            None => {}
        }
        let path = net::cache_path("logos", url, logo_extension(url))?;
        if has_content(&path) {
            tv.logos.insert(url.to_owned(), Logo::Ready(path.clone()));
            return Some(path);
        }
        tv.logos.insert(url.to_owned(), Logo::Loading);
        tv.logo_queue.push((url.to_owned(), path));
        if !tv.fetching_logos {
            tv.fetching_logos = true;
            cx.spawn(async move |this, cx| {
                loop {
                    let batch = this
                        .update(cx, |this, _| {
                            let tv = this.tv.as_mut()?;
                            let take = tv.logo_queue.len().min(LOGO_BATCH);
                            let batch: Vec<_> = tv.logo_queue.drain(..take).collect();
                            if batch.is_empty() {
                                tv.fetching_logos = false;
                                return None;
                            }
                            Some(batch)
                        })
                        .ok()
                        .flatten();
                    let Some(batch) = batch else { break };
                    let items = batch.clone();
                    cx.background_executor()
                        .spawn(async move { net::download_all(&items, Duration::from_secs(30)) })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(tv) = this.tv.as_mut() {
                            for (url, path) in batch {
                                let logo = if has_content(&path) {
                                    Logo::Ready(path)
                                } else {
                                    Logo::Failed
                                };
                                tv.logos.insert(url, logo);
                            }
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        None
    }

    /// The channel sidebar: the channel list, the groups to filter it by,
    /// or one channel's schedule.
    pub(super) fn channels_panel(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(tv) = self.tv.as_ref() else { return div().into_any_element() };
        let page = tv.page;
        let body = match page {
            Page::Channels => self.channel_list(cx),
            Page::Groups => self.group_list(cx),
            Page::EditGroups => self.edit_groups(cx),
            Page::Schedule(index) => self.schedule(index, cx),
        };

        div()
            .id("channels-panel")
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(CHANNELS_WIDTH))
            .pt(px(Self::title_bar_height(window)))
            .bg(theme::sidebar())
            .border_r_1()
            .border_color(theme::panel_border())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(body)
            .into_any_element()
    }

    fn panel_header(
        &self,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        back: Option<Page>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_3()
            .pt_3()
            .pb_2()
            .when_some(back, |el, back| {
                el.child(icon_button("channels-back", Icon::ChevronLeft, 16.).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if let Some(tv) = this.tv.as_mut() {
                            tv.page = back;
                        }
                        cx.notify();
                    }),
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(title.into()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .truncate()
                            .child(subtitle.into()),
                    ),
            )
            .child(
                icon_button("channels-guide", Icon::Guide, 16.)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_guide(window, cx))),
            )
            .child(icon_button("channels-close", Icon::Close, 16.).on_click(cx.listener(
                |this, _, _, cx| {
                    this.toggle_panel(Panel::Playlist, cx);
                },
            )))
            .into_any_element()
    }

    fn channel_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(tv) = self.tv.as_ref() else { return div().into_any_element() };
        let query = tv.search.read(cx).text().to_owned();
        let visible = tv.visible(&query);
        let nothing = visible.is_empty();
        let total = tv.list.channels.len();
        let guide_note = match &tv.guide {
            GuideState::None => " · No guide".to_owned(),
            GuideState::Loading => " · Loading the guide…".to_owned(),
            GuideState::Ready(_) => String::new(),
            GuideState::Failed(err) => format!(" · Guide unavailable: {err}"),
        };
        let subtitle = if visible.len() == total {
            format!("{total} channels{guide_note}")
        } else {
            format!("{} of {total} channels{guide_note}", visible.len())
        };
        let has_groups = tv.has_choices();
        let group_label = tv.filter.label("All channels");
        let search = tv.search.clone();
        let scroll = tv.list_scroll.clone();
        let bar = scroll.0.borrow().base_handle.clone();
        let header = self.panel_header("Channels", subtitle, None, cx);

        let search_row = div()
            .key_context(SEARCH_CONTEXT)
            .on_action(cx.listener(|this, _: &CloseSearch, window, cx| {
                if let Some(tv) = this.tv.as_ref() {
                    tv.search.update(cx, |field, cx| field.set_text("", cx));
                }
                window.focus(&this.focus);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PlayFirstMatch, window, cx| {
                let first = this.tv.as_ref().and_then(|tv| {
                    let query = tv.search.read(cx).text().to_owned();
                    tv.visible(&query).first().copied()
                });
                if let Some(index) = first {
                    this.play_channel(index, cx);
                    window.focus(&this.focus);
                }
            }))
            .relative()
            .px_3()
            .pb_2()
            .child(search)
            .child(
                div()
                    .absolute()
                    .right(px(24.))
                    .top(px(12.))
                    .opacity(0.5)
                    .child(icon(Icon::Search, 16.)),
            );

        let group_row = has_groups.then(|| {
            div()
                .id("channel-groups")
                .mx_3()
                .mb_2()
                .px_3()
                .py(px(7.))
                .flex()
                .items_center()
                .justify_between()
                .rounded(px(8.))
                .cursor_pointer()
                .bg(theme::hover())
                .hover(|s| s.bg(theme::pressed()))
                .child(div().truncate().text_sm().child(group_label))
                .child(icon(Icon::ChevronRight, 14.))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(tv) = this.tv.as_mut() {
                        tv.page = Page::Groups;
                    }
                    cx.notify();
                }))
        });

        let rows = uniform_list(
            "channels",
            visible.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|row| visible.get(row).copied())
                    .map(|index| this.channel_row(index, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(scroll)
        .size_full()
        .px_2()
        .pb_2();
        let rows =
            div().relative().flex_1().min_h_0().child(rows).child(scrollbar("channels-bar", bar));

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .child(search_row)
            .children(group_row)
            .when(nothing, |el| {
                el.child(
                    div()
                        .px_4()
                        .py_6()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child("No channels match."),
                )
            })
            .child(rows)
            .children(self.account_footer(cx))
            .into_any_element()
    }

    /// Along the sidebar's foot, for an Xtream account: who's signed in,
    /// and a way to sign out.
    fn account_footer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let account = self.signed_in()?;
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(rgba(0xffffff14))
                .child(icon(Icon::Tv, 16.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_sm().child(account.host().to_owned()))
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
                        .id("channels-sign-out")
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
                        .on_click(cx.listener(|this, _, window, cx| this.sign_out(window, cx))),
                )
                .into_any_element(),
        )
    }

    fn channel_row(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let now_time = epg::now();
        let Some(tv) = self.tv.as_ref() else { return div().into_any_element() };
        let Some(channel) = tv.list.channels.get(index).cloned() else {
            return div().into_any_element();
        };
        let current = tv.current == index;
        let favourite = tv.layout.is_favourite(&channel.url);
        let has_guide = tv.guide().is_some();
        let (now, next) = tv.now_next(&channel, now_time);
        let now = now.cloned();
        let next = next.cloned();
        let logo = channel.logo.as_deref().and_then(|url| self.logo(url, cx));

        let detail = match (&now, &next) {
            (Some(now), _) => Some(now.title.clone()),
            (None, Some(next)) => Some(format!("{} {}", epg::clock(next.start), next.title)),
            (None, None) => channel.group.clone(),
        };
        let next_line = now
            .as_ref()
            .and(next.as_ref())
            .map(|next| format!("Next {} {}", epg::clock(next.start), next.title));

        let row = div()
            .id(ElementId::named_usize("channel", index))
            .group("channel")
            .relative()
            .size_full()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .rounded(px(10.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()))
            .when(current, |el| el.bg(theme::selected()))
            .child(div().size(px(52.)).flex_none().child(channel_logo(index, &channel.name, logo)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(div().truncate().child(channel.name.clone()))
                            .when(current, |el| el.child(icon(Icon::Play, 11.))),
                    )
                    .children(
                        detail.map(|d| {
                            div().truncate().text_sm().text_color(rgba(0xffffffcc)).child(d)
                        }),
                    )
                    .children(next_line.map(|n| {
                        div().truncate().text_xs().text_color(theme::text_muted()).child(n)
                    }))
                    .children(now.as_ref().map(|p| {
                        div().mt(px(3.)).h(px(2.)).w_full().rounded_full().bg(theme::track()).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(p.progress(now_time)))
                                .bg(theme::text()),
                        )
                    })),
            )
            // A favourite's star stays; the rest show one on hover.
            .child(
                div()
                    .when(!favourite, |el| el.invisible().group_hover("channel", |s| s.visible()))
                    .child(
                        icon_button(
                            ElementId::named_usize("favourite", index),
                            if favourite { Icon::StarFilled } else { Icon::Star },
                            14.,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_favourite(index, cx);
                        })),
                    ),
            )
            .when(has_guide, |el| {
                el.child(
                    div().invisible().group_hover("channel", |s| s.visible()).child(
                        icon_button(ElementId::named_usize("guide", index), Icon::Chapters, 14.)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.show_schedule(index, cx);
                            })),
                    ),
                )
            })
            // The channel playing: ringed, as in the guide.
            .when(current, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(10.))
                        .border_2()
                        .border_color(rgba(0xffffff8c)),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.play_channel(index, cx)));
        // Rows of a uniform list are all one height: the gap is inside it.
        div().w_full().h(px(CHANNEL_ROW_HEIGHT)).pb(px(4.)).child(row).into_any_element()
    }

    fn group_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(tv) = self.tv.as_ref() else { return div().into_any_element() };
        let choices = tv.filter_choices();
        let selected = tv.filter.clone();
        let editable = tv.layout.shown.len() + tv.layout.hidden_count() > 0;
        let subtitle = match tv.layout.hidden_count() {
            0 => format!("{} categories", tv.layout.shown.len()),
            n => format!("{} categories · {n} hidden", tv.layout.shown.len()),
        };
        let header = self.panel_header("Categories", subtitle, Some(Page::Channels), cx);
        let rows = choices.into_iter().enumerate().map(|(i, (filter, count))| {
            let chosen = filter == selected;
            let label = filter.label("All channels");
            let favourites = filter == Filter::Favourites;
            div()
                .id(ElementId::named_usize("group", i))
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(38.))
                .px_3()
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .when(chosen, |el| el.bg(theme::selected()))
                .when(favourites, |el| el.child(icon(Icon::StarFilled, 12.)))
                .child(div().flex_1().min_w_0().truncate().text_sm().child(label))
                .child(div().text_xs().text_color(theme::text_muted()).child(count.to_string()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_filter(filter.clone());
                    if let Some(tv) = this.tv.as_mut() {
                        tv.page = Page::Channels;
                    }
                    cx.notify();
                }))
        });
        let edit = editable.then(|| {
            div().flex_none().px_4().py_3().border_t_1().border_color(rgba(0xffffff14)).child(
                div()
                    .id("groups-edit")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .px_3()
                    .py(px(5.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .bg(theme::hover())
                    .hover(|s| s.bg(theme::pressed()))
                    .child(icon(Icon::Grip, 14.))
                    .child("Hide & Reorder Categories")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(tv) = this.tv.as_mut() {
                            tv.page = Page::EditGroups;
                        }
                        cx.notify();
                    })),
            )
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .child(
                div()
                    .id("group-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .pb_2()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(rows),
            )
            .children(edit)
            .into_any_element()
    }

    fn schedule(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let now_time = epg::now();
        let Some(tv) = self.tv.as_ref() else { return div().into_any_element() };
        let Some(channel) = tv.list.channels.get(index).cloned() else {
            return div().into_any_element();
        };
        let playing = tv.current == index;
        let expanded = tv.expanded;
        let scroll = tv.schedule_scroll.clone();
        let schedule: Vec<Programme> =
            tv.guide().map(|g| g.schedule(&channel).to_vec()).unwrap_or_default();
        let subtitle = if playing {
            "Playing now".to_owned()
        } else {
            channel.group.clone().unwrap_or_default()
        };
        let header = self.panel_header(channel.name.clone(), subtitle, Some(Page::Channels), cx);

        let today = epg::local_day(now_time);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut day = None;
        for (i, p) in schedule.iter().enumerate() {
            let d = epg::local_day(p.start);
            if day != Some(d) {
                day = Some(d);
                rows.push(
                    div()
                        .px_2()
                        .pt_3()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_muted())
                        .child(epg::day_label(d, today).to_uppercase())
                        .into_any_element(),
                );
            }
            rows.push(programme_row(i, p, now_time, expanded == Some(p.start), cx));
        }
        if schedule.is_empty() {
            rows.push(
                div()
                    .px_2()
                    .py_6()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child("The guide has nothing for this channel.")
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .when(!playing, |el| {
                el.child(
                    div()
                        .id("schedule-watch")
                        .mx_3()
                        .mb_2()
                        .py(px(7.))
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
                        .child("Watch")
                        .on_click(cx.listener(move |this, _, _, cx| this.play_channel(index, cx))),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("schedule-scroll")
                            .track_scroll(&scroll)
                            .flex_1()
                            .overflow_y_scroll()
                            .px_2()
                            .pb_2()
                            .flex()
                            .flex_col()
                            .children(rows),
                    )
                    .child(scrollbar("schedule-bar", scroll.clone())),
            )
            .into_any_element()
    }
}

/// A logo, or the channel's initials on a tile while there's none.
fn channel_logo(index: usize, name: &str, logo: Option<PathBuf>) -> AnyElement {
    let initials: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .collect::<String>()
        .to_uppercase();
    let tile = move || {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text_muted())
            .child(initials.clone())
            .into_any_element()
    };
    div()
        .id(ElementId::named_usize("logo", index))
        .size_full()
        .p(px(4.))
        .rounded(px(8.))
        .bg(rgba(0xffffff14))
        .overflow_hidden()
        .map(|el| match logo {
            Some(path) => el.child(
                img(path)
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain)
                    .with_fallback(tile.clone()),
            ),
            None => el.child(tile()),
        })
        .into_any_element()
}

fn programme_row(
    i: usize,
    p: &Programme,
    now: i64,
    expanded: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let on = p.is_on(now);
    let past = p.stop <= now;
    let start = p.start;
    let open = expanded || on;
    let title_line = match &p.subtitle {
        Some(sub) => format!("{} · {sub}", p.title),
        None => p.title.clone(),
    };
    div()
        .id(ElementId::named_usize("programme", i))
        .flex()
        .gap_3()
        .px_2()
        .py(px(8.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .when(on, |el| el.bg(theme::selected()))
        .when(past, |el| el.opacity(0.5))
        .child(
            div()
                .w(px(44.))
                .flex_none()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on { theme::text() } else { theme::text_muted() })
                .child(epg::clock(p.start)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .text_sm()
                        .when(on, |el| el.font_weight(FontWeight::MEDIUM))
                        .when(!open, |el| el.truncate())
                        .child(title_line),
                )
                .when(on, |el| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(
                                div().flex_1().h(px(2.)).rounded_full().bg(theme::track()).child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .w(relative(p.progress(now)))
                                        .bg(theme::text()),
                                ),
                            )
                            .child(format!("until {}", epg::clock(p.stop))),
                    )
                })
                .children(p.category.clone().filter(|_| open).map(|category| {
                    div().text_xs().text_color(theme::text_muted()).child(category)
                }))
                .children(
                    p.description
                        .clone()
                        .filter(|_| open)
                        .map(|desc| div().text_xs().text_color(rgba(0xffffffb3)).child(desc)),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(tv) = this.tv.as_mut() {
                tv.expanded = if tv.expanded == Some(start) { None } else { Some(start) };
            }
            cx.notify();
        }))
        .into_any_element()
}
