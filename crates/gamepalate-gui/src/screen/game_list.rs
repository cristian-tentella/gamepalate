use std::ops::Range;

use gamepalate_app::{AppId, Currency, Price, Reviews};
use iced::{
    Center, ContentFit, Element, Fill, Right, Size, Task,
    keyboard::{Key, key::Named},
    padding,
    widget::{
        Id, column, container, image, mouse_area, opaque, operation, responsive, row, rule,
        scrollable,
        scrollable::{AbsoluteOffset, Viewport},
        space, stack, text,
        text::Wrapping,
    },
};

use super::{
    game::{self, Link, VOTE_HEIGHT},
    showcase::{self, Showcase, images::Picture},
};
use crate::{font, format, style};

pub const LIST_WIDTH: f32 = 340.0;
/// The rows of games in Votes and Refine: a picture, a name in up to two lines, the price.
pub const ROW_HEIGHT: f32 = 54.0;
/// The titles of the sections of Saved, lower than the games under them.
pub const TITLE_HEIGHT: f32 = 32.0;
/// Pictures are small, and scrolling back should not load them again.
pub const PICTURES_KEPT: usize = 200;
const PICTURE_WIDTH: f32 = 82.0;
const PICTURE_HEIGHT: f32 = 39.0;
const PICTURE_RADIUS: f32 = 4.0;
const NAME_HEIGHT: f32 = 2.0 * 1.3 * font::BAR_SIZE;
pub const LIST_PADDING: f32 = 12.0;
const SCROLLBAR_GAP: f32 = 12.0;
/// The height of the window before the first `Scrolled` tells the real one.
pub const FIRST_HEIGHT: f32 = 1_500.0;

/// A line of a [`GameList`]: a game, or something between the games that the arrows skip.
pub trait Line: Copy + PartialEq {
    fn game(self) -> Option<AppId>;

    /// A title, which the first game under it brings into view.
    fn is_title(self) -> bool {
        false
    }
}

impl Line for AppId {
    fn game(self) -> Option<AppId> {
        Some(self)
    }
}

/// The list on the left of Votes and Refine: it builds only the lines near the window, and the
/// selection, always on a game when there is one, moves with ↑ ↓ and stays in sight.
pub struct GameList<L> {
    id: Id,
    row_height: f32,
    title_height: f32,
    lines: Vec<L>,
    /// Where each line starts, and at the end the height of them all.
    tops: Vec<f32>,
    selected: usize,
    viewport: Option<(f32, f32)>,
}

impl<L: Line> GameList<L> {
    pub fn new(id: Id, row_height: f32) -> GameList<L> {
        GameList {
            id,
            row_height,
            title_height: row_height,
            lines: Vec::new(),
            tops: vec![0.0],
            selected: 0,
            viewport: None,
        }
    }

    /// Titles of `height` instead of a row.
    pub fn with_title_height(mut self, height: f32) -> GameList<L> {
        self.title_height = height;
        self
    }

    pub fn lines(&self) -> &[L] {
        &self.lines
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn current(&self) -> Option<AppId> {
        self.lines.get(self.selected).and_then(|line| line.game())
    }

    /// The lines built now, near the window.
    pub fn near(&self) -> Range<usize> {
        let (offset, height) = self.viewport.unwrap_or((0.0, FIRST_HEIGHT));
        shown(&self.tops, offset, height)
    }

    pub fn has_games(&self) -> bool {
        self.lines.iter().any(|line| line.game().is_some())
    }

    /// New lines, with the selection where it was.
    pub fn set_lines(&mut self, lines: Vec<L>) {
        self.lines = lines;
        self.tops = tops(&self.lines, self.row_height, self.title_height);
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index;
    }

    pub fn scrolled(&mut self, viewport: Viewport) {
        self.viewport = Some((viewport.absolute_offset().y, viewport.bounds().height));
    }

    pub fn previous<M: Send + 'static>(&mut self) -> Task<M> {
        self.selected = previous_game(&self.lines, self.selected);
        self.reveal()
    }

