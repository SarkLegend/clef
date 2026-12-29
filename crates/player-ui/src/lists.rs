use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    fmt::Write as _,
    num::NonZeroUsize,
    path::Path,
};

use iced::advanced::{
    Clipboard, Layout, Shell, Widget,
    layout::{self, Limits},
    mouse::{self, Click, click::Kind as ClickKind},
    overlay, renderer,
    svg::{self, Svg},
    text::{self, Paragraph as _},
    widget::tree::{self, Tree},
};
use iced::{
    Alignment, Color, Element, Length, Point, Rectangle, Shadow, Size, Theme, Vector, border,
    keyboard::{self, Key, key::Named},
    touch,
    widget::text::{Alignment as TextAlignment, LineHeight, Shaping, Wrapping},
};
use lru::LruCache;
use player_core::{ListedTrack, format_label, is_playable_path};

use crate::{
    Message, Player, icons,
    library::{display_title, non_empty},
    view::{DIM, MINT, MUTED, RAISED, STRONG, TEXT, TINT, write_time},
};

const MENU_PANEL: Color = iced::color!(0x1b_1e_24);
const MENU_LINE: Color = iced::color!(0x30_35_3e);
const MENU_WIDTH: f32 = 192.0;
const MENU_ITEM_HEIGHT: f32 = 32.0;
const MENU_PADDING_Y: f32 = 6.0;
const MENU_PADDING_X: f32 = 12.0;

#[cfg(windows)]
const REVEAL_LABEL: &str = "Reveal in Explorer";
#[cfg(target_os = "macos")]
const REVEAL_LABEL: &str = "Reveal in Finder";
#[cfg(all(unix, not(target_os = "macos")))]
const REVEAL_LABEL: &str = "Show in File Manager";

pub const ROW: f32 = 44.0;
pub const FOLDER_ROW: f32 = 34.0;

const TRACK_PADDING_X: f32 = 12.0;
const TRACK_SPACING: f32 = 10.0;
const COL_NUM: f32 = 30.0;
const COL_FMT: f32 = 64.0;
const COL_TIME: f32 = 58.0;
const TRACK_CACHE_CAP: usize = 256;

const FOLDER_ITEM_HEIGHT: f32 = 32.0;
const FOLDER_PADDING_X: f32 = 7.0;
const FOLDER_ARROW_WIDTH: f32 = 21.0;
const FOLDER_ICON_SIZE: f32 = 15.0;
const FOLDER_SPACING: f32 = 7.0;
const FOLDER_INDENT_STEP: f32 = 11.0;
const FOLDER_MAX_DEPTH: u32 = 7;
const FOLDER_CACHE_CAP: usize = 128;

const ELLIPSIS: &str = "\u{2026}";

pub fn track_list(player: &Player) -> Element<'_, Message> {
    Element::new(TrackList { player })
}

pub fn folder_tree(player: &Player) -> Element<'_, Message> {
    Element::new(FolderTree { player })
}

fn cache_cap(size: usize) -> NonZeroUsize {
    NonZeroUsize::new(size).unwrap_or(NonZeroUsize::MIN)
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Iced uses f32 pixel coordinates; visible row ranges are clamped to slice lengths"
)]
fn visible_range(
    viewport: &Rectangle,
    bounds: &Rectangle,
    row_height: f32,
    count: usize,
) -> (usize, usize) {
    if count == 0 || row_height <= 0.0 {
        return (0, 0);
    }
    let rel_top = (viewport.y - bounds.y).max(0.0);
    let rel_bottom = (viewport.y + viewport.height - bounds.y).max(0.0);
    let first = (rel_top / row_height).floor() as usize;
    let last = (rel_bottom / row_height).ceil() as usize;
    (first.min(count), last.min(count))
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Cursor positions inside bounds have non-negative offsets bounded by the row count"
)]
fn row_at(pos: Point, bounds: &Rectangle, row_height: f32, count: usize) -> Option<usize> {
    if !bounds.contains(pos) || row_height <= 0.0 {
        return None;
    }
    let index = ((pos.y - bounds.y) / row_height).floor() as usize;
    (index < count).then_some(index)
}

