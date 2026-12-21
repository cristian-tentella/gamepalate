use std::{fmt, ops::Range, sync::Arc};

use gamepalate_app::{
    AppId, Gamepalate, MoreLike, MoreLikeMode, MoreLikeOptions, MoreLikeOrder, MoreLikeRow,
    NamedTag, TagId,
};
use iced::{
    Center, ContentFit, Element, Fill, Right, Size, Subscription, Task,
    keyboard::{self, Key, key::Named},
    padding,
    widget::{
        Id, button, column, container, image, mouse_area, opaque, operation, pick_list, row, rule,
        scrollable,
        scrollable::{AbsoluteOffset, Viewport},
        space, stack, text,
        text::Wrapping,
    },
};

use super::{
    game_page::sheet_size,
    search::{games_count, standing_text},
};
use crate::{
    font, format,
    screen::{
        library::handle,
        showcase::images::{Images, Picture},
    },
    style::{self, Chip, Segment},
};

const LIST: Id = Id::new("more-like-list");
const COVER_WIDTH: f32 = 184.0;
const COVER_HEIGHT: f32 = COVER_WIDTH * 87.0 / 231.0;
const COVER_RADIUS: f32 = 6.0;
/// Every row is as tall, with its line under it: the offset of a row is its place times this.
const ROW_HEIGHT: f32 = 86.0;
/// The height of the list until it tells its own.
const FIRST_HEIGHT: f32 = 1_500.0;
/// A list has at most 50 covers, and its game one more: none is loaded twice.
const COVERS_KEPT: usize = 100;
const HEAD_HEIGHT: f32 = 52.0;
const TITLE_SIZE: f32 = 18.0;
const NAME_SIZE: f32 = 16.0;
const FIGURE_SIZE: f32 = 15.0;
const PRICE_WIDTH: f32 = 120.0;
const PICK_TAGS: &str = "Pick what you want to keep";
const SAME_PEOPLE: &str = "Played by the same people";
const NO_GAMES: &str = "No games match";
const ORDERS: [Order; 4] = [
    Order(MoreLikeOrder::MostSimilar),
    Order(MoreLikeOrder::BestReviewed),
    Order(MoreLikeOrder::LowestPrice),
    Order(MoreLikeOrder::BiggestDiscount),
];

/// An order with the name the pick list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order(MoreLikeOrder);

impl fmt::Display for Order {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            MoreLikeOrder::MostSimilar => "Most similar",
            MoreLikeOrder::BestReviewed => "Best reviewed",
            MoreLikeOrder::LowestPrice => "Lowest price",
            MoreLikeOrder::BiggestDiscount => "Biggest discount",
        })
    }
}

/// The games most like one game, on a sheet over the page of that game. Nothing of it is saved.
pub struct MoreLikePanel {
    gamepalate: Arc<Gamepalate>,
    id: AppId,
    options: MoreLikeOptions,
    order: MoreLikeOrder,
    list: MoreLike,
    /// The places in `list.rows` in the order of `order`: what is drawn, top to bottom.
    places: Vec<usize>,
    /// A place in `places`.
    selected: Option<usize>,
    offset: f32,
    height: Option<f32>,
    covers: Images<image::Allocation, AppId>,
    /// The page under the sheet, blurred.
    backdrop: Option<image::Handle>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Mode(MoreLikeMode),
    OnSale(bool),
    Tag(TagId),
    Sort(Order),
    Down,
    Up,
    PageDown,
    PageUp,
    First,
    Last,
    Submit,
    Pick(AppId),
    Back,
    Scrolled(Viewport),
    CoverLoaded(AppId, Option<image::Handle>),
    CoverAllocated(AppId, Option<image::Allocation>),
}

pub enum Action {
    Run(Task<Message>),
    /// A game of the list to open.
    Open(AppId),
    Close,
}

