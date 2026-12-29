use std::{borrow::Cow, fmt::Write, path::Path, time::Duration};

use iced::{
    Center, Color, ContentFit, Element, Fill, Font, Length, Right, Shadow, Theme,
    advanced::text::IntoFragment,
    border, color, font,
    widget::{
        Space, button, column, container, pick_list, row, scrollable, slider, stack, text,
        text_input, toggler, tooltip, vertical_slider,
    },
};
use player_core::{
    EQ_MAX_DB, EQ_MIN_DB, EqPreset, PlaybackState, QueueEntryKind, RepeatMode, ReplayGainMode,
    format_label,
};

use crate::{
    FILTER, Message, Player, TITLE, TRACKS, TrackNav,
    icons::{
        ADD, DISMISS, DOWN, EQ, MUTE, NEXT, ONE, PAUSE, PLAY, PREV, QUEUE, REPEAT, SHUFFLE, UP,
        VOLUME, icon, logo, record,
    },
    library::{SortColumn, SortDirection, display_title, name_cow, non_empty},
    lists,
};

pub(crate) const BASE: Color = color!(0x12_14_18);
const PANEL: Color = color!(0x1b_1e_24);
pub(crate) const RAISED: Color = color!(0x28_2c_34);
const LINE: Color = color!(0x30_35_3e);
pub(crate) const TEXT: Color = color!(0xf1_f3_f6);
pub(crate) const MUTED: Color = color!(0xa2_aa_b8);
pub(crate) const DIM: Color = color!(0x78_81_8f);
pub(crate) const MINT: Color = color!(0x83_e2_c6);
pub(crate) const TINT: Color = color!(0x21_3c_38);
pub(crate) const STRONG: Font = Font {
    weight: font::Weight::Semibold,
    ..Font::DEFAULT
};
const BAND_LABELS: [&str; 10] = [
    "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];
const DB_LABELS: [&str; 49] = [
    "-12.0", "-11.5", "-11.0", "-10.5", "-10.0", "-9.5", "-9.0", "-8.5", "-8.0", "-7.5", "-7.0",
    "-6.5", "-6.0", "-5.5", "-5.0", "-4.5", "-4.0", "-3.5", "-3.0", "-2.5", "-2.0", "-1.5", "-1.0",
    "-0.5", "0.0", "+0.5", "+1.0", "+1.5", "+2.0", "+2.5", "+3.0", "+3.5", "+4.0", "+4.5", "+5.0",
    "+5.5", "+6.0", "+6.5", "+7.0", "+7.5", "+8.0", "+8.5", "+9.0", "+9.5", "+10.0", "+10.5",
    "+11.0", "+11.5", "+12.0",
];
const PERCENT_LABELS: [&str; 101] = [
    "0%", "1%", "2%", "3%", "4%", "5%", "6%", "7%", "8%", "9%", "10%", "11%", "12%", "13%", "14%",
    "15%", "16%", "17%", "18%", "19%", "20%", "21%", "22%", "23%", "24%", "25%", "26%", "27%",
    "28%", "29%", "30%", "31%", "32%", "33%", "34%", "35%", "36%", "37%", "38%", "39%", "40%",
    "41%", "42%", "43%", "44%", "45%", "46%", "47%", "48%", "49%", "50%", "51%", "52%", "53%",
    "54%", "55%", "56%", "57%", "58%", "59%", "60%", "61%", "62%", "63%", "64%", "65%", "66%",
    "67%", "68%", "69%", "70%", "71%", "72%", "73%", "74%", "75%", "76%", "77%", "78%", "79%",
    "80%", "81%", "82%", "83%", "84%", "85%", "86%", "87%", "88%", "89%", "90%", "91%", "92%",
    "93%", "94%", "95%", "96%", "97%", "98%", "99%", "100%",
];
#[cfg(target_os = "macos")]
const HINT_OPEN: &str = "Cmd+O";
#[cfg(not(target_os = "macos"))]
const HINT_OPEN: &str = "Ctrl+O";
#[cfg(target_os = "macos")]
const HINT_FILTER: &str = "Cmd+F";
#[cfg(not(target_os = "macos"))]
const HINT_FILTER: &str = "Ctrl+F";
#[cfg(target_os = "macos")]
const HINT_EQ: &str = "Cmd+E";
#[cfg(not(target_os = "macos"))]
const HINT_EQ: &str = "Ctrl+E";
#[cfg(target_os = "macos")]
const HINT_QUEUE: &str = "Cmd+U";
#[cfg(not(target_os = "macos"))]
const HINT_QUEUE: &str = "Ctrl+U";
const QUEUE_DRAWER_LIMIT: usize = 100;

type Item<'a> = Element<'a, Message>;

fn surface(color: Color, radius: f32) -> container::Style {
    container::background(color)
        .border(border::rounded(radius))
        .color(TEXT)
}

fn control(active: bool, primary: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let over = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = match (primary, active, over) {
            (true, _, true) => color!(0xaf_f3_df),
            (true, _, _) => MINT,
            (_, true, _) => TINT,
            (_, _, true) => RAISED,
            _ => Color::TRANSPARENT,
        };
        button::Style {
            background: Some(background.into()),
            border: border::rounded(8),
            text_color: if primary {
                BASE
            } else if active {
                MINT
            } else {
                TEXT
            },
            ..Default::default()
        }
    }
}