fn shape_line<P: text::Paragraph>(
    content: &str,
    size: f32,
    font: P::Font,
    align_x: TextAlignment,
) -> P {
    P::with_text(text::Text {
        content,
        bounds: Size::new(f32::INFINITY, f32::INFINITY),
        size: size.into(),
        line_height: LineHeight::default(),
        font,
        align_x,
        align_y: Alignment::Start.into(),
        shaping: Shaping::Auto,
        wrapping: Wrapping::None,
    })
}

#[derive(Default)]
struct FitScratch {
    boundaries: Vec<usize>,
    buffer: String,
}

fn shape_fitted_with<P: text::Paragraph>(
    content: &str,
    size: f32,
    font: P::Font,
    max_width: f32,
    scratch: &mut FitScratch,
) -> P {
    let full = shape_line::<P>(content, size, font, TextAlignment::Left);
    if content.is_empty() || full.min_width() <= max_width {
        return full;
    }
    if max_width <= 0.0 {
        return shape_line::<P>("", size, font, TextAlignment::Left);
    }
    let ellipsis = shape_line::<P>(ELLIPSIS, size, font, TextAlignment::Left);
    if ellipsis.min_width() > max_width {
        return shape_line::<P>("", size, font, TextAlignment::Left);
    }
    scratch.boundaries.clear();
    scratch
        .boundaries
        .extend(content.char_indices().map(|(i, _)| i));
    if scratch.boundaries.len() <= 1 {
        return ellipsis;
    }
    let mut lo = 1_usize;
    let mut hi = scratch.boundaries.len() - 1;
    let mut best = ellipsis;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        scratch.buffer.clear();
        scratch.buffer.push_str(&content[..scratch.boundaries[mid]]);
        scratch.buffer.push_str(ELLIPSIS);
        let candidate = shape_line::<P>(&scratch.buffer, size, font, TextAlignment::Left);
        if candidate.min_width() <= max_width {
            best = candidate;
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    best
}

#[cfg(test)]
pub(crate) fn shape_fitted<P: text::Paragraph>(
    content: &str,
    size: f32,
    font: P::Font,
    max_width: f32,
) -> P {
    let mut scratch = FitScratch::default();
    shape_fitted_with(content, size, font, max_width, &mut scratch)
}

struct TrackColumns {
    num_x: f32,
    title_x: f32,
    title_w: f32,
    artist_x: f32,
    artist_w: f32,
    fmt_x: f32,
    time_x: f32,
}

impl TrackColumns {
    fn from_width(width: f32) -> Self {
        let inner_w = (width - TRACK_PADDING_X * 2.0).max(0.0);
        let fixed = COL_NUM + COL_FMT + COL_TIME + TRACK_SPACING * 4.0;
        let flex = (inner_w - fixed).max(0.0);
        let title_w = flex * (3.0 / 5.0);
        let artist_w = flex * (2.0 / 5.0);
        let num_x = TRACK_PADDING_X;
        let title_x = num_x + COL_NUM + TRACK_SPACING;
        let artist_x = title_x + title_w + TRACK_SPACING;
        let fmt_x = artist_x + artist_w + TRACK_SPACING;
        let time_x = fmt_x + COL_FMT + TRACK_SPACING;
        Self {
            num_x,
            title_x,
            title_w,
            artist_x,
            artist_w,
            fmt_x,
            time_x,
        }
    }
}

struct CachedTrackRow<P> {
    display_index: usize,
    had_tags: bool,
    index_para: P,
    title_para: P,
    folder_para: Option<P>,
    artist_para: P,
    format_para: P,
    duration_para: P,
}

struct TrackRowCache<P> {
    list_revision: u64,
    title_w_bits: u32,
    artist_w_bits: u32,
    rows: LruCache<usize, CachedTrackRow<P>>,
    scratch: FitScratch,
    label: String,
}

impl<P> TrackRowCache<P> {
    fn new() -> Self {
        Self {
            list_revision: u64::MAX,
            title_w_bits: 0,
            artist_w_bits: 0,
            rows: LruCache::new(cache_cap(TRACK_CACHE_CAP)),
            scratch: FitScratch::default(),
            label: String::with_capacity(16),
        }
    }

    fn sync_key(&mut self, list_revision: u64, title_w: f32, artist_w: f32) {
        let title_w_bits = title_w.to_bits();
        let artist_w_bits = artist_w.to_bits();
        if self.list_revision != list_revision
            || self.title_w_bits != title_w_bits
            || self.artist_w_bits != artist_w_bits
        {
            self.list_revision = list_revision;
            self.title_w_bits = title_w_bits;
            self.artist_w_bits = artist_w_bits;
            self.rows.clear();
        }
    }
}

struct TrackListState<P> {
    previous_click: Option<Click>,
    last_row: Option<usize>,
    hovered: Cell<Option<usize>>,
    menu_hover: Option<usize>,
    cache: RefCell<TrackRowCache<P>>,
}

impl<P> Default for TrackListState<P> {
    fn default() -> Self {
        Self {
            previous_click: None,
            last_row: None,
            hovered: Cell::new(None),
            menu_hover: None,
            cache: RefCell::new(TrackRowCache::new()),
        }
    }
}

struct TrackList<'a> {
    player: &'a Player,
}