impl MoreLikePanel {
    /// `None` for a game out of the catalog, which has no list.
    pub fn new(
        gamepalate: &Arc<Gamepalate>,
        id: AppId,
        backdrop: Option<image::Handle>,
    ) -> Option<(MoreLikePanel, Task<Message>)> {
        let options = MoreLikeOptions::default();
        let list = gamepalate.more_like(id, &options)?;
        let order = MoreLikeOrder::default();
        let mut panel = MoreLikePanel {
            gamepalate: Arc::clone(gamepalate),
            id,
            places: list.order(order),
            options,
            order,
            list,
            selected: None,
            offset: 0.0,
            height: None,
            covers: Images::with_capacity(COVERS_KEPT),
            backdrop,
        };
        let task = panel.load_covers();

        Some((panel, task))
    }

    /// The blurred picture of the page under the sheet, if the window is still the same size.
    pub fn backdrop(&self) -> Option<image::Handle> {
        self.backdrop.clone()
    }

    pub fn resized(&mut self) {
        self.backdrop = None;
    }

    /// Another facade: the list is made again, with the same game selected if it is still there.
    /// `None` when the game of the list is out of the catalog.
    pub fn use_gamepalate(&mut self, gamepalate: &Arc<Gamepalate>) -> Option<Task<Message>> {
        self.gamepalate = Arc::clone(gamepalate);
        let selected = self.selected.map(|place| self.row_at(place).game.id);
        self.list = gamepalate.more_like(self.id, &self.options)?;
        self.places = self.list.order(self.order);
        self.selected = selected.and_then(|id| {
            self.places
                .iter()
                .position(|&at| self.list.rows[at].game.id == id)
        });

        Some(Task::batch([self.follow(), self.load_covers()]))
    }

    pub fn update(&mut self, message: Message) -> Action {
        let task = match message {
            Message::Mode(mode) if mode != self.options.mode => {
                self.options.mode = mode;
                self.filter()
            }
            Message::Mode(_) => Task::none(),
            Message::OnSale(on) => {
                self.options.only_discounted = on;
                self.filter()
            }
            Message::Tag(tag) => {
                match self.options.tags.iter().position(|&lit| lit == tag) {
                    Some(at) => {
                        self.options.tags.remove(at);
                    }
                    None => self.options.tags.push(tag),
                }
                self.filter()
            }
            Message::Sort(Order(order)) if order != self.order => {
                self.order = order;
                self.places = self.list.order(order);
                self.top_again()
            }
            Message::Sort(_) => Task::none(),
            Message::Down => {
                let last = self.places.len().saturating_sub(1);
                self.select(self.selected.map_or(0, |place| (place + 1).min(last)))
            }
            Message::Up => match self.selected {
                Some(place) => self.select(place.saturating_sub(1)),
                None => Task::none(),
            },
            Message::PageDown => {
                let last = self.places.len().saturating_sub(1);
                let page = page_rows(self.height());
                self.select((self.selected.unwrap_or(0) + page).min(last))
            }
            Message::PageUp => {
                let page = page_rows(self.height());
                self.select(self.selected.unwrap_or(0).saturating_sub(page))
            }
            Message::First => self.select(0),
            Message::Last => self.select(self.places.len().saturating_sub(1)),
            Message::Submit => {
                let place = self.selected.unwrap_or(0);
                match self.places.get(place) {
                    Some(&at) => return Action::Open(self.list.rows[at].game.id),
                    None => Task::none(),
                }
            }
            Message::Pick(id) => {
                self.selected = self
                    .places
                    .iter()
                    .position(|&at| self.list.rows[at].game.id == id);
                return Action::Open(id);
            }
            Message::Back => return Action::Close,
            Message::Scrolled(viewport) => {
                self.offset = viewport.absolute_offset().y;
                self.height = Some(viewport.bounds().height);
                self.load_covers()
            }
            Message::CoverLoaded(id, None) => {
                self.covers.loaded(id, None);
                self.load_covers()
            }
            Message::CoverLoaded(id, Some(handle)) => image::allocate(handle)
                .map(move |allocation| Message::CoverAllocated(id, allocation.ok())),
            Message::CoverAllocated(id, allocation) => {
                self.covers.loaded(id, allocation);
                self.load_covers()
            }
        };

        Action::Run(task)
    }

