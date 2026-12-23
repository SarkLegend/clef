use std::{fmt::Write, path::Path, time::Duration};

use iced::{
    Center, Color, ContentFit, Element, Fill, FillPortion, Font, Length, Right, Shadow, Theme,
    border, color, font, mouse,
    widget::{
        Column, Space, button, column, container, image, mouse_area, overlay::menu, pick_list, row,
        scrollable, slider, svg, text, text_input, toggler, tooltip, vertical_slider,
    },
};
use player_core::{EQ_MAX_DB, EQ_MIN_DB, EqPreset, Folder, ListedTrack, PlaybackState, RepeatMode};

use crate::{
    FILTER, Message, Player, TITLE, TRACKS,
    icons::{
        ADD, CLOSED, DISMISS, EQ, FOLDER, MUTE, NEXT, ONE, OPEN, PAUSE, PLAY, PREV, REPEAT,
        SHUFFLE, VOLUME, WAVE, icon, logo,
    },
    library::{format, name, playable},
};

const BASE: Color = color!(0x12_14_18);
const PANEL: Color = color!(0x1b_1e_24);
const RAISED: Color = color!(0x28_2c_34);
const LINE: Color = color!(0x30_35_3e);
const TEXT: Color = color!(0xf1_f3_f6);
const MUTED: Color = color!(0xa2_aa_b8);
const DIM: Color = color!(0x78_81_8f);
const MINT: Color = color!(0x83_e2_c6);
const TINT: Color = color!(0x21_3c_38);
const STRONG: Font = Font {
    weight: font::Weight::Semibold,
    ..Font::DEFAULT
};
const ROW: f32 = 44.0;
const BAND_LABELS: [&str; 10] = [
    "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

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
    label: impl Into<String>,
    size: u32,
    color: Color,
    font: Font,
    width: Length,
) -> Item<'a> {
    container(
        text(label.into())
            .size(size)
            .color(color)
            .font(font)
            .shaping(text::Shaping::Advanced)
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

fn badge(label: String, active: bool) -> Item<'static> {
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
                icon(ADD, 18, BASE),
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

fn tree<'a>(
    player: &Player,
    folder: &Folder,
    depth: u32,
    mut items: Column<'a, Message>,
) -> Column<'a, Message> {
    let path = &folder.path;
    let active = player.state.selected_folder.as_ref() == Some(path);
    let collapsed = !player.library.expanded.contains(path);
    let color = if active { MINT } else { MUTED };
    let arrow: Item<'_> = if folder.children.is_empty() {
        Space::new().width(21).into()
    } else {
        button(icon(if collapsed { CLOSED } else { OPEN }, 15, color))
            .padding(3)
            .style(control(false, false))
            .on_press(Message::Collapse(path.clone()))
            .into()
    };
    let label = row![
        icon(FOLDER, 15, color),
        line(
            name(path),
            13,
            if active { MINT } else { TEXT },
            Font::DEFAULT,
            Fill
        ),
        text(folder.track_count).size(12).color(color)
    ]
    .spacing(7)
    .align_y(Center);
    items = items.push(
        row![
            Space::new().width(11 * depth.min(7)),
            arrow,
            button(label)
                .width(Fill)
                .padding([8, 7])
                .style(control(active, false))
                .on_press(Message::Folder(path.clone())),
        ]
        .align_y(Center),
    );
    if !collapsed {
        for child in &folder.children {
            items = tree(player, child, depth + 1, items);
        }
    }
    items
}

fn sidebar(player: &Player) -> Item<'_> {
    let folders: Item<'_> = if let Some(root) = &player.library.root {
        scrollable(tree(player, root, 0, column![].spacing(2)))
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
        .padding([10, 12])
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
    let modifier = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    let hint = |label: &'static str, key: &str| {
        row![
            text(label).width(Fill).size(12).color(MUTED),
            text(format!("{modifier} + {key}")).size(12).color(MUTED)
        ]
    };
    container(
        column![
            row![logo(28), text(TITLE).font(STRONG).size(21)]
                .spacing(10)
                .align_y(Center),
            Space::new().height(2),
            open_folder(),
            filter,
            Space::new().height(7),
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
            hint("Open folder", "O"),
            hint("Filter tracks", "F"),
        ]
        .spacing(12),
    )
    .width(230)
    .padding([22, 16])
    .height(Fill)
    .style(|_| surface(PANEL, 0.0))
    .into()
}