impl<Renderer> Widget<Message, Theme, Renderer> for TrackList<'_>
where
    Renderer: renderer::Renderer + text::Renderer<Font = iced::Font> + svg::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<TrackListState<Renderer::Paragraph>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TrackListState::<Renderer::Paragraph>::default())
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "Track counts fit cleanly inside f32 pixel extents for UI display"
    )]
    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fill,
            Length::Fixed(self.player.library.rows.len() as f32 * ROW),
        )
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "Track counts fit cleanly inside f32 pixel extents for UI display"
    )]
    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> layout::Node {
        let width = limits
            .resolve(Length::Fill, Length::Shrink, Size::ZERO)
            .width;
        layout::Node::new(Size::new(
            width,
            self.player.library.rows.len() as f32 * ROW,
        ))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let rows = &self.player.library.rows;
        let state = tree
            .state
            .downcast_mut::<TrackListState<Renderer::Paragraph>>();
        match event {
            iced::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let next_hover = if self.player.context_menu.is_some() {
                    None
                } else {
                    cursor
                        .position_over(*viewport)
                        .and_then(|pos| row_at(pos, &bounds, ROW, rows.len()))
                };
                if state.hovered.get() != next_hover {
                    state.hovered.set(next_hover);
                    shell.request_redraw();
                }
                return;
            }
            iced::Event::Mouse(mouse::Event::CursorLeft) => {
                if state.hovered.take().is_some() {
                    shell.request_redraw();
                }
                return;
            }
            _ => {}
        }
        if shell.is_event_captured() {
            return;
        }
        let is_right = matches!(
            event,
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
        );
        let is_left = matches!(
            event,
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | iced::Event::Touch(touch::Event::FingerPressed { .. })
        );
        if !is_left && !is_right {
            return;
        }
        let Some(pos) = cursor.position_over(*viewport) else {
            return;
        };
        let Some(row) = row_at(pos, &bounds, ROW, rows.len()) else {
            return;
        };
        let Some(entry) = self.player.library.tracks.get(rows[row]) else {
            return;
        };
        let path = entry.path.clone();
        if is_right {
            state.hovered.set(None);
            state.menu_hover = None;
            shell.publish(Message::OpenTrackMenu(path, pos));
            shell.capture_event();
            return;
        }
        shell.publish(Message::Select(path.clone()));
        let new_click = Click::new(pos, mouse::Button::Left, state.previous_click);
        if new_click.kind() == ClickKind::Double && state.last_row == Some(row) {
            shell.publish(Message::PlayFrom(path));
        }
        state.previous_click = Some(new_click);
        state.last_row = Some(row);
        shell.capture_event();
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        _layout: Layout<'b>,
        _renderer: &Renderer,
        _viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let menu = self.player.context_menu.as_ref()?;
        let state = tree
            .state
            .downcast_mut::<TrackListState<Renderer::Paragraph>>();
        let mut items = Vec::with_capacity(4);
        items.push(("Play", Message::PlayFrom(menu.path.clone())));
        if is_playable_path(&menu.path) {
            items.push(("Play Next", Message::PlayNext(menu.path.clone())));
        }
        items.push((REVEAL_LABEL, Message::RevealTrack(menu.path.clone())));
        items.push(("Copy path", Message::CopyPath(menu.path.clone())));
        Some(overlay::Element::new(Box::new(TrackMenuOverlay {
            origin: menu.position + translation,
            items,
            hovered: &mut state.menu_hover,
        })))
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let Some(pos) = cursor.position_over(*viewport) else {
            return mouse::Interaction::None;
        };
        if row_at(pos, &layout.bounds(), ROW, self.player.library.rows.len()).is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "Visible row offsets fit cleanly inside f32 pixel coordinates"
    )]
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let library = &self.player.library;
        let count = library.rows.len();
        let bounds = layout.bounds();
        let state = tree
            .state
            .downcast_ref::<TrackListState<Renderer::Paragraph>>();
        // Derive hover from the live cursor so wheel scrolls and list mutations
        // never leave a highlight pinned to a stale row index.
        let hovered_row = if self.player.context_menu.is_some() {
            None
        } else {
            cursor
                .position_over(*viewport)
                .and_then(|pos| row_at(pos, &bounds, ROW, count))
        };
        state.hovered.set(hovered_row);
        let (first, end) = visible_range(viewport, &bounds, ROW, count);
        if first >= end {
            return;
        }
        let cols = TrackColumns::from_width(bounds.width);
        let title_fit = (cols.title_w - 1.0).max(0.0);
        let artist_fit = (cols.artist_w - 1.0).max(0.0);
        let Ok(mut cache) = state.cache.try_borrow_mut() else {
            return;
        };
        cache.sync_key(library.list_revision, title_fit, artist_fit);

        let current_path = self.player.state.track.as_deref();
        let selected_path = library.selected.as_deref();

        for display_index in first..end {
            let source_index = library.rows[display_index];
            let Some(entry) = library.tracks.get(source_index) else {
                continue;
            };
            let path = entry.path.as_path();
            let current = current_path == Some(path);
            let selected = selected_path == Some(path);
            let hovered = hovered_row == Some(display_index);
            let tag = library.tags.get(path);
            let has_tags = tag.is_some();
            let row_y = bounds.y + display_index as f32 * ROW;

            if current || selected || hovered {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle::new(
                            Point::new(bounds.x, row_y),
                            Size::new(bounds.width, ROW),
                        ),
                        border: border::rounded(7),
                        shadow: Shadow::default(),
                        snap: true,
                    },
                    if current {
                        TINT
                    } else if selected {
                        RAISED
                    } else {
                        Color { a: 0.6, ..RAISED }
                    },
                );
            }

            let needs_build = cache
                .rows
                .peek(&source_index)
                .is_none_or(|row| row.display_index != display_index || row.had_tags != has_tags);
            if needs_build {
                let cache_ref = &mut *cache;
                let row = build_track_row::<Renderer::Paragraph>(
                    entry,
                    tag,
                    display_index,
                    title_fit,
                    artist_fit,
                    &mut cache_ref.scratch,
                    &mut cache_ref.label,
                );
                cache_ref.rows.put(source_index, row);
            }
            let Some(cached) = cache.rows.get(&source_index) else {
                continue;
            };

            if current {
                renderer.draw_svg(
                    Svg::new(icons::WAVE.clone()).color(MINT),
                    Rectangle::new(
                        Point::new(bounds.x + cols.num_x, row_y + (ROW - 16.0) * 0.5),
                        Size::new(16.0, 16.0),
                    ),
                    *viewport,
                );
            } else {
                renderer.fill_paragraph(
                    &cached.index_para,
                    Point::new(
                        bounds.x + cols.num_x,
                        row_y + (ROW - cached.index_para.min_height()) * 0.5,
                    ),
                    DIM,
                    *viewport,
                );
            }

            let title_color = if current {
                MINT
            } else if is_playable_path(path) {
                TEXT
            } else {
                MUTED
            };
            if let Some(folder_para) = &cached.folder_para {
                let block_h = cached.title_para.min_height() + folder_para.min_height();
                let title_y = row_y + (ROW - block_h) * 0.5;
                renderer.fill_paragraph(
                    &cached.title_para,
                    Point::new(bounds.x + cols.title_x, title_y),
                    title_color,
                    *viewport,
                );
                renderer.fill_paragraph(
                    folder_para,
                    Point::new(
                        bounds.x + cols.title_x,
                        title_y + cached.title_para.min_height(),
                    ),
                    MUTED,
                    *viewport,
                );
            } else {
                renderer.fill_paragraph(
                    &cached.title_para,
                    Point::new(
                        bounds.x + cols.title_x,
                        row_y + (ROW - cached.title_para.min_height()) * 0.5,
                    ),
                    title_color,
                    *viewport,
                );
            }

            renderer.fill_paragraph(
                &cached.artist_para,
                Point::new(
                    bounds.x + cols.artist_x,
                    row_y + (ROW - cached.artist_para.min_height()) * 0.5,
                ),
                MUTED,
                *viewport,
            );

            let fmt_w = cached.format_para.min_width();
            let fmt_h = cached.format_para.min_height();
            let pill_w = (fmt_w + 14.0).min(COL_FMT);
            let pill_h = (fmt_h + 6.0).min(ROW - 4.0);
            let pill_x = bounds.x + cols.fmt_x;
            let pill_y = row_y + (ROW - pill_h) * 0.5;
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle::new(Point::new(pill_x, pill_y), Size::new(pill_w, pill_h)),
                    border: border::rounded(5),
                    shadow: Shadow::default(),
                    snap: true,
                },
                if current { TINT } else { RAISED },
            );
            renderer.fill_paragraph(
                &cached.format_para,
                Point::new(
                    pill_x + (pill_w - fmt_w) * 0.5,
                    pill_y + (pill_h - fmt_h) * 0.5,
                ),
                if current { MINT } else { MUTED },
                *viewport,
            );

            let dur_w = cached.duration_para.min_width();
            renderer.fill_paragraph(
                &cached.duration_para,
                Point::new(
                    bounds.x + cols.time_x + COL_TIME - dur_w,
                    row_y + (ROW - cached.duration_para.min_height()) * 0.5,
                ),
                MUTED,
                *viewport,
            );
        }
    }
}