fn line<'a>(
    label: impl IntoFragment<'a>,
    size: u32,
    color: Color,
    font: Font,
    width: Length,
) -> Item<'a> {
    container(
        text(label)
            .size(size)
            .color(color)
            .font(font)
            .shaping(text::Shaping::Auto)
            .wrapping(text::Wrapping::None),
    )
    .width(width)
    .clip(true)
    .into()
}

fn divider() -> Item<'static> {
    container(Space::new())
        .width(Fill)
        .height(1)
        .style(|_| surface(LINE, 0.0))
        .into()
}

fn vertical() -> scrollable::Direction {
    scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(5).scroller_width(5))
}

fn scrollbar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    style.vertical_rail.background = None;
    style.vertical_rail.scroller.background =
        if matches!(status, scrollable::Status::Active { .. }) {
            color!(0x42_49_53)
        } else {
            DIM
        }
        .into();
    style
}

fn badge<'a>(label: impl IntoFragment<'a>, active: bool) -> Item<'a> {
    container(
        text(label)
            .size(11)
            .font(STRONG)
            .color(if active { MINT } else { MUTED }),
    )
    .padding([3, 7])
    .style(move |_| surface(if active { TINT } else { RAISED }, 5.0))
    .into()
}

fn open_folder() -> Item<'static> {
    button(
        container(
            row![
                icon(&ADD, 18, BASE),
                text("Open Folder").size(14).font(STRONG)
            ]
            .spacing(9)
            .align_y(Center),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .padding(10)
    .style(control(false, true))
    .on_press(Message::Open)
    .into()
}

fn sidebar(player: &Player) -> Item<'_> {
    let folders: Item<'_> = if player.library.root.is_some() {
        scrollable(lists::folder_tree(player))
            .direction(vertical())
            .style(scrollbar)
            .height(Fill)
            .into()
    } else {
        Space::new().height(Fill).into()
    };
    let filter = text_input("Filter tracks", &player.library.filter)
        .id(FILTER)
        .on_input(Message::Filter)
        .on_submit(Message::Activate)
        .padding([8, 12])
        .size(14)
        .style(|theme, status| {
            let mut style = text_input::default(theme, status);
            style.background = BASE.into();
            style.border = border::rounded(8).width(1).color(
                if matches!(status, text_input::Status::Focused { .. }) {
                    MINT
                } else {
                    LINE
                },
            );
            style.placeholder = MUTED;
            style.value = TEXT;
            style.selection = color!(0x31_5e_56);
            style
        });
    let mut filter = row![filter].spacing(4).align_y(Center);
    if !player.library.filter.is_empty() {
        filter = filter.push(icon_button(
            &DISMISS,
            "Clear filter",
            Message::Filter(String::new()),
            false,
        ));
    }
    let hint_pair = |key: &'static str, label: &'static str| {
        row![
            text(key).size(11).font(STRONG).color(MUTED),
            text(label).size(11).color(DIM),
        ]
        .spacing(4)
    };
    let hints = column![
        row![
            hint_pair(HINT_OPEN, "Open"),
            Space::new().width(Fill),
            hint_pair(HINT_FILTER, "Filter"),
        ],
        row![
            hint_pair(HINT_EQ, "EQ"),
            Space::new().width(Fill),
            hint_pair(HINT_QUEUE, "Queue"),
        ],
    ]
    .spacing(4);
    let playlist_actions = row![
        button(container(text("Load M3U").size(12).font(STRONG)).center_x(Fill))
            .width(Fill)
            .padding([5, 8])
            .style(control(false, false))
            .on_press(Message::OpenPlaylist),
        button(container(text("Save M3U").size(12).font(STRONG)).center_x(Fill))
            .width(Fill)
            .padding([5, 8])
            .style(control(false, false))
            .on_press_maybe((!player.library.rows.is_empty()).then_some(Message::SavePlaylist)),
    ]
    .spacing(6);
    let actions = column![open_folder(), playlist_actions, filter].spacing(8);
    container(
        column![
            row![logo(28), text(TITLE).font(STRONG).size(21)]
                .spacing(10)
                .align_y(Center),
            actions,
            text(if player.library.scanning {
                "SCANNING…"
            } else {
                "FOLDERS"
            })
            .size(11)
            .font(STRONG)
            .color(MUTED),
            folders,
            divider(),
            hints,
        ]
        .spacing(8),
    )
    .width(230)
    .padding([14, 16])
    .height(Fill)
    .style(|_| surface(PANEL, 0.0))
    .into()
}

