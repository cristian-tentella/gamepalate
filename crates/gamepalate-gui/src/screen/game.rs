use gamepalate_app::{Currency, LATER_DAYS, Price, Reviews, Vote, VoteKind};
use iced::{
    Center, Element, Fill, Length, Size, mouse, never, padding,
    widget::{
        Button, Container, Row, button, column, container, mouse_area, rich_text, row, rule,
        scrollable, space, span, stack, text, tooltip,
    },
};

use super::showcase;
use crate::{font, format, style};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Vote(VoteKind),
    Played,
}

impl Pick {
    pub fn of(vote: &Vote) -> Pick {
        Pick::Vote(vote.kind)
    }

    /// The kind of vote the pick saves.
    pub fn ballot(self) -> Option<VoteKind> {
        match self {
            Pick::Vote(kind) => Some(kind),
            Pick::Played => None,
        }
    }
}

pub const PICKS: [(&str, Pick); 3] = [
    ("1", Pick::Vote(VoteKind::WouldTry)),
    ("2", Pick::Vote(VoteKind::NotForMe)),
    ("3", Pick::Played),
];
pub const VOTE_HEIGHT: f32 = 36.0;
const VOTE_WIDTH: f32 = 172.0;
const VOTE_SPACING: f32 = 8.0;
const BACKLOG_WIDTH: f32 = 160.0;
const COMPACT_BACKLOG_WIDTH: f32 = 140.0;
pub const GROUP_SPACING: f32 = 12.0;
/// What Save takes in the row of the votes: its square and the space before it.
pub const SAVE_SPACE: f32 = VOTE_HEIGHT + GROUP_SPACING;
pub const NOTE_SPACE: f32 = VOTE_HEIGHT + GROUP_SPACING;
pub const LINKS_WIDTH: f32 = 340.0;
pub const ACTION_SPACING: f32 = 16.0;
const KEYCAP_SIZE: f32 = 18.0;
const KEYCAP_PADDING: f32 = 5.0;
const KEY_SPACING: f32 = 6.0;
const KEY_ROW_HEIGHT: f32 = 28.0;
// The longest label, More like this, with its key and the space at its sides
const KEY_LIST_WIDTH: f32 = 130.0;
// Two columns as wide as Description, the longest label of the sheets
const KEY_GRID_WIDTH: f32 = 235.0;
const KEY_GROUP_INSET: f32 = 12.0;
const SEGMENTED_HEIGHT: f32 = 26.0;
const KEY_GROUP_SPACING: f32 = 8.0;
const TITLE_LINE_HEIGHT: f32 = 1.1;
const BET_INSET: f32 = 8.0;
const BADGE_PADDING: f32 = 2.0;
/// The name on the page of one game, smaller than in Discover so the screenshot has the room.
const DETAIL_TITLE_SIZE: f32 = 22.0;
/// Narrower screenshots than this put the reviews and the price under the name.
const NARROW_WIDTH: f32 = 520.0;
/// The heading above the screenshots: the name and its lines, the figures; taller when the
/// figures go under the name.
const HEADING_HEIGHT: f32 = 70.0;
const NARROW_HEADING_HEIGHT: f32 = 140.0;
/// The row under the thumbnails, with the space above it, kept above the fold.
const STRIP_HEIGHT: f32 = 30.0;
const STRIP_SPACING: f32 = 12.0;
/// Narrower rows under the thumbnails put the links on a line of their own.
const ONE_LINE_STRIP: f32 = 640.0;
/// What `L More like this` takes in the row of the keys.
const MORE_LIKE_SPACE: f32 = 130.0;
const STRIP_LINE_SPACING: f32 = 8.0;
/// Between the name and the label of a bet, which sits on the name's first line.
const BET_GAP: f32 = 10.0;
const BET_TOP: f32 = 2.0;
/// The screenshots shrink down to this to fit the height.
const MIN_SHOT_WIDTH: f32 = 240.0;
const BODY_SPACING: f32 = 18.0;
const BODY_GAP: f32 = 24.0;
const SCROLLBAR_GAP: f32 = 12.0;
pub const PRICE_GAP: f32 = 4.0;
/// The percentage of the reviews on the page of one game, smaller than in Discover.
const DETAIL_STAT_SIZE: f32 = 26.0;
const FIGURES_SPACING: f32 = 28.0;
const COMPACT_VOTE_SIZE: f32 = 14.0;
const VOTE_INSET: f32 = 16.0;
const CHECK: char = '\u{E668}';

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link {
    Steam,
    Eneba,
    Hltb,
}

pub fn pick_key(key: &str) -> Option<Pick> {
    PICKS
        .iter()
        .find(|(pick_key, _)| *pick_key == key)
        .map(|(_, pick)| *pick)
}