fn record(width: f32) -> Item<'static> {
    svg(svg::Handle::from_memory(
        include_bytes!("record.svg").as_slice(),
    ))
    .width(width)
    .height(width * 156.0 / 216.0)
    .into()
}

fn header(player: &Player) -> Item<'_> {
    let path = player.state.track.as_ref();
    let tags = path.and_then(|path| player.library.tags.get(path));
    let cover = path
        .and_then(|p| player.library.covers.peek(p))
        .and_then(Option::as_ref);
    let art: Item<'_> = if let Some(handle) = cover {
        image(handle.clone())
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
    let title = tags
        .and_then(|tag| tag.title.clone())
        .or_else(|| path.map(|p| name(p)))
        .unwrap_or_else(|| "Nothing playing".into());
    let byline = tags
        .map(|tag| {
            [&tag.artist, &tag.album]
                .into_iter()
                .flatten()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("   /   ")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if path.is_none() {
                "Double-click a track or press Enter to play".into()
            } else {
                "Unknown artist".into()
            }
        });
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
        let mut info = tags
            .and_then(|m| m.codec.clone())
            .unwrap_or_else(|| format(path));
        if let Some(rate) = tags.and_then(|m| m.sample_rate_hz) {
            let _ = write!(info, "  ·  {} kHz", f64::from(rate) / 1000.0);
        }
        details = details.push(badge(info, true));
    }
    container(row![art, details].align_y(Center).spacing(20))
        .padding(20)
        .width(Fill)
        .style(|_| surface(PANEL, 14.0))
        .into()
}

fn time(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

fn track(player: &Player, track: &ListedTrack, index: usize) -> Item<'static> {
    let path = track.path.as_path();
    let current = player.state.track.as_deref() == Some(path);
    let selected = player.library.selected.as_deref() == Some(path);
    let info = player.library.tags.get(path);
    let title = info
        .and_then(|tag| tag.title.clone())
        .unwrap_or_else(|| name(path));
    let artist = info.and_then(|tag| tag.artist.as_deref()).unwrap_or("—");
    let duration = info
        .and_then(|tag| tag.duration)
        .map_or_else(|| "—".into(), time);
    let number: Item<'_> = if current {
        container(icon(WAVE, 16, MINT)).width(30).into()
    } else {
        text(index + 1).width(30).color(DIM).size(12).into()
    };
    let color = if current {
        MINT
    } else if playable(path) {
        TEXT
    } else {
        MUTED
    };
    let mut details = column![line(title, 14, color, STRONG, Fill)].width(FillPortion(3));
    if !track.relative_folder.is_empty() {
        details = details.push(line(
            track.relative_folder.as_ref(),
            11,
            MUTED,
            Font::DEFAULT,
            Fill,
        ));
    }
    let content = row![
        number,
        details,
        line(artist, 13, MUTED, Font::DEFAULT, FillPortion(2)),
        container(badge(format(path), current)).width(64),
        text(duration)
            .align_x(Right)
            .size(13)
            .color(MUTED)
            .width(58),
    ]
    .spacing(10)
    .align_y(Center);
    let background = if current {
        TINT
    } else if selected {
        RAISED
    } else {
        BASE
    };
    mouse_area(
        container(content)
            .padding([0, 12])
            .center_y(ROW)
            .width(Fill)
            .style(move |_| surface(background, 7.0)),
    )
    .interaction(mouse::Interaction::Pointer)
    .on_press(Message::Select(path.to_owned()))
    .on_double_click(Message::PlayFrom(path.to_owned()))
    .into()
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Iced uses f32 pixels. Row offsets saturate at zero and the viewport is bounded by the track count"
)]
fn tracks(player: &Player, folder: &Path) -> Item<'static> {
    let count = player.library.rows.len();
    let caption = if count == 1 {
        "1 track".to_owned()
    } else {
        format!("{count} tracks")
    };
    let title = row![
        line(name(folder), 20, TEXT, STRONG, Fill),
        text(caption).size(13).color(MUTED)
    ]
    .align_y(Center)
    .spacing(12);
    let label = |title| text(title).font(STRONG).color(MUTED).size(11);
    let fields = row![
        label("#").width(30),
        label("TITLE").width(FillPortion(3)),
        label("ARTIST").width(FillPortion(2)),
        label("FORMAT").width(64),
        label("TIME").width(58).align_x(Right)
    ]
    .padding([0, 12])
    .spacing(10);
    let body: Item<'_> = if count == 0 {
        let hint = if player.library.tracks.is_empty() {
            "No tracks in this folder"
        } else {
            "No matching tracks"
        };
        container(text(hint).size(15).color(MUTED))
            .center_x(Fill)
            .center_y(Fill)
            .into()
    } else {
        // Preserve the full scroll extent but build widgets only near the viewport.
        let first = player.library.first_row.saturating_sub(6).min(count);
        let visible = (player.height / ROW).ceil() as usize;
        let end = first.saturating_add(visible).saturating_add(12).min(count);
        let mut rows = column![Space::new().height(first as f32 * ROW)];
        for (index, &source) in player.library.rows[first..end].iter().enumerate() {
            if let Some(entry) = player.library.tracks.get(source) {
                rows = rows.push(track(player, entry, first + index));
            }
        }
        rows = rows.push(Space::new().height((count - end) as f32 * ROW));
        scrollable(rows)
            .id(TRACKS)
            .height(Fill)
            .width(Fill)
            .direction(vertical())
            .style(scrollbar)
            .on_scroll(|v| Message::Scroll((v.absolute_offset().y / ROW) as usize))
            .into()
    };
    column![title, fields, divider(), body]
        .spacing(12)
        .height(Fill)
        .into()
}

