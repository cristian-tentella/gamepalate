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
    lines: Vec<L>,
    selected: usize,
    viewport: Option<(f32, f32)>,
}

impl<L: Line> GameList<L> {
    pub fn new(id: Id, row_height: f32) -> GameList<L> {
        GameList {
            id,
            row_height,
            lines: Vec::new(),
            selected: 0,
            viewport: None,
        }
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
        shown(offset, height, self.lines.len(), self.row_height)
    }

    pub fn has_games(&self) -> bool {
        self.lines.iter().any(|line| line.game().is_some())
    }

    /// New lines, with the selection where it was.
    pub fn set_lines(&mut self, lines: Vec<L>) {
        self.lines = lines;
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
        self.lines = lines;
        self.selected = kept_selection(&self.lines, selected, self.selected);

        self.reveal()
    }

    /// New lines, from the first game at the top.
    pub fn restart<M: Send + 'static>(&mut self, lines: Vec<L>) -> Task<M> {
        self.lines = lines;
        self.selected = first_game(&self.lines);

        self.scroll_to(0.0)
    }

    /// New lines, with `id` selected at the top of a list not shown yet.
    pub fn open_on<M: Send + 'static>(&mut self, lines: Vec<L>, id: AppId) -> Task<M> {
        self.lines = lines;
        self.selected = self
            .lines
            .iter()
            .position(|line| line.game() == Some(id))
            .unwrap_or_else(|| first_game(&self.lines));
        let top = line_top(&self.lines, self.selected) as f32 * self.row_height;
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
        let count = self.lines.len();
        let range = shown(offset, height, count, self.row_height);
        let above = range.start as f32 * self.row_height;
        let below = (count - range.end) as f32 * self.row_height;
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
        match scroll_target(top, self.selected, offset, height, self.row_height) {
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
    /// The lines under the name.
    pub under_name: Option<Element<'a, M>>,
    pub reviews: Option<&'a Reviews>,
    pub price: Option<&'a Price>,
    pub currency: &'a Currency,
    /// How often a bet comes, for the label on the header image of a bet.
    pub bet_every: Option<usize>,
}

/// The page of the selected game in `size`: name, reviews and price, the gallery with the
/// description under it, the facts and the links.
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

/// The price of a row, with the discount under it.
pub fn row_price<'a, M: 'a>(price: Option<Price>, currency: &Currency) -> Element<'a, M> {
    let note = |line: String| text(line).size(font::NOTE_SIZE).wrapping(Wrapping::None);
    let discount = price.and_then(|price| price.discount).map(|discount| {
        container(note(format::discount(discount.percent)).font(font::SEMIBOLD))
            .padding([1, 6])
            .style(style::discount_badge)
    });
    column![note(price_amount(price, currency))]
        .push(discount)
        .spacing(3)
        .align_x(Right)
        .into()
}