impl Link {
    pub const ALL: [Link; 3] = [Link::Steam, Link::Eneba, Link::Hltb];

    fn key(self) -> &'static str {
        match self {
            Link::Steam => "Q",
            Link::Eneba => "W",
            Link::Hltb => "E",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Link::Steam => "Steam ↗",
            Link::Eneba => "Eneba ↗",
            Link::Hltb => "HLTB ↗",
        }
    }
}

pub fn link_key(key: &str) -> Option<Link> {
    match key {
        key if key.eq_ignore_ascii_case("q") => Some(Link::Steam),
        key if key.eq_ignore_ascii_case("w") => Some(Link::Eneba),
        key if key.eq_ignore_ascii_case("e") => Some(Link::Hltb),
        _ => None,
    }
}

pub fn open(link: Link, name: &str, store_url: &str) {
    let url = match link {
        Link::Steam => store_url.to_string(),
        Link::Eneba => gamepalate_app::eneba_url(name),
        Link::Hltb => gamepalate_app::hltb_url(name),
    };
    super::open(url);
}

pub fn title<'a, Message: 'a>(name: &'a str) -> Element<'a, Message> {
    sized_title(name, font::TITLE_SIZE)
}

/// The name on the page of one game, in Votes, Refine and the game sheet.
pub fn detail_title<'a, Message: 'a>(name: &'a str) -> Element<'a, Message> {
    sized_title(name, DETAIL_TITLE_SIZE)
}

fn sized_title<'a, Message: 'a>(name: &'a str, size: f32) -> Element<'a, Message> {
    text(name)
        .size(size)
        .font(font::SEMIBOLD)
        .line_height(TITLE_LINE_HEIGHT)
        .into()
}

pub fn with_bet<'a, Message: 'a>(
    header: Element<'a, Message>,
    bet_every: Option<usize>,
) -> Element<'a, Message> {
    match bet_every {
        Some(every) => stack![header, container(bet(every)).padding(BET_INSET)].into(),
        None => header,
    }
}

/// The name, with the label of a bet after its first line when it is one.
pub fn named<'a, Message: 'a>(
    title: Element<'a, Message>,
    bet_every: Option<usize>,
) -> Element<'a, Message> {
    match bet_every {
        Some(every) => row![title, container(bet(every)).padding(padding::top(BET_TOP))]
            .spacing(BET_GAP)
            .into(),
        None => title,
    }
}

/// The label of a bet, with how often one comes in its tooltip.
fn bet<'a, Message: 'a>(every: usize) -> Element<'a, Message> {
    tooltip(
        bet_label(),
        container(text(format::bet(every)).size(font::NOTE_SIZE))
            .padding([6, 10])
            .style(style::popup),
        tooltip::Position::Bottom,
    )
    .into()
}

pub fn beside_reviews() -> (f32, f32) {
    beside_reviews_of(font::STAT_SIZE)
}

/// How far down the price goes beside a percentage of `stat_size`, so the amount sits on its
/// line, and the gap that puts the line under the amount on the line of the count of reviews.
fn beside_reviews_of(stat_size: f32) -> (f32, f32) {
    let shift = font::baseline(stat_size, font::STAT_LINE_HEIGHT)
        - font::baseline(font::AMOUNT_SIZE, font::PRICE_LINE_HEIGHT);
    let gap =
        stat_size * font::STAT_LINE_HEIGHT - shift - font::AMOUNT_SIZE * font::PRICE_LINE_HEIGHT;

    (shift, gap.max(0.0))
}

/// The reviews and the price on the page of one game: the percentage smaller than in Discover,
/// the amount on its line and what goes under the amount on the line of the count. `price` is
/// `None` where the price doesn't matter, `Some(None)` when the game is not on sale.
pub fn detail_figures<'a, Message: Clone + 'a>(
    reviews: Option<(&Reviews, Message)>,
    price: Option<Option<&Price>>,
    currency: &Currency,
) -> Element<'a, Message> {
    let (shift, gap) = beside_reviews_of(DETAIL_STAT_SIZE);
    let shift = if reviews.is_some() { shift } else { 0.0 };
    let price = price.map(|price| {
        let price = match price {
            Some(price) => price_row(price, currency, gap),
            None => text("Not on sale on Steam")
                .size(font::INFO_SIZE)
                .style(style::muted)
                .into(),
        };
        container(price).padding(padding::top(shift))
    });

    row![]
        .push(reviews.map(|(reviews, open)| reviews_of(reviews, open, DETAIL_STAT_SIZE)))
        .push(price)
        .spacing(FIGURES_SPACING)
        .into()
}