struct TrackMenuOverlay<'a> {
    origin: Point,
    items: Vec<(&'static str, Message)>,
    hovered: &'a mut Option<usize>,
}

impl<Renderer> iced::advanced::Overlay<Message, Theme, Renderer> for TrackMenuOverlay<'_>
where
    Renderer: renderer::Renderer + text::Renderer<Font = iced::Font>,
{
    #[allow(clippy::cast_precision_loss, reason = "Menu has at most 4 items")]
    fn layout(&mut self, _renderer: &Renderer, bounds: Size) -> layout::Node {
        let height = self.items.len() as f32 * MENU_ITEM_HEIGHT + MENU_PADDING_Y * 2.0;
        let max_x = (bounds.width - MENU_WIDTH - 8.0).max(8.0);
        let max_y = (bounds.height - height - 8.0).max(8.0);
        let pos = Point::new(
            self.origin.x.clamp(8.0, max_x),
            self.origin.y.clamp(8.0, max_y),
        );
        layout::Node::new(Size::new(MENU_WIDTH, height)).move_to(pos)
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Cursor offset is inside menu bounds and bounded by item count"
    )]
    fn update(
        &mut self,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let bounds = layout.bounds();
        let inner_y = bounds.y + MENU_PADDING_Y;
        let item_at = |pos: Point| -> Option<usize> {
            if !bounds.contains(pos) || pos.y < inner_y {
                return None;
            }
            let idx = ((pos.y - inner_y) / MENU_ITEM_HEIGHT).floor() as usize;
            (idx < self.items.len()).then_some(idx)
        };
        match event {
            iced::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let next = cursor.position().and_then(item_at);
                if *self.hovered != next {
                    *self.hovered = next;
                    shell.request_redraw();
                }
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position()
                    && let Some(idx) = item_at(pos)
                {
                    let (_, msg) = &self.items[idx];
                    shell.publish(msg.clone());
                    shell.capture_event();
                } else {
                    shell.publish(Message::CloseTrackMenu);
                    shell.capture_event();
                }
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if !cursor.position().is_some_and(|pos| bounds.contains(pos)) {
                    shell.publish(Message::CloseTrackMenu);
                }
            }
            iced::Event::Mouse(mouse::Event::WheelScrolled { .. }) => {
                shell.publish(Message::CloseTrackMenu);
            }
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Escape),
                ..
            }) => {
                shell.publish(Message::CloseTrackMenu);
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor
            .position()
            .is_some_and(|pos| layout.bounds().contains(pos))
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }

    #[allow(clippy::cast_precision_loss, reason = "Menu has at most 4 items")]
    fn draw(
        &self,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        renderer.with_layer(bounds, |renderer| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    border: border::rounded(8).width(1).color(MENU_LINE),
                    shadow: Shadow {
                        color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
                        offset: Vector::new(0.0, 6.0),
                        blur_radius: 16.0,
                    },
                    snap: true,
                },
                MENU_PANEL,
            );
            for (idx, (label, _)) in self.items.iter().enumerate() {
                let item_y = bounds.y + MENU_PADDING_Y + idx as f32 * MENU_ITEM_HEIGHT;
                if *self.hovered == Some(idx) {
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: Rectangle::new(
                                Point::new(bounds.x + 5.0, item_y + 2.0),
                                Size::new(bounds.width - 10.0, MENU_ITEM_HEIGHT - 4.0),
                            ),
                            border: border::rounded(5),
                            shadow: Shadow::default(),
                            snap: true,
                        },
                        RAISED,
                    );
                }
                let para = shape_line::<Renderer::Paragraph>(
                    label,
                    13.0,
                    iced::Font::DEFAULT,
                    TextAlignment::Left,
                );
                renderer.fill_paragraph(
                    &para,
                    Point::new(
                        bounds.x + MENU_PADDING_X,
                        item_y + (MENU_ITEM_HEIGHT - para.min_height()) * 0.5,
                    ),
                    TEXT,
                    bounds,
                );
            }
        });
    }
}