fn header(player: &Player) -> Item<'_> {
    let path = player.state.track.as_ref();
    let tags = path.and_then(|path| player.library.tags.get(path));
    let cover = path
        .and_then(|p| player.library.covers.peek(p))
        .and_then(Option::as_ref);
    let art: Item<'_> = if let Some(cover) = cover {
        iced::widget::image(cover.handle.clone())
            .width(98)
            .height(98)
            .content_fit(ContentFit::Cover)
            .border_radius(12)
            .into()
    } else {
        container(record(82.0))
            .center_x(98)
            .center_y(98)
            .style(|_| surface(RAISED, 12.0))
            .into()
    };
    let art = if player.current_track_row().is_some() {
        let hint = if cfg!(target_os = "macos") {
            "Show current track (Cmd+J)"
        } else {
            "Show current track (Ctrl+J)"
        };
        tooltip(
            button(art)
                .padding(0)
                .style(control(false, false))
                .on_press(Message::NavigateList(TrackNav::Current)),
            text(hint).size(12),
            tooltip::Position::Bottom,
        )
        .style(|_| surface(RAISED, 5.0))
        .padding(6)
        .into()
    } else {
        art
    };
    let (title, byline) = header_labels(path.map(AsRef::as_ref), tags);
    let label = match player.playback {
        PlaybackState::Paused => "PAUSED",
        PlaybackState::Stopped if path.is_some() => "READY",
        PlaybackState::Playing | PlaybackState::Stopped => "NOW PLAYING",
    };
    let mut details = column![
        text(label).font(STRONG).size(11).color(MINT),
        line(title, 23, TEXT, STRONG, Fill),
        line(byline, 14, MUTED, Font::DEFAULT, Fill),
    ]
    .spacing(5)
    .width(Fill);
    if let Some(path) = path {
        let codec = tags
            .and_then(|m| m.codec.as_deref())
            .map_or_else(|| format_label(path), Cow::Borrowed);
        let info: Cow<'_, str> = if let Some(rate) = tags.and_then(|m| m.sample_rate_hz) {
            let mut s = codec.into_owned();
            let _ = write!(s, "  ·  {} kHz", f64::from(rate) / 1000.0);
            Cow::Owned(s)
        } else {
            codec
        };
        details = details.push(badge(info, true));
    }
    container(row![art, details].align_y(Center).spacing(20))
        .padding(20)
        .width(Fill)
        .style(|_| surface(PANEL, 14.0))
        .into()
}

pub(crate) fn write_time(buf: &mut String, duration: Duration) {
    let seconds = duration.as_secs();
    if seconds >= 3600 {
        let _ = write!(
            buf,
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        );
    } else {
        let _ = write!(buf, "{}:{:02}", seconds / 60, seconds % 60);
    }
}

pub(crate) fn time(duration: Duration) -> String {
    let mut buf = String::with_capacity(8);
    write_time(&mut buf, duration);
    buf
}

fn header_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let over = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if over { Some(RAISED.into()) } else { None },
            border: border::rounded(4),
            text_color: if active {
                MINT
            } else if over {
                TEXT
            } else {
                MUTED
            },
            ..Default::default()
        }
    }
}

fn sort_header(
    label: &'static str,
    column: SortColumn,
    width: Length,
    align_right: bool,
    direction: Option<SortDirection>,
) -> Item<'static> {
    let active = direction.is_some();
    let text_color = if active { MINT } else { MUTED };
    let mut content = row![].spacing(4).align_y(Center);
    if align_right {
        content = content.push(Space::new().width(Fill));
    }
    content = content.push(text(label).font(STRONG).size(11).color(text_color));
    if let Some(dir) = direction {
        let arrow = match dir {
            SortDirection::Ascending => &UP,
            SortDirection::Descending => &DOWN,
        };
        content = content.push(icon(arrow, 10, MINT));
    }
    button(content)
        .width(width)
        .padding(0)
        .style(header_button(active))
        .on_press(Message::SortBy(column))
        .into()
}