pub fn price_row<'a, Message: 'a>(
    price: &Price,
    currency: &Currency,
    gap: f32,
) -> Element<'a, Message> {
    let discount = price.discount;
    let main = row![
        text(format::price(gamepalate_app::cost(price), currency))
            .size(font::AMOUNT_SIZE)
            .font(font::SEMIBOLD)
            .line_height(font::PRICE_LINE_HEIGHT)
    ]
    .push(discount.map(|discount| discount_badge(discount.percent)))
    .spacing(12)
    .align_y(Center);
    let context = discount.map(|discount| {
        let ends = discount.end.and_then(format::ends).map(|ends| {
            row![
                text("·").size(font::NOTE_SIZE).style(style::muted),
                text(ends).size(font::NOTE_SIZE).style(style::muted),
            ]
            .spacing(6)
        });

        row![
            rich_text![span(format::original_price(price, currency)).strikethrough(true)]
                .size(font::NOTE_SIZE)
                .style(style::muted)
                .on_link_click(never)
        ]
        .push(ends)
        .spacing(6)
    });

    column![main].push(context).spacing(gap).into()
}

fn discount_badge<'a, Message: 'a>(percent: u8) -> Element<'a, Message> {
    container(
        text(format::discount(percent))
            .size(font::NOTE_SIZE)
            .font(font::SEMIBOLD),
    )
    .padding([BADGE_PADDING, 8.0])
    .style(style::discount_badge)
    .into()
}

pub fn bet_label<'a, Message: 'a>() -> Element<'a, Message> {
    container(text("Bet").size(font::NOTE_SIZE).font(font::SEMIBOLD))
        .padding([2, 8])
        .style(style::bet)
        .into()
}

/// The reviews opposite the price: with some, a click on them is `open`.
pub fn reviews<'a, Message: Clone + 'a>(reviews: &Reviews, open: Message) -> Element<'a, Message> {
    reviews_of(reviews, open, font::STAT_SIZE)
}

fn reviews_of<'a, Message: Clone + 'a>(
    reviews: &Reviews,
    open: Message,
    stat_size: f32,
) -> Element<'a, Message> {
    match format::reviews(reviews) {
        (percent, label) if !percent.is_empty() => mouse_area(column![
            text(percent)
                .size(stat_size)
                .font(font::BOLD)
                .line_height(font::STAT_LINE_HEIGHT)
                .style(style::accent),
            text(label).size(font::NOTE_SIZE).style(style::muted),
        ])
        .on_press(open)
        .interaction(mouse::Interaction::Pointer)
        .into(),
        (_, label) => text(label).size(font::INFO_SIZE).style(style::muted).into(),
    }
}

pub fn tip(pick: Pick, would_try_hours: f64, elsewhere_hours: f64) -> String {
    match pick {
        Pick::Vote(VoteKind::WouldTry) => format::would_try_tip(would_try_hours),
        Pick::Vote(VoteKind::NotForMe) => format::NOT_FOR_ME_TIP.to_string(),
        Pick::Vote(VoteKind::Later) => format::later_tip(LATER_DAYS),
        Pick::Played => format::played_tip(elsewhere_hours),
    }
}

pub fn vote_button<'a, Message: Clone + 'a>(
    key: &'a str,
    pick: Pick,
    tip: String,
    compact: bool,
    width: Length,
    on_press: Option<Message>,
    flashed: bool,
) -> Element<'a, Message> {
    let keycap = if flashed {
        container(text(CHECK).font(font::ICONS).size(font::icon(10.0)))
            .center_x(KEYCAP_SIZE)
            .center_y(KEYCAP_SIZE)
            .style(style::keycap(true))
    } else {
        keycap(key)
    };
    let label = text(format::pick(pick))
        .size(if compact {
            COMPACT_VOTE_SIZE
        } else {
            font::VOTE_SIZE
        })
        .font(font::SEMIBOLD)
        .wrapping(text::Wrapping::None);
    // In a narrow row each button takes the width of its label, with room on both sides.
    let content = container(row![keycap, label].spacing(10).align_y(Center)).center_y(Fill);
    let (content, width) = if width == Length::Fill {
        (
            content.padding(padding::left(VOTE_INSET).right(VOTE_INSET)),
            Length::Shrink,
        )
    } else {
        (content.center_x(Fill), width)
    };
    let segment = segment(pick);
    let height = if segment == style::Segment::Alone {
        Length::Fixed(VOTE_HEIGHT)
    } else {
        Length::Fill
    };

    let button = button(content)
        .width(width)
        .height(height)
        .padding(0)
        .style(style::vote(flashed, segment))
        .on_press_maybe(on_press);

    tooltip(
        button,
        container(text(tip).size(font::NOTE_SIZE))
            .padding([6, 10])
            .style(style::popup),
        tooltip::Position::Top,
    )
    .into()
}