    pub fn next<M: Send + 'static>(&mut self) -> Task<M> {
        self.selected = next_game(&self.lines, self.selected);
        self.reveal()
    }

    /// New lines, with the selection on the same game if it is still there.
    pub fn refresh<M: Send + 'static>(&mut self, lines: Vec<L>) -> Task<M> {
        let selected = self.lines.get(self.selected).copied();
        self.set_lines(lines);
        self.selected = kept_selection(&self.lines, selected, self.selected);

        self.reveal()
    }

    /// New lines, from the first game at the top.
    pub fn restart<M: Send + 'static>(&mut self, lines: Vec<L>) -> Task<M> {
        self.set_lines(lines);
        self.selected = first_game(&self.lines);

        self.scroll_to(0.0)
    }

    /// New lines, with `id` selected at the top of a list not shown yet.
    pub fn open_on<M: Send + 'static>(&mut self, lines: Vec<L>, id: AppId) -> Task<M> {
        self.set_lines(lines);
        self.selected = self
            .lines
            .iter()
            .position(|line| line.game() == Some(id))
            .unwrap_or_else(|| first_game(&self.lines));
        let top = self.tops[line_top(&self.lines, self.selected).min(self.lines.len())];
        self.viewport = Some((top, FIRST_HEIGHT));

        operation::scroll_to(
            self.id.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(top),
            },
        )
    }

    /// Tells the showcase the game shown and loads the games around it.
    pub fn load(&self, showcase: &mut Showcase, has_reviews: bool) -> Task<showcase::Message> {
        showcase.follow(self.current(), has_reviews);
        let ids: Vec<AppId> = self.lines.iter().filter_map(|line| line.game()).collect();
        let selected = self.lines[..self.selected.min(self.lines.len())]
            .iter()
            .filter(|line| line.game().is_some())
            .count();
        let end = (selected + showcase::AHEAD + 1).min(ids.len());
        let start = selected.saturating_sub(showcase::BEHIND).min(end);

        showcase.load(&ids[selected.min(end)..end], &ids[start..end], &[])
    }

    /// The lines near the window, each from `line`, with the room of the others above and below.
    pub fn view<'a, M: 'a>(
        &self,
        line: impl Fn(usize, L) -> Option<Element<'a, M>>,
        on_scroll: fn(Viewport) -> M,
    ) -> Element<'a, M> {
        let (offset, height) = self.viewport.unwrap_or((0.0, FIRST_HEIGHT));
        let range = shown(&self.tops, offset, height);
        let above = self.tops[range.start];
        let below = self.tops[self.lines.len()] - self.tops[range.end];
        let built = range.filter_map(|index| line(index, self.lines[index]));

        scrollable(
            container(
                column![space().height(above)]
                    .extend(built)
                    .push(space().height(below)),
            )
            .padding(padding::right(SCROLLBAR_GAP)),
        )
        .id(self.id.clone())
        .on_scroll(on_scroll)
        .height(Fill)
        .into()
    }

    fn reveal<M: Send + 'static>(&mut self) -> Task<M> {
        let Some((offset, height)) = self.viewport else {
            return Task::none();
        };
        let top = line_top(&self.lines, self.selected);
        match scroll_target(&self.tops, top, self.selected, offset, height) {
            Some(y) => self.scroll_to(y),
            None => Task::none(),
        }
    }

    // iced reports the viewport only later, and until then the lines built are those of the
    // new place.
    fn scroll_to<M: Send + 'static>(&mut self, y: f32) -> Task<M> {
        self.viewport = Some(scrolled_to(self.viewport, y));
        operation::scroll_to(
            self.id.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(y),
            },
        )
    }
}

/// The parts of a screen made of a list and a game: [`view`] lays them out.
pub struct Layout<'a, M> {
    /// The tools above the list, which the sidebar pads.
    pub tools: Element<'a, M>,
    /// The list, or the note that stands for it.
    pub list: Element<'a, M>,
    /// The page of the selected game.
    pub card: Element<'a, M>,
    /// The buttons under the page, at the width given.
    pub buttons: Box<dyn Fn(f32) -> Element<'a, M> + 'a>,
    pub toast: Option<Element<'a, M>>,
    /// The panel of the filters, open under `tools_height` of tools, and what a click outside
    /// sends.
    pub panel: Option<(Element<'a, M>, M)>,
    pub tools_height: f32,
}