fn tracks<'a>(player: &'a Player, folder: &'a Path) -> Item<'a> {
    let count = player.library.rows.len();
    let caption: Cow<'_, str> = if player.library.row_count_caption.0 == count {
        Cow::Borrowed(player.library.row_count_caption.1.as_str())
    } else if count == 1 {
        Cow::Borrowed("1 track")
    } else {
        Cow::Owned(format!("{count} tracks"))
    };
    let title = row![
        line(name_cow(folder), 20, TEXT, STRONG, Fill),
        text(caption).size(13).color(MUTED)
    ]
    .align_y(Center)
    .spacing(12);
    let sort = player.library.sort;
    let fields = row![
        sort_header(
            "#",
            SortColumn::TrackNumber,
            Length::Fixed(30.0),
            false,
            sort.direction_for(SortColumn::TrackNumber),
        ),
        sort_header(
            "TITLE",
            SortColumn::Title,
            iced::FillPortion(3),
            false,
            sort.direction_for(SortColumn::Title),
        ),
        sort_header(
            "ARTIST",
            SortColumn::Artist,
            iced::FillPortion(2),
            false,
            sort.direction_for(SortColumn::Artist),
        ),
        sort_header(
            "FORMAT",
            SortColumn::Format,
            Length::Fixed(64.0),
            false,
            sort.direction_for(SortColumn::Format),
        ),
        sort_header(
            "TIME",
            SortColumn::Duration,
            Length::Fixed(58.0),
            true,
            sort.direction_for(SortColumn::Duration),
        ),
    ]
    .padding([0, 12])
    .spacing(10)
    .align_y(Center);
    let body: Item<'a> = if count == 0 {
        let hint = if player.library.active_playlist.is_some() {
            if player.library.tracks.is_empty() {
                "No playable tracks in this playlist"
            } else {
                "No matching tracks"
            }
        } else if player.library.tracks.is_empty() {
            "No tracks in this folder"
        } else {
            "No matching tracks"
        };
        container(text(hint).size(15).color(MUTED))
            .center_x(Fill)
            .center_y(Fill)
            .into()
    } else {
        scrollable(lists::track_list(player))
            .id(TRACKS)
            .height(Fill)
            .width(Fill)
            .direction(vertical())
            .style(scrollbar)
            .into()
    };
    column![title, fields, divider(), body]
        .spacing(12)
        .height(Fill)
        .into()
}

fn main_panel(player: &Player) -> Item<'_> {
    let active_heading = player.library.active_playlist.as_deref().or_else(|| {
        player
            .state
            .selected_folder
            .as_deref()
            .filter(|_| player.library.root.is_some())
    });
    let content: Item<'_> = if let Some(folder) = active_heading {
        column![header(player), tracks(player, folder)]
            .spacing(24)
            .height(Fill)
            .into()
    } else {
        let loading = !player.restored || player.library.scanning;
        let mut prompt = column![
            record(190.0),
            Space::new().height(7),
            text(if loading {
                "Loading your library…"
            } else {
                "Your library is empty"
            })
            .size(24)
            .font(STRONG),
        ]
        .spacing(10)
        .align_x(Center);
        if !loading {
            prompt = prompt
                .push(
                    text("Open a folder to browse music on this device.")
                        .size(14)
                        .color(MUTED),
                )
                .push(Space::new().height(7))
                .push(container(open_folder()).width(166));
        }
        container(prompt).center_x(Fill).center_y(Fill).into()
    };
    let mut panel = column![content].spacing(12).height(Fill);
    if let Some(error) = &player.error {
        let mut banner = row![line(error, 13, color!(0xff_c7_ac), Font::DEFAULT, Fill)]
            .spacing(8)
            .align_y(Center);
        if player.output_failed || (player.engine.is_none() && !player.opening_audio) {
            banner = banner.push(
                button(text("Reconnect").size(12).font(STRONG))
                    .padding([4, 10])
                    .style(control(true, false))
                    .on_press(Message::Reconnect),
            );
        }
        banner = banner.push(
            button(icon(&DISMISS, 15, TEXT))
                .padding(4)
                .style(control(false, false))
                .on_press(Message::Dismiss),
        );
        panel = panel.push(
            container(banner)
                .padding([6, 12])
                .style(|_| surface(color!(0x3c_2b_28), 8.0)),
        );
    }
    container(panel)
        .width(Fill)
        .height(Fill)
        .padding([24, 28])
        .into()
}