pub fn keycap<'a, Message: 'a>(key: &'a str) -> Container<'a, Message> {
    let keycap = container(text(key).size(font::NOTE_SIZE))
        .center_y(KEYCAP_SIZE)
        .style(style::keycap(false));

    if key.chars().count() == 1 {
        keycap.center_x(KEYCAP_SIZE)
    } else {
        keycap.padding(padding::left(KEYCAP_PADDING).right(KEYCAP_PADDING))
    }
}

pub fn key_button<'a, Message: Clone + 'a>(
    key: &'a str,
    label: &'a str,
    size: f32,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    button(
        row![keycap(key), text(label).size(size)]
            .spacing(KEY_SPACING)
            .align_y(Center),
    )
    .padding(0)
    .style(style::key_action)
    .on_press_maybe(on_press)
    .into()
}

/// Keyed buttons in one frame, all as wide: one under the other, or on two columns with
/// `split`, where an odd last one takes the whole row.
pub fn key_list<'a, Message: Clone + 'a>(
    keys: Vec<(&'a str, &'a str, Message)>,
    split: bool,
) -> Element<'a, Message> {
    let (columns, width) = if split {
        (2, KEY_GRID_WIDTH)
    } else {
        (1, KEY_LIST_WIDTH)
    };
    let rows = keys.len().div_ceil(columns);
    let mut keys = keys.into_iter();
    let mut list = column![];
    for index in 0..rows {
        if index > 0 {
            list = list.push(rule::horizontal(1).style(style::vote_seam));
        }
        let cells: Vec<_> = keys.by_ref().take(columns).collect();
        let count = cells.len();
        let mut line = row![].height(KEY_ROW_HEIGHT);
        for (cell, (key, label, on_press)) in cells.into_iter().enumerate() {
            if cell > 0 {
                line = line.push(rule::vertical(1).style(style::vote_seam));
            }
            let segment = grid_segment((index, rows), (cell, count));
            line = line.push(
                key_cell(key, label, KEY_GROUP_INSET, on_press).style(style::vote(false, segment)),
            );
        }
        list = list.push(line);
    }

    container(list)
        .width(width)
        .padding(1)
        .style(style::vote_group)
        .into()
}

fn key_cell<'a, Message: Clone + 'a>(
    key: &'a str,
    label: &'a str,
    inset: f32,
    on_press: Message,
) -> Button<'a, Message> {
    let content = row![
        keycap(key),
        text(label)
            .size(font::NOTE_SIZE)
            .wrapping(text::Wrapping::None)
    ]
    .spacing(KEY_GROUP_SPACING)
    .align_y(Center);

    button(container(content).center_y(Fill))
        .width(Fill)
        .height(Fill)
        .padding(padding::left(inset).right(inset))
        .on_press(on_press)
}

/// Two or more choices as one small segmented group, the chosen one filled like a vote.
pub fn segmented<'a, Message: Clone + 'a>(
    choices: Vec<(&'a str, bool, Message)>,
) -> Element<'a, Message> {
    let count = choices.len();
    let mut group = row![].height(Fill);
    for (index, (label, chosen, message)) in choices.into_iter().enumerate() {
        if index > 0 {
            group = group.push(rule::vertical(1).style(style::vote_seam));
        }
        let label = text(label)
            .size(font::NOTE_SIZE)
            .wrapping(text::Wrapping::None);
        group = group.push(
            button(container(label).center_y(Fill))
                .height(Fill)
                .padding(padding::left(KEY_GROUP_INSET).right(KEY_GROUP_INSET))
                .style(style::vote(chosen, segment_at(index, count)))
                .on_press(message),
        );
    }

    container(group)
        .height(SEGMENTED_HEIGHT)
        .padding(1)
        .style(style::vote_group)
        .into()
}

/// When an upcoming game comes out, in the place and the size of a price.
pub fn coming<'a, Message: 'a>(line: String) -> Element<'a, Message> {
    text(line)
        .size(font::AMOUNT_SIZE)
        .font(font::SEMIBOLD)
        .line_height(font::PRICE_LINE_HEIGHT)
        .into()
}

// Where the segment `index` of `count` sits, for a group of two or more.
fn segment_at(index: usize, count: usize) -> style::Segment {
    match index {
        0 => style::Segment::First,
        _ if index + 1 == count => style::Segment::Last,
        _ => style::Segment::Middle,
    }
}

/// Where a cell sits in a group of rows, each as the index and the count.
fn grid_segment((row, rows): (usize, usize), (cell, cells): (usize, usize)) -> style::Segment {
    match (row, cell) {
        (0, _) if cells == 1 => style::Segment::Top,
        (0, 0) => style::Segment::TopLeft,
        (0, _) => style::Segment::TopRight,
        _ if row + 1 < rows => style::Segment::Middle,
        _ if cells == 1 => style::Segment::Bottom,
        (_, 0) => style::Segment::BottomLeft,
        _ => style::Segment::BottomRight,
    }
}