fn price_amount(price: Option<Price>, currency: &Currency) -> String {
    price.map_or_else(|| "—".to_string(), |price| format::price(&price, currency))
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
    let price = match game.price {
        Some(price) => game::price_row(price, game.currency, game::PRICE_GAP),
        None => text("Not on sale on Steam")
            .size(font::INFO_SIZE)
            .style(style::muted)
            .into(),
    };
    let id = game.id;
    let bet = game.bet_every;

    game::body(
        game::Body {
            heading: column![game::detail_title(game.name)]
                .push(game.under_name)
                .spacing(4)
                .into(),
            figures: row![]
                .push(game.reviews.map(|reviews| {
                    game::reviews(reviews, on_showcase(showcase::Message::ToggleReviews))
                }))
                .push(price)
                .spacing(28)
                .into(),
            cover: Box::new(move |width, height| {
                game::with_bet(showcase.header(id, width, height).map(on_showcase), bet)
            }),
            gallery: Box::new(move |width, height| {
                showcase.gallery(id, width, height, scale).map(on_showcase)
            }),
            strip: Box::new(move |width| {
                let links = game::link_buttons(font::NOTE_SIZE, |link| Some(on_link(link)));
                match showcase.strip(id, game::short_keys(width, true)) {
                    Some(strip) => game::strip(
                        width,
                        [
                            strip.sheets.map(on_showcase),
                            strip.features.map(on_showcase),
                        ],
                        strip.chips.map(|chips| chips.map(on_showcase)),
                        Some(links.into()),
                    ),
                    None => links.into(),
                }
            }),
            below: showcase
                .description(id)
                .into_iter()
                .map(|part| part.map(on_showcase))
                .collect(),
            facts: showcase
                .facts(id, &showcase.specific_tags())
                .map(|part| part.map(on_showcase)),
        },
        size,
        showcase::max_screenshot_width(scale),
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
}

/// ↑ ↓ in the list; Esc, ← →, P, M, D, T, R, K and J on the showcase.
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
            "k" => showcase(showcase::Message::ScrollUp),
            "j" => showcase(showcase::Message::ScrollDown),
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

/// The lines from the first in sight to the last, both cut at `count`.
fn visible(offset: f32, height: f32, count: usize, row_height: f32) -> Range<usize> {
    let start = (offset.max(0.0) / row_height).floor() as usize;
    let end = ((offset.max(0.0) + height.max(0.0)) / row_height).ceil() as usize;

    start.min(count)..end.min(count)
}

/// The lines a view builds: those in sight, and a screen more above and below.
fn shown(offset: f32, height: f32, count: usize, row_height: f32) -> Range<usize> {
    let visible = visible(offset, height, count, row_height);
    let screen = (height.max(0.0) / row_height).ceil() as usize;

    visible.start.saturating_sub(screen)..(visible.end + screen).min(count)
}

fn scrolled_to(viewport: Option<(f32, f32)>, offset: f32) -> (f32, f32) {
    (offset, viewport.map_or(FIRST_HEIGHT, |(_, height)| height))
}

/// Where to scroll so the lines from `first` to `index` are in sight, if they are not.
fn scroll_target(
    first: usize,
    index: usize,
    offset: f32,
    height: f32,
    row_height: f32,
) -> Option<f32> {
    let top = first as f32 * row_height;
    let bottom = (index + 1) as f32 * row_height;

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
    use iced::keyboard::Key;

    use super::*;

    #[test]
    fn a_game_without_a_price_shows_a_dash() {
        let currency = Currency::italian();
        let price = Price {
            original_cents: 2999,
            discount: None,
        };

        assert_eq!(price_amount(None, &currency), "—");
        assert_eq!(
            price_amount(Some(price), &currency),
            format::price(&price, &currency)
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

    fn ids(numbers: &[u32]) -> Vec<AppId> {
        numbers.iter().copied().map(AppId).collect()
    }

    #[test]
    fn scrolls_only_to_bring_the_row_into_view() {
        assert_eq!(scroll_target(2, 2, 0.0, 320.0, ROW), None);
        assert_eq!(scroll_target(2, 2, 100.0, 320.0, ROW), Some(64.0));
        assert_eq!(scroll_target(12, 12, 0.0, 320.0, ROW), Some(96.0));
        // With the title above it, the line needs one row more
        assert_eq!(scroll_target(3, 4, 100.0, 320.0, ROW), Some(96.0));
    }

    #[test]
    fn taller_rows_scroll_by_their_own_height() {
        assert_eq!(scroll_target(2, 2, 0.0, 470.0, 47.0), None);
        assert_eq!(scroll_target(12, 12, 0.0, 470.0, 47.0), Some(141.0));
        assert_eq!(shown(0.0, 470.0, 100, 47.0), 0..20);
    }

    #[test]
    fn builds_only_the_rows_near_the_window() {
        // 320 px is ten rows: a screen of ten more above and below.
        assert_eq!(shown(0.0, 320.0, 689, ROW), 0..20);
        assert_eq!(shown(3_200.0, 320.0, 689, ROW), 90..120);
        assert_eq!(shown(3_216.0, 320.0, 689, ROW), 90..121);
        assert_eq!(shown(689.0 * ROW - 320.0, 320.0, 689, ROW), 669..689);
        assert_eq!(shown(0.0, 320.0, 4, ROW), 0..4);
        assert_eq!(shown(0.0, 320.0, 0, ROW), 0..0);
    }

    #[test]
    fn a_list_sent_to_the_top_builds_the_top_rows_at_once() {
        let (offset, height) = scrolled_to(Some((3_216.0, 320.0)), 0.0);
        assert_eq!((offset, height), (0.0, 320.0));
        assert_eq!(shown(offset, height, 689, ROW).start, 0);
        assert_eq!(scrolled_to(None, 64.0), (64.0, FIRST_HEIGHT));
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