fn icon_button(
    data: &'static std::sync::LazyLock<iced::widget::svg::Handle>,
    label: &'static str,
    action: Message,
    active: bool,
) -> Item<'static> {
    let primary = matches!(action, Message::Toggle);
    let color = if primary {
        BASE
    } else if active {
        MINT
    } else {
        TEXT
    };
    let button = button(icon(data, if primary { 22 } else { 18 }, color))
        .padding(if primary { 12 } else { 8 })
        .style(move |theme, status| {
            let mut style = control(active, primary)(theme, status);
            if primary {
                style.border = border::rounded(24);
            }
            style
        })
        .on_press(action);
    tooltip(button, text(label).size(12), tooltip::Position::Top)
        .style(|_| surface(RAISED, 5.0))
        .padding(6)
        .into()
}

fn rail(theme: &Theme, status: slider::Status) -> slider::Style {
    let mut style = slider::default(theme, status).with_circular_handle(6);
    style.rail.backgrounds = (MINT.into(), color!(0x40_45_50).into());
    style.handle.background = if matches!(status, slider::Status::Active) {
        MINT
    } else {
        TEXT
    }
    .into();
    style.handle.border_width = 0.0;
    style
}

fn eq_rail(enabled: bool) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |theme, status| {
        let mut style = rail(theme, status);
        if !enabled {
            style.rail.backgrounds = (DIM.into(), color!(0x30_35_3e).into());
            style.handle.background = MUTED.into();
        }
        style
    }
}

fn eq_toggle_style(_theme: &Theme, status: toggler::Status) -> toggler::Style {
    let toggled = matches!(
        status,
        toggler::Status::Active { is_toggled: true }
            | toggler::Status::Hovered { is_toggled: true }
            | toggler::Status::Disabled { is_toggled: true }
    );
    toggler::Style {
        background: if toggled { MINT } else { RAISED }.into(),
        background_border_width: 1.0,
        background_border_color: if toggled { MINT } else { LINE },
        foreground: if toggled { BASE } else { MUTED }.into(),
        foreground_border_width: 0.0,
        foreground_border_color: Color::TRANSPARENT,
        text_color: Some(if toggled { MINT } else { MUTED }),
        border_radius: None,
        padding_ratio: 0.16,
    }
}

fn eq_pick_style(_theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let active = matches!(
        status,
        pick_list::Status::Hovered | pick_list::Status::Opened { .. }
    );
    pick_list::Style {
        text_color: TEXT,
        placeholder_color: MUTED,
        handle_color: if active { MINT } else { MUTED },
        background: BASE.into(),
        border: border::rounded(6)
            .width(1)
            .color(if active { MINT } else { LINE }),
    }
}

fn eq_menu_style(_theme: &Theme) -> iced::widget::overlay::menu::Style {
    iced::widget::overlay::menu::Style {
        background: PANEL.into(),
        border: border::rounded(6).width(1).color(LINE),
        text_color: TEXT,
        selected_text_color: MINT,
        selected_background: TINT.into(),
        shadow: Shadow::default(),
    }
}

pub(crate) fn db_label(db: f32) -> Cow<'static, str> {
    let value = if db.abs() < 0.05 { 0.0 } else { db };
    if (-12.0..=12.0).contains(&value) {
        let doubled = value * 2.0;
        if (doubled - doubled.round()).abs() < 1e-3 {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "Value is clamped to -12.0..=12.0 in 0.5 dB steps (0..=48)"
            )]
            let idx = (doubled.round() + 24.0) as usize;
            if let Some(&label) = DB_LABELS.get(idx) {
                return Cow::Borrowed(label);
            }
        }
    }
    if value > 0.0 {
        Cow::Owned(format!("+{value:.1}"))
    } else {
        Cow::Owned(format!("{value:.1}"))
    }
}

pub(crate) fn percent_label(gain: f32) -> &'static str {
    let clamped = if gain.is_finite() {
        (gain * 100.0).round().clamp(0.0, 100.0)
    } else {
        0.0
    };
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Percentage is clamped to 0..=100"
    )]
    let idx = clamped as usize;
    PERCENT_LABELS.get(idx).copied().unwrap_or("0%")
}

fn eq_column<'a>(
    label: &'static str,
    value: f32,
    enabled: bool,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Item<'a> {
    column![
        text(db_label(value))
            .size(11)
            .color(if enabled { MUTED } else { DIM }),
        vertical_slider(EQ_MIN_DB..=EQ_MAX_DB, value, on_change)
            .step(0.5_f32)
            .default(0.0_f32)
            .on_release(Message::EqCommit)
            .height(116)
            .style(eq_rail(enabled)),
        text(label).size(11).color(if enabled { TEXT } else { DIM }),
    ]
    .spacing(6)
    .align_x(Center)
    .width(Fill)
    .into()
}