/// The sidebar of 340 px on the left, the page of the game on the right with the buttons at the
/// bottom, and the zoom and the popups of the showcase over everything.
pub fn view<'a, M: Clone + 'a>(
    parts: Layout<'a, M>,
    showcase: &'a Showcase,
    name: Option<&'a str>,
    on_showcase: fn(showcase::Message) -> M,
) -> Element<'a, M> {
    let sidebar = column![
        container(parts.tools).padding(LIST_PADDING),
        style::separator(),
        parts.list,
    ];
    let card = container(parts.card)
        .padding(16)
        .width(Fill)
        .height(Fill)
        .clip(true);
    let buttons = parts.buttons;
    let buttons =
        container(container(responsive(move |size| buttons(size.width))).height(VOTE_HEIGHT))
            .padding([10, 20])
            .width(Fill);
    let panel = parts.panel.map(|(panel, close)| {
        let panel = container(scrollable(panel).spacing(8))
            .padding(20)
            .style(style::popup);
        stack![
            opaque(mouse_area(space().width(Fill).height(Fill)).on_press(close)),
            container(opaque(panel))
                .padding(padding::top(LIST_PADDING + parts.tools_height + 8.0).left(LIST_PADDING)),
        ]
    });

    stack![row![
        container(sidebar).width(LIST_WIDTH).height(Fill),
        rule::vertical(1).style(rule::weak),
        column![stack![card].push(parts.toast), style::separator(), buttons],
    ]]
    .push(panel)
    .push(showcase.zoom().map(|zoom| zoom.map(on_showcase)))
    .push(
        name.and_then(|name| showcase.popup(name))
            .map(|popup| popup.map(on_showcase)),
    )
    .into()
}

/// What the page of a game shows besides the showcase.
pub struct Page<'a, M> {
    pub id: AppId,
    pub name: &'a str,
    /// The line under the year and the developers: the vote.
    pub under_name: Option<Element<'a, M>>,
    pub reviews: Option<&'a Reviews>,
    /// `None` where the price doesn't matter, as for the games owned; `Some(None)` when the game
    /// is not on sale.
    pub price: Option<Option<&'a Price>>,
    /// When a game still to come out comes out, in place of the price.
    pub coming: Option<String>,
    pub currency: &'a Currency,
    /// How often a bet comes, for the label beside the name of a bet.
    pub bet_every: Option<usize>,
    /// Opens the games like this one. `None` for a game out of the catalog, which has no list.
    pub more_like: Option<M>,
    /// The links under the thumbnails.
    pub links: &'a [Link],
}

/// The picture of a row, or a grey box while it loads.
pub fn row_picture<'a, M: 'a>(picture: Option<&Picture>) -> Element<'a, M> {
    match picture {
        Some(Picture::Ready(allocation)) => image(allocation.handle().clone())
            .width(PICTURE_WIDTH)
            .height(PICTURE_HEIGHT)
            .content_fit(ContentFit::Cover)
            .border_radius(PICTURE_RADIUS)
            .into(),
        Some(Picture::Loading | Picture::Failed) | None => container(space())
            .width(PICTURE_WIDTH)
            .height(PICTURE_HEIGHT)
            .style(style::picture)
            .into(),
    }
}

/// The name of a row, in up to two lines, after what goes before it.
pub fn row_name<'a, M: 'a>(before: Option<Element<'a, M>>, name: &str) -> Element<'a, M> {
    container(
        row![]
            .push(before)
            .push(
                text(plain_name(name))
                    .size(font::BAR_SIZE)
                    .wrapping(Wrapping::WordOrGlyph),
            )
            .spacing(4)
            .align_y(Center),
    )
    .width(Fill)
    .max_height(NAME_HEIGHT)
    .clip(true)
    .into()
}

/// The price of a row, with the discount under it; for a game still to come out, when it comes
/// out instead.
pub fn row_price<'a, M: 'a>(
    price: Option<Price>,
    coming: Option<String>,
    currency: &Currency,
) -> Element<'a, M> {
    let note = |line: String| text(line).size(font::NOTE_SIZE).wrapping(Wrapping::None);
    let discount = price
        .filter(|_| coming.is_none())
        .and_then(|price| price.discount)
        .map(|discount| {
            container(note(format::discount(discount.percent)).font(font::SEMIBOLD))
                .padding([1, 6])
                .style(style::discount_badge)
        });
    column![note(row_amount(price, coming, currency))]
        .push(discount)
        .spacing(3)
        .align_x(Right)
        .into()
}