pub fn moves<'a, Message: Clone + 'a>(
    on_later: Option<Message>,
    back: Option<Message>,
) -> Row<'a, Message> {
    let skip = tooltip(
        key_button("Space", "Later", font::BAR_SIZE, on_later),
        container(text(format::later_tip(LATER_DAYS)).size(font::NOTE_SIZE))
            .padding([6, 10])
            .style(style::popup),
        tooltip::Position::Top,
    );

    row![skip, key_button("⌫", "Back", font::BAR_SIZE, back)]
        .spacing(ACTION_SPACING)
        .align_y(Center)
}

fn segment(pick: Pick) -> style::Segment {
    match pick {
        Pick::Vote(VoteKind::WouldTry) => style::Segment::First,
        Pick::Vote(VoteKind::NotForMe | VoteKind::Later) => style::Segment::Last,
        Pick::Played => style::Segment::Alone,
    }
}

pub fn save_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("s")
}

pub fn note_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("n")
}

/// Save on its own: a square with only the glyph, filled like a chosen vote while the game
/// is saved. Save is no vote in place of the others, so it stays out of their group.
pub fn save_button<'a, Message: Clone + 'a>(
    saved: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let button = button(
        container(
            text(font::BOOKMARK)
                .font(font::ICONS)
                .size(font::icon(11.0)),
        )
        .center_x(Fill)
        .center_y(Fill),
    )
    .width(VOTE_HEIGHT)
    .height(VOTE_HEIGHT)
    .padding(0)
    .style(style::vote(saved, style::Segment::Alone))
    .on_press_maybe(on_press);

    tooltip(
        button,
        container(text(format::save_tip(saved)).size(font::NOTE_SIZE))
            .padding([6, 10])
            .style(style::popup),
        tooltip::Position::Top,
    )
    .into()
}

/// The two verdicts as one segmented group, then Played on its own unless `played` is false, then
/// Save and the note if there are any.
pub fn vote_buttons<'a, Message: 'a>(
    button: impl Fn(&'a str, Pick) -> Element<'a, Message>,
    played: bool,
    save: Option<Element<'a, Message>>,
    note: Option<Element<'a, Message>>,
) -> Row<'a, Message> {
    let [would_try, not_for_me, played_button] = PICKS.map(|(key, pick)| button(key, pick));
    let seam = || rule::vertical(1).style(style::vote_seam);
    let verdicts = container(row![would_try, seam(), not_for_me].height(Fill))
        .height(VOTE_HEIGHT)
        .padding(1)
        .style(style::vote_group);

    row![verdicts]
        .push(played.then_some(played_button))
        .push(save)
        .push(note)
        .spacing(GROUP_SPACING)
        .align_y(Center)
}

/// Play, Show in library and Hide, the buttons that take the place of the votes in Play.
/// All have the same width, which a narrow window makes smaller.
pub fn backlog_buttons<'a, Message: Clone + 'a>(
    compact: bool,
    play: Option<Message>,
    show: Option<Message>,
    hide: Option<Message>,
) -> Row<'a, Message> {
    row![
        action_button(compact, "Play", format::PLAY_TIP, style::primary, play),
        action_button(
            compact,
            "Show in library",
            format::SHOW_IN_LIBRARY_TIP,
            style::outlined,
            show
        ),
        action_button(compact, "Hide", format::HIDE_TIP, style::outlined, hide),
    ]
    .spacing(VOTE_SPACING)
    .align_y(Center)
}

/// What Open in Steam takes in the row of the votes: its button and the space after it.
pub const OPEN_IN_STEAM_SPACE: f32 = COMPACT_BACKLOG_WIDTH + GROUP_SPACING;

/// Open in Steam, as wide as the compact buttons of Play, before the votes.
pub fn open_in_steam_button<'a, Message: Clone + 'a>(
    on_press: Option<Message>,
) -> Element<'a, Message> {
    action_button(
        true,
        "Open in Steam",
        format::OPEN_IN_STEAM_TIP,
        style::primary,
        on_press,
    )
}