fn eq_drawer(player: &Player) -> Item<'_> {
    let eq = &player.state.eq;
    let header = row![
        text("Equalizer").font(STRONG).size(14).color(TEXT),
        toggler(eq.enabled)
            .label(if eq.enabled { "On" } else { "Bypass" })
            .size(16)
            .text_size(12)
            .style(eq_toggle_style)
            .on_toggle(Message::EqEnabled),
        Space::new().width(Fill),
        pick_list(EqPreset::ALL, Some(eq.preset), Message::EqPreset)
            .padding([5, 10])
            .text_size(12)
            .style(eq_pick_style)
            .menu_style(eq_menu_style),
        button(text("Reset").size(12))
            .padding([5, 10])
            .style(control(false, false))
            .on_press(Message::EqReset),
        button(icon(&DISMISS, 15, MUTED))
            .padding(5)
            .style(control(false, false))
            .on_press(Message::ToggleEq),
    ]
    .spacing(12)
    .align_y(Center);

    let mut bands = row![
        eq_column("Pre", eq.preamp_db, eq.enabled, Message::EqPreamp),
        container(Space::new())
            .width(1)
            .height(132)
            .style(|_| surface(LINE, 0.0)),
    ]
    .spacing(10)
    .align_y(Center);
    for (index, &label) in BAND_LABELS.iter().enumerate() {
        bands = bands.push(eq_column(
            label,
            eq.bands_db[index],
            eq.enabled,
            move |db| Message::EqBand(index, db),
        ));
    }

    container(column![header, bands].spacing(12))
        .padding([14, 24])
        .width(Fill)
        .style(|_| surface(PANEL, 0.0))
        .into()
}