    /// The list made again after a filter, from the top.
    fn filter(&mut self) -> Task<Message> {
        if let Some(list) = self.gamepalate.more_like(self.id, &self.options) {
            self.list = list;
        }
        self.places = self.list.order(self.order);
        self.top_again()
    }

    fn top_again(&mut self) -> Task<Message> {
        self.selected = None;
        self.offset = 0.0;
        Task::batch([self.follow(), self.load_covers()])
    }

    fn row_at(&self, place: usize) -> &MoreLikeRow {
        &self.list.rows[self.places[place]]
    }

    fn select(&mut self, place: usize) -> Task<Message> {
        if self.places.is_empty() {
            return Task::none();
        }
        self.selected = Some(place);
        match reveal(place, self.offset, self.height()) {
            Some(offset) => {
                self.offset = offset;
                Task::batch([self.follow(), self.load_covers()])
            }
            None => Task::none(),
        }
    }

    /// The list scrolled to `offset`.
    fn follow(&self) -> Task<Message> {
        operation::scroll_to(
            LIST,
            AbsoluteOffset {
                x: None,
                y: Some(self.offset),
            },
        )
    }

    fn height(&self) -> f32 {
        self.height.unwrap_or(FIRST_HEIGHT)
    }

    /// The cover of the game of the list, then those from the first row in sight down, then the
    /// ones above, nearest first.
    fn wanted(&self) -> Vec<AppId> {
        let first = in_sight(self.offset, self.height(), self.places.len()).start;
        let id = |place: usize| self.row_at(place).game.id;

        [self.id]
            .into_iter()
            .chain((first..self.places.len()).map(id))
            .chain((0..first).rev().map(id))
            .collect()
    }

    fn load_covers(&mut self) -> Task<Message> {
        let wanted = self.wanted();
        self.covers.keep_only(&wanted);
        let started = self.covers.want(wanted);

        Task::batch(started.into_iter().map(|id| {
            let gamepalate = Arc::clone(&self.gamepalate);
            Task::perform(
                async move { gamepalate.small_capsule(id).await.ok().map(handle) },
                move |handle| Message::CoverLoaded(id, handle),
            )
        }))
    }

    pub fn subscription(&self, keys: bool) -> Subscription<Message> {
        if keys {
            keyboard::listen().filter_map(key_message)
        } else {
            Subscription::none()
        }
    }