pub(crate) fn track_row_labels<'a>(
    path: &'a Path,
    info: Option<&'a player_core::TrackMetadata>,
) -> (Cow<'a, str>, &'a str) {
    (
        display_title(path, info),
        non_empty(info.and_then(|tag| tag.artist.as_deref())).unwrap_or("—"),
    )
}

fn build_track_row<P: text::Paragraph<Font = iced::Font>>(
    entry: &ListedTrack,
    info: Option<&player_core::TrackMetadata>,
    display_index: usize,
    title_fit: f32,
    artist_fit: f32,
    scratch: &mut FitScratch,
    label: &mut String,
) -> CachedTrackRow<P> {
    let path = entry.path.as_path();
    let (title, artist) = track_row_labels(path, info);
    let fmt_label = format_label(path);

    label.clear();
    let _ = write!(label, "{}", display_index + 1);
    let index_para = shape_fitted_with::<P>(
        label,
        12.0,
        iced::Font::DEFAULT,
        (COL_NUM - 1.0).max(0.0),
        scratch,
    );
    let title_para = shape_fitted_with::<P>(&title, 14.0, STRONG, title_fit, scratch);
    let folder_para = (!entry.relative_folder.is_empty()).then(|| {
        shape_fitted_with::<P>(
            &entry.relative_folder,
            11.0,
            iced::Font::DEFAULT,
            title_fit,
            scratch,
        )
    });
    let artist_para =
        shape_fitted_with::<P>(artist, 13.0, iced::Font::DEFAULT, artist_fit, scratch);
    let format_para =
        shape_fitted_with::<P>(&fmt_label, 11.0, STRONG, (COL_FMT - 14.0).max(0.0), scratch);
    let duration_text: &str = if let Some(dur) = info.and_then(|tag| tag.duration) {
        label.clear();
        write_time(label, dur);
        label.as_str()
    } else {
        "—"
    };
    let duration_para = shape_fitted_with::<P>(
        duration_text,
        13.0,
        iced::Font::DEFAULT,
        (COL_TIME - 1.0).max(0.0),
        scratch,
    );

    CachedTrackRow {
        display_index,
        had_tags: info.is_some(),
        index_para,
        title_para,
        folder_para,
        artist_para,
        format_para,
        duration_para,
    }
}