fn main_panel(player: &Player) -> Item<'_> {
    let content: Item<'_> = if let Some(folder) = player
        .state
        .selected_folder
        .as_deref()
        .filter(|_| player.library.root.is_some())
    {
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
        panel = panel.push(
            container(
                row![
                    line(error, 13, color!(0xff_c7_ac), Font::DEFAULT, Fill),
                    button(icon(DISMISS, 15, TEXT))
                        .padding(4)
                        .style(control(false, false))
                        .on_press(Message::Dismiss),
                ]
                .align_y(Center),
            )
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

fn transport(
    data: &'static str,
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

fn eq_menu_style(_theme: &Theme) -> menu::Style {
    menu::Style {
        background: PANEL.into(),
        border: border::rounded(6).width(1).color(LINE),
        text_color: TEXT,
        selected_text_color: MINT,
        selected_background: TINT.into(),
        shadow: Shadow::default(),
    }
}

fn db_label(db: f32) -> String {
    let value = if db.abs() < 0.05 { 0.0 } else { db };
    if value > 0.0 {
        format!("+{value:.1}")
    } else {
        format!("{value:.1}")
    }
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
        button(icon(DISMISS, 15, MUTED))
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
        (PAUSE, "Pause")
    } else {
        (PLAY, "Play")
    };
    let (repeat, mode) = match player.state.repeat {
        RepeatMode::Off => (REPEAT, "Repeat off"),
        RepeatMode::All => (REPEAT, "Repeat all"),
        RepeatMode::One => (ONE, "Repeat one"),
    };
    let shuffle = player.state.shuffle;
    let controls = row![
        transport(SHUFFLE, "Shuffle", Message::Shuffle(!shuffle), shuffle),
        transport(PREV, "Previous", Message::Previous, false),
        transport(toggle, label, Message::Toggle, false),
        transport(NEXT, "Next", Message::Next, false),
        transport(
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
    let timeline = row![
        text(time(position)).size(13).color(MUTED),
        seek,
        text(time(duration)).size(13).color(MUTED)
    ]
    .spacing(12)
    .align_y(Center)
    .width(Fill);
    let gain = player.state.volume;
    let volume = row![
        icon(if gain == 0.0 { MUTE } else { VOLUME }, 19, MUTED),
        slider(0.0..=1.0, gain, Message::Volume)
            .width(96)
            .step(0.01_f32)
            .style(rail),
        text(format!("{:.0}%", gain * 100.0))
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
                icon(EQ, 16, if eq_active { MINT } else { MUTED }),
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
    container(
        row![controls, timeline, volume, eq_button]
            .align_y(Center)
            .spacing(20),
    )
    .padding([17, 24])
    .width(Fill)
    .style(|_| surface(PANEL, 0.0))
    .into()
}

pub fn view(player: &Player) -> Item<'_> {
    let mut layout = column![row![sidebar(player), main_panel(player)].height(Fill)];
    if player.eq_open {
        layout = layout.push(divider()).push(eq_drawer(player));
    }
    layout = layout.push(divider()).push(bottom(player));
    container(layout)
        .width(Fill)
        .height(Fill)
        .style(|_| surface(BASE, 0.0))
        .into()
}