    /// The sheet over the blurred page. `area` is the size below the top bar.
    pub fn view(&self, area: Size) -> Element<'_, Message> {
        let size = sheet_size(area);
        let list: Element<'_, Message> = if self.places.is_empty() {
            container(text(NO_GAMES).size(font::NOTE_SIZE).style(style::muted))
                .padding([12, 16])
                .height(Fill)
                .into()
        } else {
            scrollable(column((0..self.places.len()).map(|place| self.row(place))))
                .id(LIST)
                .on_scroll(Message::Scrolled)
                .spacing(0)
                .width(Fill)
                .height(Fill)
                .into()
        };
        let sheet = container(column![
            self.head(),
            style::separator(),
            self.source(),
            style::separator(),
            self.toolbar(),
            style::separator(),
            list,
        ])
        .width(size.width)
        .height(size.height)
        .padding(1)
        .style(style::popup);

        let backdrop = self.backdrop.as_ref().map(|handle| {
            image(handle.clone())
                .width(Fill)
                .height(Fill)
                .content_fit(ContentFit::Fill)
        });
        let veil = opaque(
            mouse_area(
                container(space())
                    .width(Fill)
                    .height(Fill)
                    .style(style::frosted_veil),
            )
            .on_press(Message::Back),
        );

        stack![]
            .push(backdrop)
            .push(veil)
            .push(container(opaque(sheet)).center(Fill))
            .into()
    }

    /// What the list is about, and the way back to the page of its game.
    fn head(&self) -> Element<'_, Message> {
        let title = container(
            row![
                text("More like")
                    .size(TITLE_SIZE)
                    .wrapping(Wrapping::None)
                    .style(style::muted),
                text(&*self.list.name)
                    .size(TITLE_SIZE)
                    .font(font::SEMIBOLD)
                    .wrapping(Wrapping::None),
            ]
            .spacing(5),
        )
        .width(Fill)
        .clip(true);
        let back = button(
            row![
                container(text("Esc").size(font::NOTE_SIZE - 1.0))
                    .padding([1, 6])
                    .style(style::muted_keycap),
                container(
                    text(format!("Back to {}", self.list.name))
                        .size(font::NOTE_SIZE)
                        .wrapping(Wrapping::None)
                )
                .max_width(280.0)
                .clip(true),
            ]
            .spacing(8)
            .align_y(Center),
        )
        .padding([4, 8])
        .style(style::text_button)
        .on_press(Message::Back);

        row![title, back]
            .spacing(12)
            .padding(padding::left(16).right(12))
            .height(HEAD_HEIGHT)
            .align_y(Center)
            .into()
    }

    /// The game of the list: its cover and its tags, to light.
    fn source(&self) -> Element<'_, Message> {
        let tags = (!self.list.tags.is_empty()).then(|| {
            column![
                text(PICK_TAGS).size(font::NOTE_SIZE).style(style::muted),
                row(self.list.tags.iter().map(|tag| self.chip(tag)))
                    .spacing(6)
                    .wrap()
                    .vertical_spacing(6),
            ]
            .spacing(6)
        });

        container(
            row![self.cover(self.id)]
                .push(tags)
                .spacing(16)
                .align_y(Center),
        )
        .padding([12, 16])
        .width(Fill)
        .style(style::weak_band)
        .into()
    }

    fn chip<'a>(&self, tag: &'a NamedTag) -> Element<'a, Message> {
        let state = if self.options.tags.contains(&tag.id) {
            Chip::Only
        } else {
            Chip::Off
        };

        button(text(&tag.name).size(font::NOTE_SIZE))
            .padding([2, 9])
            .style(style::filter_chip(state))
            .on_press(Message::Tag(tag.id))
            .into()
    }

    /// How many games, the two modes, On sale and the order.
    fn toolbar(&self) -> Element<'_, Message> {
        let mode = |label: &'static str, mode: MoreLikeMode, place: Segment| {
            button(text(label).size(font::NOTE_SIZE).wrapping(Wrapping::None))
                .padding([3, 10])
                .style(style::segment(self.options.mode == mode, place))
                .on_press(Message::Mode(mode))
        };
        let modes = container(
            row![
                mode("Every game", MoreLikeMode::EveryGame, Segment::First),
                container(rule::vertical(1).style(style::vote_seam)).height(24),
                mode("New to you", MoreLikeMode::NewToYou, Segment::Last),
            ]
            .align_y(Center),
        )
        .padding(1)
        .style(style::vote_group);
        let on = self.options.only_discounted;
        let (state, glyph) = if on {
            (Chip::Only, font::CHECK)
        } else {
            (Chip::Off, font::DASH)
        };
        let sale = button(
            row![
                text(glyph).font(font::ICONS).size(font::icon(11.0)),
                text("On sale").size(font::NOTE_SIZE),
            ]
            .spacing(3)
            .align_y(Center),
        )
        .padding([2, 8])
        .style(style::filter_chip(state))
        .on_press(Message::OnSale(!on));
        let order = pick_list(ORDERS, Some(Order(self.order)), Message::Sort)
            .text_size(font::NOTE_SIZE)
            .padding([4, 8])
            .style(style::dropdown)
            .menu_style(style::menu);

        row![
            text(games_count(self.places.len()))
                .size(font::NOTE_SIZE)
                .style(style::muted),
            modes,
            sale,
            space().width(Fill),
            row![
                text("Order").size(font::NOTE_SIZE).style(style::muted),
                order,
            ]
            .spacing(6)
            .align_y(Center),
        ]
        .spacing(12)
        .padding([8, 16])
        .align_y(Center)
        .into()
    }

    fn cover<'a>(&'a self, id: AppId) -> Element<'a, Message> {
        match self.covers.get(&id) {
            Some(Picture::Ready(allocation)) => image(allocation.handle().clone())
                .width(COVER_WIDTH)
                .height(COVER_HEIGHT)
                .content_fit(ContentFit::Cover)
                .border_radius(COVER_RADIUS)
                .into(),
            Some(Picture::Loading | Picture::Failed) | None => container(space())
                .width(COVER_WIDTH)
                .height(COVER_HEIGHT)
                .style(style::picture)
                .into(),
        }
    }

    fn row(&self, place: usize) -> Element<'_, Message> {
        let row = self.row_at(place);
        let game = &row.game;
        let line = |line: String| text(line).size(font::NOTE_SIZE).wrapping(Wrapping::None);
        let standing = standing_line(row).map(|standing| {
            row![]
                .push(game.saved.then(|| {
                    text(font::BOOKMARK)
                        .font(font::ICONS)
                        .size(font::icon(font::NOTE_SIZE))
                        .style(style::muted)
                }))
                .push(line(standing).style(style::muted))
                .spacing(4)
                .align_y(Center)
        });
        let words = container(
            column![
                text(&*game.name)
                    .size(NAME_SIZE)
                    .font(font::SEMIBOLD)
                    .wrapping(Wrapping::None),
                line(shared_line(&row.shared)),
            ]
            .push(standing)
            .spacing(2),
        )
        .width(Fill)
        .clip(true);
        let discount = game.price.discount.map(|discount| {
            text(format::discount(discount.percent))
                .size(font::NOTE_SIZE)
                .style(style::accent)
        });
        let share = game
            .reviews
            .positive_percent()
            .map(|_| format!("{} positive", format::reviews(&game.reviews).0));
        let price = format::price(
            gamepalate_app::cost(&game.price),
            self.gamepalate.currency(),
        );
        let figures = column![text(price).size(FIGURE_SIZE)]
            .push(discount)
            .push(share.map(|share| line(share).style(style::muted)))
            .width(PRICE_WIDTH)
            .align_x(Right);
        let button = button(
            row![self.cover(game.id), words, figures]
                .spacing(16)
                .height(Fill)
                .align_y(Center),
        )
        .padding([0, 16])
        .width(Fill)
        .height(ROW_HEIGHT - 1.0)
        .style(style::list_row(self.selected == Some(place)))
        .on_press(Message::Pick(game.id));

        column![button, style::separator()].into()
    }
}