struct CachedFolderRow<P> {
    name_para: P,
    count_para: P,
}

struct FolderRowCache<P> {
    folders_revision: u64,
    width_bits: u32,
    rows: LruCache<usize, CachedFolderRow<P>>,
    scratch: FitScratch,
    label: String,
}

impl<P> FolderRowCache<P> {
    fn new() -> Self {
        Self {
            folders_revision: u64::MAX,
            width_bits: 0,
            rows: LruCache::new(cache_cap(FOLDER_CACHE_CAP)),
            scratch: FitScratch::default(),
            label: String::with_capacity(16),
        }
    }

    fn sync_key(&mut self, folders_revision: u64, width: f32) {
        let width_bits = width.to_bits();
        if self.folders_revision != folders_revision || self.width_bits != width_bits {
            self.folders_revision = folders_revision;
            self.width_bits = width_bits;
            self.rows.clear();
        }
    }
}

struct FolderTreeState<P> {
    hovered: Cell<Option<usize>>,
    cache: RefCell<FolderRowCache<P>>,
}

impl<P> Default for FolderTreeState<P> {
    fn default() -> Self {
        Self {
            hovered: Cell::new(None),
            cache: RefCell::new(FolderRowCache::new()),
        }
    }
}

struct FolderTree<'a> {
    player: &'a Player,
}