fn bottom(player: &Player) -> Item<'_> {
    let (toggle, label) = if player.playback == PlaybackState::Playing {
        (&PAUSE, "Pause")
    } else {
        (&PLAY, "Play")
    };
    let (repeat, mode) = match player.state.repeat {
        RepeatMode::Off => (&REPEAT, "Repeat off"),
        RepeatMode::All => (&REPEAT, "Repeat all"),
        RepeatMode::One => (&ONE, "Repeat one"),
    };
    let shuffle = player.state.shuffle;
    let controls = row![
        icon_button(&SHUFFLE, "Shuffle", Message::Shuffle(!shuffle), shuffle),
        icon_button(&PREV, "Previous", Message::Previous, false),
        icon_button(toggle, label, Message::Toggle, false),
        icon_button(&NEXT, "Next", Message::Next, false),
        icon_button(
            repeat,
            mode,
            Message::Repeat,
            player.state.repeat != RepeatMode::Off
        ),
    ]
    .spacing(5)
    .align_y(Center);
    let position = player.preview.unwrap_or(player.state.position);
    let duration = player.duration().unwrap_or_default();
    let seek: Item<'_> = if duration.is_zero() {
        container(Space::new())
            .height(4)
            .width(Fill)
            .style(|_| surface(LINE, 2.0))
            .into()
    } else {
        slider(
            0.0..=duration.as_secs_f32(),
            position.as_secs_f32(),
            Message::Preview,
        )
        .step(0.1_f32)
        .on_release(Message::Release)
        .style(rail)
        .width(Fill)
        .into()
    };
    let pos_secs = position.as_secs();
    let pos_text: Cow<'_, str> = if player.pos_label.0 == pos_secs {
        Cow::Borrowed(player.pos_label.1.as_str())
    } else {
        Cow::Owned(time(position))
    };
    let dur_secs = duration.as_secs();
    let dur_text: Cow<'_, str> = if player.dur_label.0 == dur_secs {
        Cow::Borrowed(player.dur_label.1.as_str())
    } else {
        Cow::Owned(time(duration))
    };
    let timeline = row![
        text(pos_text).size(13).color(MUTED),
        seek,
        text(dur_text).size(13).color(MUTED)
    ]
    .spacing(12)
    .align_y(Center)
    .width(Fill);
    let gain = player.state.volume;
    let mute_button = tooltip(
        button(icon(if gain == 0.0 { &MUTE } else { &VOLUME }, 19, MUTED))
            .padding(4)
            .style(control(false, false))
            .on_press(Message::ToggleMute),
        text(if gain == 0.0 {
            "Unmute (M)"
        } else {
            "Mute (M)"
        })
        .size(12),
        tooltip::Position::Top,
    )
    .style(|_| surface(RAISED, 5.0))
    .padding(6);
    let volume = row![
        mute_button,
        slider(0.0..=1.0, gain, Message::Volume)
            .width(96)
            .step(0.01_f32)
            .style(rail),
        text(percent_label(gain))
            .width(36)
            .align_x(Right)
            .size(12)
            .color(MUTED)
    ]
    .align_y(Center)
    .spacing(8);
    let eq_active = player.eq_open || player.state.eq.enabled;
    let eq_button = tooltip(
        button(
            row![
                icon(&EQ, 16, if eq_active { MINT } else { MUTED }),
                text("EQ")
                    .size(12)
                    .font(STRONG)
                    .color(if eq_active { MINT } else { MUTED })
            ]
            .spacing(6)
            .align_y(Center),
        )
        .padding([6, 10])
        .style(control(eq_active, false))
        .on_press(Message::ToggleEq),
        text(if player.eq_open {
            "Hide equalizer"
        } else {
            "Show equalizer"
        })
        .size(12),
        tooltip::Position::Top,
    )
    .style(|_| surface(RAISED, 5.0))
    .padding(6);
    let up_next_count = player.queue.up_next_len();
    let queue_active = player.queue_open || up_next_count > 0;
    let queue_label: Cow<'static, str> = if up_next_count > 0 {
        Cow::Owned(format!("Queue · {up_next_count}"))
    } else {
        Cow::Borrowed("Queue")
    };
    let queue_button = tooltip(
        button(
            row![
                icon(&QUEUE, 16, if queue_active { MINT } else { MUTED }),
                text(queue_label)
                    .size(12)
                    .font(STRONG)
                    .color(if queue_active { MINT } else { MUTED })
            ]
            .spacing(6)
            .align_y(Center),
        )
        .padding([6, 10])
        .style(control(queue_active, false))
        .on_press(Message::ToggleQueue),
        text(if player.queue_open {
            "Hide queue"
        } else {
            "Show queue"
        })
        .size(12),
        tooltip::Position::Top,
    )
    .style(|_| surface(RAISED, 5.0))
    .padding(6);
    let rg_mode = player.state.replay_gain;
    let rg_active = rg_mode != ReplayGainMode::Off;
    let (rg_short, rg_tip) = match rg_mode {
        ReplayGainMode::Off => ("RG", "ReplayGain: Off"),
        ReplayGainMode::Track => ("RG T", "ReplayGain: Track"),
        ReplayGainMode::Album => ("RG A", "ReplayGain: Album"),
    };
    let rg_button = tooltip(
        button(
            text(rg_short)
                .size(12)
                .font(STRONG)
                .color(if rg_active { MINT } else { MUTED }),
        )
        .padding([6, 9])
        .style(control(rg_active, false))
        .on_press(Message::CycleReplayGain),
        text(rg_tip).size(12),
        tooltip::Position::Top,
    )
    .style(|_| surface(RAISED, 5.0))
    .padding(6);
    container(
        row![
            controls,
            timeline,
            volume,
            rg_button,
            queue_button,
            eq_button
        ]
        .align_y(Center)
        .spacing(12),
    )
    .padding([17, 24])
    .width(Fill)
    .style(|_| surface(PANEL, 0.0))
    .into()
}