/// The tags the row's game shares with the list's one; with none, why it is there.
fn shared_line(shared: &[NamedTag]) -> String {
    if shared.is_empty() {
        return SAME_PEOPLE.to_string();
    }
    shared
        .iter()
        .map(|tag| tag.name.as_str())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Where the game stands, and whether it is wished; nothing for a game that is neither.
fn standing_line(row: &MoreLikeRow) -> Option<String> {
    let standing = row.game.standing.map(standing_text);
    let wished = row.wished.then(|| "Wishlist".to_string());
    let parts: Vec<String> = standing.into_iter().chain(wished).collect();

    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The rows from the first in sight to the last.
fn in_sight(offset: f32, height: f32, count: usize) -> Range<usize> {
    let start = (offset.max(0.0) / ROW_HEIGHT).floor() as usize;
    let end = ((offset.max(0.0) + height.max(0.0)) / ROW_HEIGHT).ceil() as usize;

    start.min(count)..end.min(count)
}

/// The rows a screen moves: those that fit in the window whole, and at least one.
fn page_rows(height: f32) -> usize {
    ((height.max(0.0) / ROW_HEIGHT).floor() as usize).max(1)
}

/// The offset that brings row `place` into sight, if it is not.
fn reveal(place: usize, offset: f32, height: f32) -> Option<f32> {
    let top = ROW_HEIGHT * place as f32;
    let bottom = top + ROW_HEIGHT;

    if top < offset {
        Some(top)
    } else if bottom > offset + height {
        Some(bottom - height)
    } else {
        None
    }
}

fn key_message(event: keyboard::Event) -> Option<Message> {
    let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
        return None;
    };

    match key.as_ref() {
        Key::Named(Named::ArrowDown) => Some(Message::Down),
        Key::Named(Named::ArrowUp) => Some(Message::Up),
        Key::Named(Named::PageDown) => Some(Message::PageDown),
        Key::Named(Named::PageUp) => Some(Message::PageUp),
        Key::Named(Named::Home) if modifiers.command() => Some(Message::First),
        Key::Named(Named::End) if modifiers.command() => Some(Message::Last),
        Key::Named(Named::Enter) => Some(Message::Submit),
        Key::Named(Named::Escape) => Some(Message::Back),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, HashMap},
        fs,
    };

    use gamepalate_app::{Currency, Discount, GameStanding, Price, Region, Reviews, Timestamp};
    use gamepalate_core::{
        catalog::{Catalog, Freshness, TagName},
        game::{Game, GameTag},
    };
    use gamepalate_store::catalog::write_catalog;
    use iced::keyboard::{Location, Modifiers, key};

    use super::*;

    const SEED: AppId = AppId(1);

    fn game(id: u32, tags: &[u32], price: u32, percent: u8, positive: u32) -> Game {
        Game {
            id: AppId(id),
            name: format!("Game {id}"),
            price: Price {
                original_cents: price,
                discount: (percent > 0).then_some(Discount {
                    percent,
                    final_cents: price * u32::from(100 - percent) / 100,
                    end: None,
                }),
            },
            reviews: Reviews {
                total: 1000,
                positive,
            },
            is_early_access: false,
            tags: tags
                .iter()
                .map(|&id| GameTag {
                    id: TagId(id),
                    weight: 1.0,
                })
                .collect(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        }
    }

    /// Game 2 is in the Library and game 4 in the wishlist; game 3 is on sale.
    fn open(games: Vec<Game>) -> (tempfile::TempDir, Arc<Gamepalate>) {
        let dir = tempfile::tempdir().unwrap();
        let tag = |name: &str| TagName {
            english: name.to_string(),
            italian: name.to_string(),
        };
        let catalog = Catalog::new(
            games,
            BTreeMap::from([(TagId(1), tag("Roguelike")), (TagId(2), tag("Mythology"))]),
            BTreeMap::from([(TagId(1), 1.0), (TagId(2), 1.0)]),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        );
        write_catalog(
            &dir.path().join("catalog.sqlite"),
            &catalog,
            &HashMap::new(),
        )
        .unwrap();
        fs::write(
            dir.path().join("config.toml"),
            "steam_id = \"76561198000000000\"\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("signals.json"),
            r#"{"readAt":0,"library":[{"appid":2,"totalHours":3.0}],"recent":[],"wishlist":[4],"followed":[]}"#,
        )
        .unwrap();
        let gamepalate = Arc::new(Gamepalate::open(Some(dir.path().to_path_buf())).unwrap());

        (dir, gamepalate)
    }

    fn games() -> Vec<Game> {
        vec![
            game(1, &[1, 2], 2000, 0, 900),
            game(2, &[1, 2], 3000, 0, 800),
            game(3, &[1], 1000, 50, 950),
            game(4, &[2], 400, 0, 700),
        ]
    }

    fn panel(games: Vec<Game>) -> (tempfile::TempDir, MoreLikePanel) {
        let (dir, gamepalate) = open(games);
        let (panel, _task) = MoreLikePanel::new(&gamepalate, SEED, None).unwrap();
        (dir, panel)
    }

    fn drawn(panel: &MoreLikePanel) -> Vec<u32> {
        (0..panel.places.len())
            .map(|place| panel.row_at(place).game.id.0)
            .collect()
    }

    fn send(panel: &mut MoreLikePanel, message: Message) -> Option<AppId> {
        match panel.update(message) {
            Action::Open(id) => Some(id),
            Action::Run(_) | Action::Close => None,
        }
    }

    fn pressed(key: Key, modifiers: Modifiers) -> keyboard::Event {
        keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }
    }

    #[test]
    fn the_keys_are_those_of_browse_with_enter_and_esc() {
        let heard = |named, modifiers| key_message(pressed(Key::Named(named), modifiers));
        let none = Modifiers::empty();

        assert!(matches!(heard(Named::ArrowDown, none), Some(Message::Down)));
        assert!(matches!(heard(Named::ArrowUp, none), Some(Message::Up)));
        assert!(matches!(
            heard(Named::PageDown, none),
            Some(Message::PageDown)
        ));
        assert!(matches!(heard(Named::PageUp, none), Some(Message::PageUp)));
        assert!(matches!(
            heard(Named::Home, Modifiers::CTRL),
            Some(Message::First)
        ));
        assert!(matches!(
            heard(Named::End, Modifiers::CTRL),
            Some(Message::Last)
        ));
        assert!(matches!(heard(Named::Enter, none), Some(Message::Submit)));
        assert!(matches!(heard(Named::Escape, none), Some(Message::Back)));
        assert!(heard(Named::Home, none).is_none());
        assert!(heard(Named::Space, none).is_none());
        for letter in ["1", "2", "3", "4", "s", "l", "p"] {
            assert!(key_message(pressed(Key::Character(letter.into()), none)).is_none());
        }
    }

    #[test]
    fn the_arrows_and_the_pages_move_the_selection_and_the_list_follows_it() {
        let (_dir, mut panel) = panel((1..=21).map(|id| game(id, &[1], 1000, 0, 900)).collect());
        panel.height = Some(3.0 * ROW_HEIGHT);

        assert_eq!(panel.selected, None);
        send(&mut panel, Message::Down);
        assert_eq!(panel.selected, Some(0));
        send(&mut panel, Message::PageDown);
        assert_eq!((panel.selected, panel.offset), (Some(3), ROW_HEIGHT));
        send(&mut panel, Message::Last);
        assert_eq!(
            (panel.selected, panel.offset),
            (Some(19), 17.0 * ROW_HEIGHT)
        );
        send(&mut panel, Message::Down);
        assert_eq!(panel.selected, Some(19));
        send(&mut panel, Message::PageUp);
        assert_eq!(panel.selected, Some(16));
        send(&mut panel, Message::First);
        assert_eq!((panel.selected, panel.offset), (Some(0), 0.0));
        send(&mut panel, Message::Up);
        assert_eq!(panel.selected, Some(0));
    }

    #[test]
    fn enter_opens_the_selected_game_or_the_first_and_a_click_selects_it() {
        let (_dir, mut panel) = panel(games());
        let ids = drawn(&panel);

        assert_eq!(send(&mut panel, Message::Submit), Some(AppId(ids[0])));
        send(&mut panel, Message::Down);
        send(&mut panel, Message::Down);
        assert_eq!(send(&mut panel, Message::Submit), Some(AppId(ids[1])));
        assert_eq!(
            send(&mut panel, Message::Pick(AppId(ids[2]))),
            Some(AppId(ids[2]))
        );
        assert_eq!(panel.selected, Some(2));
        assert!(matches!(panel.update(Message::Back), Action::Close));
    }

    #[test]
    fn new_to_you_hides_the_library_and_starts_from_the_top() {
        let (_dir, mut panel) = panel(games());
        send(&mut panel, Message::Down);

        send(&mut panel, Message::Mode(MoreLikeMode::NewToYou));

        assert!(!drawn(&panel).contains(&2));
        assert_eq!((panel.selected, panel.offset), (None, 0.0));
        send(&mut panel, Message::Mode(MoreLikeMode::EveryGame));
        assert!(drawn(&panel).contains(&2));
    }

    #[test]
    fn on_sale_keeps_the_discounted_games() {
        let (_dir, mut panel) = panel(games());

        send(&mut panel, Message::OnSale(true));
        assert_eq!(drawn(&panel), [3]);
        send(&mut panel, Message::OnSale(false));
        assert_eq!(drawn(&panel).len(), 3);
    }

    #[test]
    fn a_lit_tag_keeps_the_games_with_it_until_it_goes_out() {
        let (_dir, mut panel) = panel(games());
        let before = drawn(&panel);

        send(&mut panel, Message::Tag(TagId(1)));
        let mut lit = drawn(&panel);
        lit.sort_unstable();
        assert_eq!(lit, [2, 3]);
        send(&mut panel, Message::Tag(TagId(2)));
        assert_eq!(drawn(&panel), [2]);
        send(&mut panel, Message::Tag(TagId(2)));
        send(&mut panel, Message::Tag(TagId(1)));
        assert_eq!(drawn(&panel), before);
    }

    #[test]
    fn an_order_moves_the_same_games_and_drops_the_selection() {
        let (_dir, mut panel) = panel(games());
        send(&mut panel, Message::Down);

        send(&mut panel, Message::Sort(Order(MoreLikeOrder::LowestPrice)));
        assert_eq!(drawn(&panel), [4, 3, 2]);
        assert_eq!(panel.selected, None);
        send(
            &mut panel,
            Message::Sort(Order(MoreLikeOrder::BestReviewed)),
        );
        assert_eq!(drawn(&panel), [3, 2, 4]);
        send(
            &mut panel,
            Message::Sort(Order(MoreLikeOrder::BiggestDiscount)),
        );
        assert_eq!(drawn(&panel)[0], 3);
    }

    #[test]
    fn a_new_facade_keeps_the_filters_the_order_and_the_selected_game() {
        let (dir, mut panel) = panel(games());
        send(&mut panel, Message::Sort(Order(MoreLikeOrder::LowestPrice)));
        send(&mut panel, Message::Down);
        send(&mut panel, Message::Down);

        let reopened = Arc::new(Gamepalate::open(Some(dir.path().to_path_buf())).unwrap());
        assert!(panel.use_gamepalate(&reopened).is_some());

        assert_eq!(drawn(&panel), [4, 3, 2]);
        assert_eq!(panel.selected, Some(1));
        let (_other, without) = open(vec![game(7, &[1], 1000, 0, 900)]);
        assert!(panel.use_gamepalate(&without).is_none());
    }

    #[test]
    fn a_row_says_what_is_shared_and_where_the_game_stands() {
        let (_dir, panel) = panel(games());
        let row = |id: u32| {
            panel
                .list
                .rows
                .iter()
                .find(|row| row.game.id == AppId(id))
                .unwrap()
        };

        assert_eq!(standing_line(row(4)).as_deref(), Some("Wishlist"));
        assert_eq!(standing_line(row(3)), None);
        assert_eq!(
            row(2).game.standing,
            Some(GameStanding::InLibrary { hours: 3.0 })
        );
        assert_eq!(
            standing_line(row(2)),
            Some(standing_text(GameStanding::InLibrary { hours: 3.0 }))
        );
        assert_eq!(shared_line(&[]), "Played by the same people");
        assert_eq!(shared_line(&row(2).shared), "Roguelike · Mythology");
    }

    #[test]
    fn a_game_without_tags_and_an_empty_list_can_be_drawn() {
        let (_dir, mut empty) = panel(vec![game(1, &[], 2000, 0, 900)]);

        assert!(empty.list.tags.is_empty() && empty.places.is_empty());
        send(&mut empty, Message::Down);
        assert_eq!(empty.selected, None);
        assert_eq!(send(&mut empty, Message::Submit), None);
        let _view = empty.view(Size::new(960.0, 555.0));
    }

    #[test]
    fn a_game_out_of_the_catalog_has_no_panel() {
        let (_dir, gamepalate) = open(games());

        assert!(MoreLikePanel::new(&gamepalate, AppId(99), None).is_none());
    }
}