fn action_button<'a, Message: Clone + 'a>(
    compact: bool,
    label: &'a str,
    tip: &'a str,
    style: fn(&iced::Theme, button::Status) -> button::Style,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let (size, width) = if compact {
        (COMPACT_VOTE_SIZE, COMPACT_BACKLOG_WIDTH)
    } else {
        (font::VOTE_SIZE, BACKLOG_WIDTH)
    };
    let label = text(label)
        .size(size)
        .font(font::SEMIBOLD)
        .wrapping(text::Wrapping::None)
        .width(Fill)
        .height(Fill)
        .align_x(Center)
        .align_y(Center);

    tooltip(
        button(label)
            .width(width)
            .height(VOTE_HEIGHT)
            .padding(0)
            .style(style)
            .on_press_maybe(on_press),
        container(text(tip).size(font::NOTE_SIZE))
            .padding([6, 10])
            .style(style::popup),
        tooltip::Position::Top,
    )
    .into()
}

pub fn vote_width(available: f32, beside: f32) -> Length {
    let verdicts = 2.0 * VOTE_WIDTH + 1.0 + 2.0 * 1.0;
    let needed = verdicts + GROUP_SPACING + VOTE_WIDTH + VOTE_SPACING + beside;

    if available >= needed {
        Length::Fixed(VOTE_WIDTH)
    } else {
        Length::Fill
    }
}

pub fn links<'a, Message: Clone + 'a>(
    on_press: impl Fn(Link) -> Option<Message>,
) -> Element<'a, Message> {
    row![
        style::divider(),
        link_buttons(&Link::ALL, font::BAR_SIZE, on_press)
    ]
    .spacing(ACTION_SPACING)
    .align_y(Center)
    .into()
}

/// The links with their keys, in a row.
pub fn link_buttons<'a, Message: Clone + 'a>(
    links: &[Link],
    size: f32,
    on_press: impl Fn(Link) -> Option<Message>,
) -> Row<'a, Message> {
    row(links
        .iter()
        .map(|&link| key_button(link.key(), link.label(), size, on_press(link))))
    .spacing(ACTION_SPACING)
    .align_y(Center)
}

/// The parts of one game's page, which [`body`] lays out.
pub struct Body<'a, Message> {
    /// The name and the lines under it.
    pub heading: Element<'a, Message>,
    /// The reviews and the price, right of the heading.
    pub figures: Element<'a, Message>,
    /// The screenshots, at the width and height given.
    pub gallery: Box<dyn FnOnce(f32, f32) -> Element<'a, Message> + 'a>,
    /// The row under the thumbnails, at the width given: the sheets and the links.
    pub strip: Box<dyn FnOnce(f32) -> Element<'a, Message> + 'a>,
}

/// One game in `size`: the heading and the figures on top, then the screenshots as wide as the
/// page and the row of keys under the thumbnails. The screenshots shrink until the row fits the
/// height, and the page narrows with them.
pub fn body<'a, Message: 'a>(
    parts: Body<'a, Message>,
    size: Size,
    max_shot_width: f32,
    thumbnails: showcase::Thumbnails,
) -> Element<'a, Message> {
    let layout = body_layout(size, max_shot_width, thumbnails);
    let shot = layout.shot;
    let heading = container(parts.heading).width(Fill);
    let top: Element<'a, Message> = if layout.narrow {
        column![heading, parts.figures]
            .spacing(STRIP_SPACING)
            .into()
    } else {
        row![heading, parts.figures]
            .spacing(BODY_GAP)
            .align_y(Center)
            .into()
    };
    let gallery = column![
        (parts.gallery)(shot, shot * 9.0 / 16.0),
        (parts.strip)(shot)
    ]
    .spacing(STRIP_SPACING);

    scrollable(
        container(column![top, gallery].spacing(BODY_SPACING).width(shot))
            .center_x(Fill)
            .padding(padding::right(SCROLLBAR_GAP)),
    )
    .height(Fill)
    .into()
}

/// The key that opens the games like the one of the page.
pub fn more_like_button<'a, Message: Clone + 'a>(on_press: Message) -> Element<'a, Message> {
    key_button("L", "More like this", font::NOTE_SIZE, Some(on_press))
}

/// The same key alone, as a row of `key_list`.
pub fn more_like_row<'a, Message: Clone + 'a>(on_press: Message) -> Element<'a, Message> {
    // The frame of the list is around its cells, here the button draws it
    key_cell("L", "More like this", KEY_GROUP_INSET + 1.0, on_press)
        .width(KEY_LIST_WIDTH)
        .height(KEY_ROW_HEIGHT + 2.0)
        .style(style::vote(false, style::Segment::Alone))
        .into()
}