fn queue_drawer(player: &Player) -> Item<'_> {
    let total = player.queue.upcoming_len();
    let header = row![
        text("Queue").font(STRONG).size(14).color(TEXT),
        badge(total.to_string(), total > 0),
        Space::new().width(Fill),
        button(text("Clear").size(12))
            .padding([4, 8])
            .style(control(false, false))
            .on_press_maybe((total > 0).then_some(Message::QueueClear)),
        button(icon(&DISMISS, 15, MUTED))
            .padding(4)
            .style(control(false, false))
            .on_press(Message::ToggleQueue),
    ]
    .spacing(8)
    .align_y(Center);

    let body: Item<'_> = if total == 0 {
        let hint = match player.state.repeat {
            RepeatMode::One => "Repeating current track",
            RepeatMode::All if !player.library.rows.is_empty() => {
                "End of list. Repeats from start."
            }
            _ => "No upcoming tracks. Right-click a track for Play Next.",
        };
        container(text(hint).size(13).color(MUTED))
            .center_x(Fill)
            .center_y(Fill)
            .padding(12)
            .into()
    } else {
        let mut list = column![].spacing(4);
        for (idx, (path, kind)) in player.queue.upcoming_iter(QUEUE_DRAWER_LIMIT).enumerate() {
            let tag = player.library.tags.get(path);
            let (title, artist) = queue_row_labels(path, tag);
            let mut label_col = column![line(title, 13, TEXT, STRONG, Fill)].spacing(1);
            if let Some(artist) = artist {
                label_col = label_col.push(line(artist, 11, MUTED, Font::DEFAULT, Fill));
            }
            let mut title_row = row![].spacing(6).align_y(Center).width(Fill);
            if kind == QueueEntryKind::UpNext {
                title_row = title_row.push(badge("NEXT", true));
            }
            title_row = title_row.push(label_col);
            let play_btn = button(title_row)
                .width(Fill)
                .padding([5, 6])
                .style(control(false, false))
                .on_press(Message::QueuePlay(idx));
            let up_btn = button(icon(&UP, 13, if idx > 0 { MUTED } else { DIM }))
                .padding(3)
                .style(control(false, false))
                .on_press_maybe(idx.checked_sub(1).map(|prev| Message::QueueMove(idx, prev)));
            let down_btn = button(icon(&DOWN, 13, if idx + 1 < total { MUTED } else { DIM }))
                .padding(3)
                .style(control(false, false))
                .on_press_maybe((idx + 1 < total).then_some(Message::QueueMove(idx, idx + 1)));
            let remove_btn = button(icon(&DISMISS, 13, MUTED))
                .padding(3)
                .style(control(false, false))
                .on_press(Message::QueueRemove(idx));
            list = list.push(
                row![play_btn, up_btn, down_btn, remove_btn]
                    .spacing(2)
                    .align_y(Center),
            );
        }
        if total > QUEUE_DRAWER_LIMIT {
            list = list.push(
                container(
                    text(format!("+ {} more in queue", total - QUEUE_DRAWER_LIMIT))
                        .size(12)
                        .color(MUTED),
                )
                .padding([6, 6]),
            );
        }
        scrollable(list)
            .direction(vertical())
            .style(scrollbar)
            .height(Fill)
            .into()
    };

    container(column![header, divider(), body].spacing(10))
        .width(292)
        .height(Fill)
        .padding([18, 14])
        .style(|_| surface(PANEL, 0.0))
        .into()
}

pub(crate) fn header_labels<'a>(
    path: Option<&'a Path>,
    tags: Option<&'a player_core::TrackMetadata>,
) -> (Cow<'a, str>, Cow<'a, str>) {
    let title = path.map_or(Cow::Borrowed("Nothing playing"), |p| display_title(p, tags));
    let byline = match (
        non_empty(tags.and_then(|tag| tag.artist.as_deref())),
        non_empty(tags.and_then(|tag| tag.album.as_deref())),
    ) {
        (Some(artist), Some(album)) => {
            let mut s = String::with_capacity(artist.len() + 7 + album.len());
            s.push_str(artist);
            s.push_str("   /   ");
            s.push_str(album);
            Cow::Owned(s)
        }
        (Some(artist), None) => Cow::Borrowed(artist),
        (None, Some(album)) => Cow::Borrowed(album),
        (None, None) => {
            if path.is_none() {
                Cow::Borrowed("Double-click a track or press Enter to play")
            } else {
                Cow::Borrowed("Unknown artist")
            }
        }
    };
    (title, byline)
}

pub(crate) fn queue_row_labels<'a>(
    path: &'a Path,
    tag: Option<&'a player_core::TrackMetadata>,
) -> (Cow<'a, str>, Option<&'a str>) {
    (
        display_title(path, tag),
        non_empty(tag.and_then(|meta| meta.artist.as_deref())),
    )
}

pub fn view(player: &Player) -> Item<'_> {
    let mut main_row = row![sidebar(player), main_panel(player)].height(Fill);
    if player.queue_open {
        main_row = main_row
            .push(
                container(Space::new())
                    .width(1)
                    .height(Fill)
                    .style(|_| surface(LINE, 0.0)),
            )
            .push(queue_drawer(player));
    }
    let mut layout = column![main_row];
    if player.eq_open {
        layout = layout.push(divider()).push(eq_drawer(player));
    }
    layout = layout.push(divider()).push(bottom(player));
    let base: Item<'_> = container(layout)
        .width(Fill)
        .height(Fill)
        .style(|_| surface(BASE, 0.0))
        .into();
    if player.drag_hover {
        let overlay = container(
            container(
                text("Drop audio file, playlist, or folder to open")
                    .size(16)
                    .font(STRONG)
                    .color(MINT),
            )
            .padding([14, 24])
            .style(|_| {
                container::background(PANEL)
                    .border(border::rounded(10).width(1).color(MINT))
                    .color(TEXT)
            }),
        )
        .center_x(Fill)
        .center_y(Fill)
        .width(Fill)
        .height(Fill)
        .style(|_| container::background(Color::from_rgba(0.07, 0.08, 0.09, 0.65)));
        stack![base, overlay].into()
    } else {
        base
    }
}