impl<Renderer> Widget<Message, Theme, Renderer> for FolderTree<'_>
where
    Renderer: renderer::Renderer + text::Renderer<Font = iced::Font> + svg::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<FolderTreeState<Renderer::Paragraph>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(FolderTreeState::<Renderer::Paragraph>::default())
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "Folder counts fit cleanly inside f32 pixel extents for UI display"
    )]
    fn size(&self) -> Size<Length> {
        let count = self.player.library.visible_folders.len();
        let height = if count == 0 {
            0.0
        } else {
            count as f32 * FOLDER_ROW - (FOLDER_ROW - FOLDER_ITEM_HEIGHT)
        };
        Size::new(Length::Fill, Length::Fixed(height))
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "Folder counts fit cleanly inside f32 pixel extents for UI display"
    )]
    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> layout::Node {
        let count = self.player.library.visible_folders.len();
        let height = if count == 0 {
            0.0
        } else {
            count as f32 * FOLDER_ROW - (FOLDER_ROW - FOLDER_ITEM_HEIGHT)
        };
        let width = limits
            .resolve(Length::Fill, Length::Shrink, Size::ZERO)
            .width;
        layout::Node::new(Size::new(width, height))
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "Folder indentation depth is clamped to 0..=7"
    )]
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let folders = &self.player.library.visible_folders;
        let bounds = layout.bounds();
        let state = tree
            .state
            .downcast_mut::<FolderTreeState<Renderer::Paragraph>>();

        match event {
            iced::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let next_hover = cursor
                    .position_over(*viewport)
                    .and_then(|pos| row_at(pos, &bounds, FOLDER_ROW, folders.len()));
                if state.hovered.get() != next_hover {
                    state.hovered.set(next_hover);
                    shell.request_redraw();
                }
            }
            iced::Event::Mouse(mouse::Event::CursorLeft) => {
                if state.hovered.take().is_some() {
                    shell.request_redraw();
                }
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | iced::Event::Touch(touch::Event::FingerPressed { .. }) => {
                if shell.is_event_captured() {
                    return;
                }
                let Some(pos) = cursor.position_over(*viewport) else {
                    return;
                };
                let Some(row) = row_at(pos, &bounds, FOLDER_ROW, folders.len()) else {
                    return;
                };
                let folder = &folders[row];
                let indent = FOLDER_INDENT_STEP * folder.depth.min(FOLDER_MAX_DEPTH) as f32;
                let arrow_x = bounds.x + indent;
                let button_x = arrow_x + FOLDER_ARROW_WIDTH;
                if folder.has_children && pos.x >= arrow_x && pos.x < button_x {
                    shell.publish(Message::Collapse(folder.path.to_path_buf()));
                    shell.capture_event();
                } else if pos.x >= button_x {
                    shell.publish(Message::Folder(folder.path.to_path_buf()));
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let Some(pos) = cursor.position_over(*viewport) else {
            return mouse::Interaction::None;
        };
        if row_at(
            pos,
            &layout.bounds(),
            FOLDER_ROW,
            self.player.library.visible_folders.len(),
        )
        .is_some()
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "Visible row offsets and clamped depths fit cleanly inside f32 pixel coordinates"
    )]
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let library = &self.player.library;
        let folders = &library.visible_folders;
        let count = folders.len();
        let bounds = layout.bounds();
        let state = tree
            .state
            .downcast_ref::<FolderTreeState<Renderer::Paragraph>>();
        let hovered_row = cursor
            .position_over(*viewport)
            .and_then(|pos| row_at(pos, &bounds, FOLDER_ROW, count));
        state.hovered.set(hovered_row);
        let (first, end) = visible_range(viewport, &bounds, FOLDER_ROW, count);
        if first >= end {
            return;
        }
        let Ok(mut cache) = state.cache.try_borrow_mut() else {
            return;
        };
        cache.sync_key(library.folders_revision, bounds.width);

        let selected: Option<&Path> = self.player.state.selected_folder.as_deref();
        for (offset, folder) in folders[first..end].iter().enumerate() {
            let index = first + offset;
            let active = selected == Some(folder.path.as_ref());
            let hovered = hovered_row == Some(index);
            let icon_color = if active { MINT } else { MUTED };
            let text_color = if active { MINT } else { TEXT };
            let row_y = bounds.y + index as f32 * FOLDER_ROW;
            let indent = FOLDER_INDENT_STEP * folder.depth.min(FOLDER_MAX_DEPTH) as f32;
            let arrow_x = bounds.x + indent;
            let btn_x = arrow_x + FOLDER_ARROW_WIDTH;
            let btn_w = (bounds.width - indent - FOLDER_ARROW_WIDTH).max(0.0);

            if folder.has_children {
                let arrow_handle = if folder.expanded {
                    icons::OPEN.clone()
                } else {
                    icons::CLOSED.clone()
                };
                renderer.draw_svg(
                    Svg::new(arrow_handle).color(icon_color),
                    Rectangle::new(
                        Point::new(
                            arrow_x + (FOLDER_ARROW_WIDTH - FOLDER_ICON_SIZE) * 0.5,
                            row_y + (FOLDER_ITEM_HEIGHT - FOLDER_ICON_SIZE) * 0.5,
                        ),
                        Size::new(FOLDER_ICON_SIZE, FOLDER_ICON_SIZE),
                    ),
                    *viewport,
                );
            }

            if active || hovered {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle::new(
                            Point::new(btn_x, row_y),
                            Size::new(btn_w, FOLDER_ITEM_HEIGHT),
                        ),
                        border: border::rounded(8),
                        shadow: Shadow::default(),
                        snap: true,
                    },
                    if active { TINT } else { RAISED },
                );
            }

            if cache.rows.peek(&index).is_none() {
                let cache_ref = &mut *cache;
                cache_ref.label.clear();
                let _ = write!(cache_ref.label, "{}", folder.track_count);
                let count_para = shape_line::<Renderer::Paragraph>(
                    &cache_ref.label,
                    12.0,
                    iced::Font::DEFAULT,
                    TextAlignment::Left,
                );
                let reserved = FOLDER_PADDING_X * 2.0
                    + FOLDER_ICON_SIZE
                    + FOLDER_SPACING * 2.0
                    + count_para.min_width()
                    + 1.0;
                let name_fit = (btn_w - reserved).max(0.0);
                let name_para = shape_fitted_with::<Renderer::Paragraph>(
                    &folder.name,
                    13.0,
                    iced::Font::DEFAULT,
                    name_fit,
                    &mut cache_ref.scratch,
                );
                cache_ref.rows.put(
                    index,
                    CachedFolderRow {
                        name_para,
                        count_para,
                    },
                );
            }
            let Some(cached) = cache.rows.get(&index) else {
                continue;
            };

            let folder_icon_x = btn_x + FOLDER_PADDING_X;
            renderer.draw_svg(
                Svg::new(icons::FOLDER.clone()).color(icon_color),
                Rectangle::new(
                    Point::new(
                        folder_icon_x,
                        row_y + (FOLDER_ITEM_HEIGHT - FOLDER_ICON_SIZE) * 0.5,
                    ),
                    Size::new(FOLDER_ICON_SIZE, FOLDER_ICON_SIZE),
                ),
                *viewport,
            );

            let name_x = folder_icon_x + FOLDER_ICON_SIZE + FOLDER_SPACING;
            renderer.fill_paragraph(
                &cached.name_para,
                Point::new(
                    name_x,
                    row_y + (FOLDER_ITEM_HEIGHT - cached.name_para.min_height()) * 0.5,
                ),
                text_color,
                *viewport,
            );

            let count_w = cached.count_para.min_width();
            let count_x = btn_x + btn_w - FOLDER_PADDING_X - count_w;
            if count_x >= name_x {
                renderer.fill_paragraph(
                    &cached.count_para,
                    Point::new(
                        count_x,
                        row_y + (FOLDER_ITEM_HEIGHT - cached.count_para.min_height()) * 0.5,
                    ),
                    icon_color,
                    *viewport,
                );
            }
        }
    }
}