/// The row under the thumbnails: the keys of the sheets and the one of the games like this from
/// the left edge, the links up to the right one. When they don't fit on one line, the links go
/// under the keys.
pub fn strip<'a, Message: Clone + 'a>(
    width: f32,
    sheets: Option<Element<'a, Message>>,
    more_like: Option<Message>,
    links: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let one_line = if more_like.is_some() {
        ONE_LINE_STRIP + MORE_LIKE_SPACE
    } else {
        ONE_LINE_STRIP
    };
    if sheets.is_none()
        && more_like.is_none()
        && let Some(links) = links
    {
        return links;
    }
    let keys = row![]
        .push(sheets)
        .push(more_like.map(more_like_button))
        .spacing(ACTION_SPACING)
        .align_y(Center);
    match links {
        Some(links) if width >= one_line => row![keys, space().width(Fill), links]
            .height(STRIP_HEIGHT)
            .align_y(Center)
            .into(),
        links => column![keys.wrap().vertical_spacing(STRIP_LINE_SPACING)]
            .push(links)
            .spacing(STRIP_LINE_SPACING)
            .into(),
    }
}

/// How one game's page fits a room.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BodyLayout {
    /// The width of the screenshots, and of the page.
    shot: f32,
    /// The reviews and the price go under the name.
    narrow: bool,
}