fn row_amount(price: Option<Price>, coming: Option<String>, currency: &Currency) -> String {
    coming.unwrap_or_else(|| {
        price.map_or_else(
            || "—".to_string(),
            |price| format::price(gamepalate_app::cost(&price), currency),
        )
    })
}

/// The sign beside the name of a game voted before it came out, and out for a few days.
pub fn out_now<'a, M: 'a>() -> Element<'a, M> {
    container(text("Out now").size(font::NOTE_SIZE).font(font::SEMIBOLD))
        .padding([1, 6])
        .style(style::discount_badge)
        .into()
}

/// The name for a row, without the ® and ™ that take room and say nothing there.
fn plain_name(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, '®' | '™')).collect()
}

pub fn page<'a, M: Clone + 'a>(
    showcase: &'a Showcase,
    game: Page<'a, M>,
    size: Size,
    scale: f32,
    on_showcase: fn(showcase::Message) -> M,
    on_link: fn(Link) -> M,
) -> Element<'a, M> {
    let id = game.id;
    let links = game.links;
    let more_like = game.more_like;

    game::body(
        game::Body {
            heading: column![game::named(game::detail_title(game.name), game.bet_every)]
                .push(showcase.byline(id).map(|line| line.map(on_showcase)))
                .push(game.under_name)
                .spacing(4)
                .into(),
            figures: match game.coming {
                Some(coming) => game::coming(coming),
                None => game::detail_figures(
                    game.reviews
                        .map(|reviews| (reviews, on_showcase(showcase::Message::ToggleReviews))),
                    game.price,
                    game.currency,
                ),
            },
            gallery: Box::new(move |width, height| {
                showcase.gallery(id, width, height, scale).map(on_showcase)
            }),
            strip: Box::new(move |width| {
                let links = game::link_buttons(links, font::NOTE_SIZE, |link| Some(on_link(link)));
                let sheets = showcase.strip(id).map(|sheets| sheets.map(on_showcase));
                game::strip(width, sheets, more_like.clone(), Some(links.into()))
            }),
        },
        size,
        showcase::max_screenshot_width(scale),
        showcase.thumbnails(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Previous,
    Next,
}

/// What a key does to the list and to the page of the game.
#[derive(Clone, Debug)]
pub enum PageKey {
    Step(Step),
    Showcase(showcase::Message),
    MoreLike,
}

/// ↑ ↓ in the list; L for the games like this one; Esc, ← →, P, M, D, T, R, F, K and J on the
/// showcase.
pub fn page_key(key: &Key) -> Option<PageKey> {
    let showcase = |message| Some(PageKey::Showcase(message));
    match key {
        Key::Named(Named::ArrowUp) => Some(PageKey::Step(Step::Previous)),
        Key::Named(Named::ArrowDown) => Some(PageKey::Step(Step::Next)),
        Key::Named(Named::Escape) => showcase(showcase::Message::Close),
        Key::Named(Named::ArrowRight) => showcase(showcase::Message::NextScreenshot),
        Key::Named(Named::ArrowLeft) => showcase(showcase::Message::PreviousScreenshot),
        Key::Character(character) => match character.to_ascii_lowercase().as_str() {
            "p" => showcase(showcase::Message::PlayOrPause),
            "m" => showcase(showcase::Message::SwitchMute),
            "d" => showcase(showcase::Message::ToggleAbout),
            "t" => showcase(showcase::Message::ToggleTags),
            "r" => showcase(showcase::Message::ToggleReviews),
            "f" => showcase(showcase::Message::ToggleFeatureSheet),
            "k" => showcase(showcase::Message::ScrollUp),
            "j" => showcase(showcase::Message::ScrollDown),
            "l" => Some(PageKey::MoreLike),
            _ => None,
        },
        Key::Named(_) | Key::Unidentified => None,
    }
}

/// With a popup open, ↑ ↓ scroll it instead of moving in the list.
pub fn popup_scroll(step: Step) -> showcase::Message {
    match step {
        Step::Previous => showcase::Message::ScrollUp,
        Step::Next => showcase::Message::ScrollDown,
    }
}

/// The messages of the showcase that act on the page, which an open panel stops.
pub fn acts_on_the_page(message: &showcase::Message) -> bool {
    matches!(
        message,
        showcase::Message::NextScreenshot
            | showcase::Message::PreviousScreenshot
            | showcase::Message::ToggleAbout
            | showcase::Message::ToggleTags
            | showcase::Message::ToggleReviews
            | showcase::Message::ToggleFeatureSheet
            | showcase::Message::ScrollUp
            | showcase::Message::ScrollDown
            | showcase::Message::PlayOrPause
            | showcase::Message::SwitchMute
    )
}

/// Where the selection goes once the lines change: on the same line if it is still there, then
/// on the same game elsewhere, otherwise on the game that took its place.
pub fn kept_selection<L: Line>(lines: &[L], selected: Option<L>, index: usize) -> usize {
    let game = selected.and_then(Line::game);
    selected
        .and_then(|selected| lines.iter().position(|&line| line == selected))
        .or_else(|| game.and_then(|id| lines.iter().position(|line| line.game() == Some(id))))
        .unwrap_or_else(|| {
            let index = index.min(lines.len().saturating_sub(1));
            let after = lines[index..].iter().position(|line| line.game().is_some());
            after
                .map(|after| index + after)
                .unwrap_or_else(|| previous_game(lines, index))
        })
}

pub fn first_game<L: Line>(lines: &[L]) -> usize {
    lines
        .iter()
        .position(|line| line.game().is_some())
        .unwrap_or(0)
}

/// The game after `index`; the last one stays.
pub fn next_game<L: Line>(lines: &[L], index: usize) -> usize {
    lines
        .iter()
        .enumerate()
        .skip(index + 1)
        .find(|(_, line)| line.game().is_some())
        .map_or(index, |(next, _)| next)
}

/// The game before `index`; the first one stays.
pub fn previous_game<L: Line>(lines: &[L], index: usize) -> usize {
    lines[..index.min(lines.len())]
        .iter()
        .rposition(|line| line.game().is_some())
        .unwrap_or(index)
}

/// The first line to bring into view with the line at `index`: the title right above it too.
pub fn line_top<L: Line>(lines: &[L], index: usize) -> usize {
    match index.checked_sub(1).and_then(|above| lines.get(above)) {
        Some(line) if line.is_title() => index - 1,
        _ => index,
    }
}

/// Where each line starts, and at the end the height of them all.
fn tops<L: Line>(lines: &[L], row_height: f32, title_height: f32) -> Vec<f32> {
    let mut tops = Vec::with_capacity(lines.len() + 1);
    let mut top = 0.0;
    tops.push(top);
    for line in lines {
        top += if line.is_title() {
            title_height
        } else {
            row_height
        };
        tops.push(top);
    }
    tops
}

/// The line at `y`, or the count of the lines past the end.
fn line_at(tops: &[f32], y: f32) -> usize {
    tops.partition_point(|&top| top <= y).saturating_sub(1)
}

/// The lines a view builds: those in sight, and a screen more above and below.
fn shown(tops: &[f32], offset: f32, height: f32) -> Range<usize> {
    let count = tops.len() - 1;
    let offset = offset.max(0.0);
    let height = height.max(0.0);
    let start = line_at(tops, offset - height).min(count);
    let bottom = offset + 2.0 * height;
    let end = tops.partition_point(|&top| top < bottom).min(count);

    start..end.max(start)
}

fn scrolled_to(viewport: Option<(f32, f32)>, offset: f32) -> (f32, f32) {
    (offset, viewport.map_or(FIRST_HEIGHT, |(_, height)| height))
}

/// Where to scroll so the lines from `first` to `index` are in sight, if they are not.
fn scroll_target(
    tops: &[f32],
    first: usize,
    index: usize,
    offset: f32,
    height: f32,
) -> Option<f32> {
    let top = tops[first.min(tops.len() - 1)];
    let bottom = tops[(index + 1).min(tops.len() - 1)];

    if top < offset {
        Some(top)
    } else if bottom > offset + height {
        Some(bottom - height)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use gamepalate_app::{ReleasePrecision, Timestamp};
    use iced::keyboard::Key;

    use super::*;

    #[test]
    fn a_game_still_to_come_out_shows_when_in_place_of_the_price() {
        let currency = Currency::italian();
        let price = Some(Price {
            original_cents: 1999,
            discount: None,
        });
        let coming = format::coming(Some(Timestamp(1_804_852_800_000)), ReleasePrecision::Year);

        assert_eq!(row_amount(price, Some(coming), &currency), "Coming 2027");
        assert_eq!(
            row_amount(None, Some("Coming soon".to_string()), &currency),
            "Coming soon"
        );
    }

    #[test]
    fn a_game_without_a_price_shows_a_dash() {
        let currency = Currency::italian();
        let price = Price {
            original_cents: 2999,
            discount: None,
        };

        assert_eq!(row_amount(None, None, &currency), "—");
        assert_eq!(
            row_amount(Some(price), None, &currency),
            format::price(gamepalate_app::cost(&price), &currency)
        );
    }

    #[test]
    fn a_row_name_drops_the_marks() {
        assert_eq!(
            plain_name("The Elder Scrolls III: Morrowind® Game of the Year Edition™"),
            "The Elder Scrolls III: Morrowind Game of the Year Edition"
        );
    }

    const ROW: f32 = 32.0;

    fn even(count: usize, row: f32) -> Vec<f32> {
        (0..=count).map(|line| line as f32 * row).collect()
    }

    fn ids(numbers: &[u32]) -> Vec<AppId> {
        numbers.iter().copied().map(AppId).collect()
    }

    #[test]
    fn scrolls_only_to_bring_the_row_into_view() {
        assert_eq!(scroll_target(&even(20, ROW), 2, 2, 0.0, 320.0), None);
        assert_eq!(
            scroll_target(&even(20, ROW), 2, 2, 100.0, 320.0),
            Some(64.0)
        );
        assert_eq!(
            scroll_target(&even(20, ROW), 12, 12, 0.0, 320.0),
            Some(96.0)
        );
        // With the title above it, the line needs one row more
        assert_eq!(
            scroll_target(&even(20, ROW), 3, 4, 100.0, 320.0),
            Some(96.0)
        );
    }

    #[test]
    fn taller_rows_scroll_by_their_own_height() {
        assert_eq!(scroll_target(&even(20, 47.0), 2, 2, 0.0, 470.0), None);
        assert_eq!(
            scroll_target(&even(20, 47.0), 12, 12, 0.0, 470.0),
            Some(141.0)
        );
        assert_eq!(shown(&even(100, 47.0), 0.0, 470.0), 0..20);
    }

    #[test]
    fn builds_only_the_rows_near_the_window() {
        // 320 px is ten rows: a screen of ten more above and below.
        assert_eq!(shown(&even(689, ROW), 0.0, 320.0), 0..20);
        assert_eq!(shown(&even(689, ROW), 3_200.0, 320.0), 90..120);
        assert_eq!(shown(&even(689, ROW), 3_216.0, 320.0), 90..121);
        assert_eq!(shown(&even(689, ROW), 689.0 * ROW - 320.0, 320.0), 669..689);
        assert_eq!(shown(&even(4, ROW), 0.0, 320.0), 0..4);
        assert_eq!(shown(&even(0, ROW), 0.0, 320.0), 0..0);
    }

    #[test]
    fn a_list_sent_to_the_top_builds_the_top_rows_at_once() {
        let (offset, height) = scrolled_to(Some((3_216.0, 320.0)), 0.0);
        assert_eq!((offset, height), (0.0, 320.0));
        assert_eq!(shown(&even(689, ROW), offset, height).start, 0);
        assert_eq!(scrolled_to(None, 64.0), (64.0, FIRST_HEIGHT));
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Titled {
        Title,
        Game(u32),
    }

    impl Line for Titled {
        fn game(self) -> Option<AppId> {
            match self {
                Titled::Title => None,
                Titled::Game(id) => Some(AppId(id)),
            }
        }

        fn is_title(self) -> bool {
            self == Titled::Title
        }
    }

    #[test]
    fn titles_are_lower_than_the_games() {
        let lines = [
            Titled::Title,
            Titled::Game(1),
            Titled::Title,
            Titled::Game(2),
        ];
        let tops = tops(&lines, ROW, 20.0);

        assert_eq!(tops, [0.0, 20.0, 52.0, 72.0, 104.0]);
        assert_eq!(line_at(&tops, 60.0), 2);
        // A window of 60 px over the second game brings its title into view too
        assert_eq!(scroll_target(&tops, 2, 3, 0.0, 60.0), Some(44.0));
        assert_eq!(shown(&tops, 100.0, 30.0), 2..4);
    }

    #[test]
    fn the_selection_stays_on_its_game_when_the_rows_change() {
        assert_eq!(kept_selection(&ids(&[1, 4]), Some(AppId(4)), 2), 1);
    }

    #[test]
    fn a_selected_game_that_left_the_list_gives_its_place_to_the_next() {
        assert_eq!(kept_selection(&ids(&[2, 4]), Some(AppId(1)), 1), 1);
        assert_eq!(kept_selection(&ids(&[2, 1]), Some(AppId(4)), 2), 1);
        assert_eq!(kept_selection(&[], Some(AppId(4)), 2), 0);
        assert_eq!(kept_selection(&ids(&[2, 1]), None, 0), 0);
    }

    #[test]
    fn the_arrows_stop_at_the_ends_of_a_list_of_games() {
        let games = ids(&[3, 1, 2]);

        assert_eq!(first_game(&games), 0);
        assert_eq!(next_game(&games, 1), 2);
        assert_eq!(next_game(&games, 2), 2);
        assert_eq!(previous_game(&games, 0), 0);
        assert_eq!(line_top(&games, 1), 1);
    }

    #[test]
    fn the_list_restarts_from_the_first_game_and_opens_on_one() {
        let mut list = GameList::new(Id::new("test-list"), ROW);
        let _: Task<()> = list.restart(ids(&[3, 1, 2]));
        assert_eq!(list.current(), Some(AppId(3)));

        let _: Task<()> = list.next();
        let _: Task<()> = list.refresh(ids(&[5, 1, 2]));
        assert_eq!(list.current(), Some(AppId(1)));

        let _: Task<()> = list.open_on(ids(&[7, 8, 9]), AppId(9));
        assert_eq!(list.selected(), 2);
        assert_eq!(list.viewport, Some((64.0, FIRST_HEIGHT)));
    }

    #[test]
    fn the_arrows_move_in_the_list_and_the_letters_reach_the_showcase() {
        assert!(matches!(
            page_key(&Key::Named(Named::ArrowUp)),
            Some(PageKey::Step(Step::Previous))
        ));
        assert!(matches!(
            page_key(&Key::Named(Named::ArrowDown)),
            Some(PageKey::Step(Step::Next))
        ));
        assert!(matches!(
            page_key(&Key::Character("D".into())),
            Some(PageKey::Showcase(showcase::Message::ToggleAbout))
        ));
        assert!(matches!(
            page_key(&Key::Named(Named::Escape)),
            Some(PageKey::Showcase(showcase::Message::Close))
        ));
        for key in ["l", "L"] {
            assert!(matches!(
                page_key(&Key::Character(key.into())),
                Some(PageKey::MoreLike)
            ));
        }
        assert!(page_key(&Key::Character("1".into())).is_none());
        assert!(page_key(&Key::Character("s".into())).is_none());
    }

    #[test]
    fn the_arrows_scroll_an_open_popup() {
        assert!(matches!(
            popup_scroll(Step::Previous),
            showcase::Message::ScrollUp
        ));
        assert!(matches!(
            popup_scroll(Step::Next),
            showcase::Message::ScrollDown
        ));
    }
}