/// The screenshot takes the whole width, unless the height can't hold it with the heading above
/// and the row of keys under the thumbnails.
fn body_layout(size: Size, max_shot_width: f32, thumbnails: showcase::Thumbnails) -> BodyLayout {
    let room = size.width - SCROLLBAR_GAP;
    let shot_under = |heading: f32| {
        showcase::screenshot_width(
            room,
            size.height - heading - BODY_SPACING - STRIP_SPACING - STRIP_HEIGHT,
            MIN_SHOT_WIDTH,
            max_shot_width,
            thumbnails,
        )
    };
    let shot = shot_under(HEADING_HEIGHT);
    let narrow = shot < NARROW_WIDTH;

    BodyLayout {
        shot: if narrow {
            shot_under(NARROW_HEADING_HEIGHT)
        } else {
            shot
        },
        narrow,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_of_keys_rounds_only_the_corners_of_its_frame() {
        use style::Segment::{Bottom, BottomLeft, BottomRight, Middle, Top, TopLeft, TopRight};

        let list = |rows| {
            (0..rows)
                .map(|row| grid_segment((row, rows), (0, 1)))
                .collect::<Vec<_>>()
        };
        assert_eq!(list(4), [Top, Middle, Middle, Bottom]);
        assert_eq!(list(3), [Top, Middle, Bottom]);

        let pair = |row| [0, 1].map(|cell| grid_segment((row, 2), (cell, 2)));
        assert_eq!(pair(0), [TopLeft, TopRight]);
        assert_eq!(pair(1), [BottomLeft, BottomRight]);
        assert_eq!(grid_segment((1, 2), (0, 1)), Bottom);
    }

    #[test]
    fn a_segmented_group_rounds_only_its_outer_ends() {
        let segments = |count| {
            (0..count)
                .map(|index| segment_at(index, count))
                .collect::<Vec<_>>()
        };

        assert_eq!(segments(2), [style::Segment::First, style::Segment::Last]);
        assert_eq!(
            segments(3),
            [
                style::Segment::First,
                style::Segment::Middle,
                style::Segment::Last
            ]
        );
    }

    const SMALL: showcase::Thumbnails = showcase::Thumbnails::SMALL;

    #[test]
    fn a_tall_room_gives_the_screenshot_the_whole_width() {
        let layout = body_layout(Size::new(1100.0, 900.0), 1200.0, SMALL);

        assert_eq!(layout.shot, 1100.0 - SCROLLBAR_GAP);
        assert!(!layout.narrow);
    }

    #[test]
    fn a_short_room_shrinks_the_screenshot_to_keep_the_row_of_keys_in_view() {
        let layout = body_layout(Size::new(1100.0, 630.0), 1536.0, SMALL);
        let under = HEADING_HEIGHT + BODY_SPACING + STRIP_SPACING + STRIP_HEIGHT;

        assert_eq!(
            layout.shot,
            showcase::screenshot_width(f32::MAX, 630.0 - under, MIN_SHOT_WIDTH, 1536.0, SMALL)
        );
        assert!(layout.shot < 1100.0 - SCROLLBAR_GAP);
    }

    #[test]
    fn the_smaller_thumbnails_leave_a_wider_screenshot_in_a_short_room() {
        let size = Size::new(1100.0, 630.0);

        assert!(
            body_layout(size, 1536.0, SMALL).shot
                > body_layout(size, 1536.0, showcase::Thumbnails::LARGE).shot
        );
    }

    #[test]
    fn the_screenshots_never_shrink_below_the_least_width() {
        let layout = body_layout(Size::new(1100.0, 150.0), 1200.0, SMALL);

        assert_eq!(layout.shot, MIN_SHOT_WIDTH);
    }

    #[test]
    fn a_narrow_room_puts_the_figures_under_the_name() {
        let layout = body_layout(Size::new(480.0, 900.0), 1200.0, SMALL);
        let wide = body_layout(
            Size::new(NARROW_WIDTH + SCROLLBAR_GAP, 900.0),
            1200.0,
            SMALL,
        );

        assert!(layout.narrow);
        assert_eq!(layout.shot, 480.0 - SCROLLBAR_GAP);
        assert!(!wide.narrow);
    }

    #[test]
    fn beside_the_reviews_the_price_lines_up_with_them() {
        assert_eq!(beside_reviews(), beside_reviews_of(font::STAT_SIZE));
        for stat_size in [font::STAT_SIZE, DETAIL_STAT_SIZE] {
            let (shift, gap) = beside_reviews_of(stat_size);
            let price_height = font::AMOUNT_SIZE * font::PRICE_LINE_HEIGHT;
            let price_baseline = shift + font::baseline(font::AMOUNT_SIZE, font::PRICE_LINE_HEIGHT);

            assert!(
                (price_baseline - font::baseline(stat_size, font::STAT_LINE_HEIGHT)).abs() < 1e-4
            );
            assert!((shift + price_height + gap - stat_size * font::STAT_LINE_HEIGHT).abs() < 0.01);
            assert!(gap >= 0.0);
            assert!(font::NOTE_SIZE * 1.3 + 2.0 * BADGE_PADDING <= price_height);
        }
    }

    #[test]
    fn the_vote_buttons_stop_growing_once_there_is_room() {
        assert_eq!(vote_width(539.0, 0.0), Length::Fixed(VOTE_WIDTH));
        assert_eq!(vote_width(538.0, 0.0), Length::Fill);
        assert_eq!(vote_width(719.0, 180.0), Length::Fixed(VOTE_WIDTH));
        assert_eq!(vote_width(718.0, 180.0), Length::Fill);
    }

    #[test]
    fn the_keys_one_to_three_are_the_votes_and_played() {
        assert_eq!(pick_key("1"), Some(Pick::Vote(VoteKind::WouldTry)));
        assert_eq!(pick_key("2"), Some(Pick::Vote(VoteKind::NotForMe)));
        assert_eq!(pick_key("3"), Some(Pick::Played));
        for key in ["4", "5", "6", "7"] {
            assert_eq!(pick_key(key), None);
        }
    }

    #[test]
    fn n_is_the_note_in_either_case() {
        assert!(note_key("n"));
        assert!(note_key("N"));
        for key in ["1", "s", "nn", ""] {
            assert!(!note_key(key));
        }
    }

    #[test]
    fn s_is_the_save_in_either_case() {
        assert!(save_key("s"));
        assert!(save_key("S"));
        for key in ["1", "q", "ss", ""] {
            assert!(!save_key(key));
        }
    }

    #[test]
    fn q_w_and_e_are_the_links_in_either_case() {
        assert_eq!(link_key("q"), Some(Link::Steam));
        assert_eq!(link_key("W"), Some(Link::Eneba));
        assert_eq!(link_key("e"), Some(Link::Hltb));
        assert_eq!(link_key("E"), Some(Link::Hltb));
        for key in ["4", "5", "6", "7"] {
            assert_eq!(link_key(key), None);
        }
    }

    #[test]
    fn a_pick_saves_its_own_kind_of_vote_and_played_saves_none() {
        assert_eq!(
            Pick::Vote(VoteKind::WouldTry).ballot(),
            Some(VoteKind::WouldTry)
        );
        assert_eq!(
            Pick::Vote(VoteKind::NotForMe).ballot(),
            Some(VoteKind::NotForMe)
        );
        assert_eq!(Pick::Played.ballot(), None);
    }

    #[test]
    fn every_vote_has_a_tip_with_the_hours_of_the_config() {
        assert_eq!(
            tip(Pick::Vote(VoteKind::WouldTry), 5.0, 20.0),
            "Counts as 5 h of play in your taste. Stays in Votes for when it's on sale."
        );
        assert_eq!(
            tip(Pick::Vote(VoteKind::NotForMe), 5.0, 20.0),
            "Not your kind of game, or not this one. It won't come back."
        );
        assert_eq!(
            tip(Pick::Played, 5.0, 20.0),
            "Counts as 20 h of play, like a game in your Library"
        );
        assert_eq!(
            tip(Pick::Vote(VoteKind::WouldTry), 3.0, 20.0),
            "Counts as 3 h of play in your taste. Stays in Votes for when it's on sale."
        );
    }

    #[test]
    fn the_longest_label_fits_in_a_vote_button() {
        let longest = PICKS
            .iter()
            .map(|(_, pick)| format::pick(*pick).chars().count())
            .max();

        assert_eq!(longest, Some("Played, liked it".chars().count()));
    }
}
