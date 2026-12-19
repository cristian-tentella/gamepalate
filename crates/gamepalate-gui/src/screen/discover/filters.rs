use std::fmt;

use gamepalate_app::{
    FilterOptions, PlaytimeBand, SearchOptions, SortBy, UpcomingOptions, UpcomingSort, parse_price,
};
use iced::{
    Center, Element, Fill, Theme, padding,
    widget::{
        button, checkbox, column, combo_box, container, pick_list, row, space, text, text_input,
        tooltip,
    },
};

use crate::{font, format, style, style::Chip};

const LABEL_WIDTH: f32 = 64.0;
const NUMBER_WIDTH: f32 = 72.0;
const RANGE_WIDTH: f32 = 196.0;
const WINDOW_WIDTH: f32 = 148.0;
const TAG_WIDTH: f32 = 196.0;
const SPACING: f32 = 12.0;
const PANEL_WIDTH: f32 = 520.0;
const UNKNOWN_PLAYTIMES: &str =
    "Games without a known playtime, like most new releases, are left out";
const INFO: char = '\u{E88E}';
// The years the fields of Released take.
const FIRST_YEAR: i32 = 1970;
const LAST_YEAR: i32 = 2100;
// A longer family name ends in … so the From menu keeps its width.
const FAMILY_NAME_CHARS: usize = 26;

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    AllTastes,
    Signals,
    Family(String),
}

impl fmt::Display for Source {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::AllTastes => formatter.write_str("All tastes"),
            Source::Signals => formatter.write_str("Signals only"),
            Source::Family(name) => formatter.write_str(&short_name(name)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sort(pub SortBy);

impl fmt::Display for Sort {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.0 {
            SortBy::Relevance => "By relevance",
            SortBy::Discount => "By discount",
            SortBy::Price => "By price",
            SortBy::Positive => "By positive reviews",
        })
    }
}

pub const SORTS: [Sort; 4] = [
    Sort(SortBy::Relevance),
    Sort(SortBy::Positive),
    Sort(SortBy::Discount),
    Sort(SortBy::Price),
];

/// The orders the menu offers, and the one it shows.
pub fn sorts(options: &SearchOptions) -> (&'static [Sort], Sort) {
    (&SORTS, Sort(options.sort))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UpcomingOrder(pub UpcomingSort);

impl fmt::Display for UpcomingOrder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.0 {
            UpcomingSort::BestMatch => "Best match",
            UpcomingSort::ReleaseDate => "Release date",
        })
    }
}

pub const UPCOMING_ORDERS: [UpcomingOrder; 2] = [
    UpcomingOrder(UpcomingSort::BestMatch),
    UpcomingOrder(UpcomingSort::ReleaseDate),
];

/// The options of Upcoming as the From menu, the panel and the summary of the filters read
/// them: the tastes, the tags and early access, nothing about prices or reviews.
pub fn upcoming_search(options: &UpcomingOptions) -> SearchOptions {
    SearchOptions {
        family: options.family.clone(),
        signals_only: options.signals_only,
        filters: FilterOptions {
            tags: options.tags.clone(),
            without_tags: options.without_tags.clone(),
            without_early_access: options.without_early_access,
            ..FilterOptions::default()
        },
        ..SearchOptions::default()
    }
}

/// `options` with the tastes, the tags and early access of `search`.
pub fn with_search(options: &UpcomingOptions, search: SearchOptions) -> UpcomingOptions {
    UpcomingOptions {
        family: search.family,
        signals_only: search.signals_only,
        tags: search.filters.tags,
        without_tags: search.filters.without_tags,
        without_early_access: search.filters.without_early_access,
        ..options.clone()
    }
}

pub fn sources(families: Vec<String>) -> Vec<Source> {
    [Source::AllTastes, Source::Signals]
        .into_iter()
        .chain(families.into_iter().map(Source::Family))
        .collect()
}

fn short_name(name: &str) -> String {
    if name.chars().count() <= FAMILY_NAME_CHARS {
        return name.to_string();
    }
    let kept: String = name.chars().take(FAMILY_NAME_CHARS - 1).collect();
    format!("{}…", kept.trim_end())
}

pub fn source(options: &SearchOptions) -> Source {
    match (&options.family, options.signals_only) {
        (Some(name), _) => Source::Family(name.clone()),
        (None, true) => Source::Signals,
        (None, false) => Source::AllTastes,
    }
}

pub fn with_source(options: &SearchOptions, source: Source) -> SearchOptions {
    let (family, signals_only) = match source {
        Source::AllTastes => (None, false),
        Source::Signals => (None, true),
        Source::Family(name) => (Some(name), false),
    };

    SearchOptions {
        family,
        signals_only,
        ..options.clone()
    }
}

/// A choice of the menu of the last days; none is any time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window(pub Option<u32>);

impl fmt::Display for Window {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&format::window_choice(self.0))
    }
}

/// The choices of the menu, and the window of the options if the list has none for it: a
/// number of days written by hand in gui.toml shows as it is.
fn windows(current: Option<u32>) -> Vec<Window> {
    let mut days = format::WINDOWS.to_vec();
    if let Some(current) = current.filter(|current| !days.contains(current)) {
        days.push(current);
        days.sort_unstable();
    }

    std::iter::once(Window(None))
        .chain(days.into_iter().map(|days| Window(Some(days))))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    MaxPrice,
    MinPrice,
    MinDiscount,
    MinReviews,
    MaxReviews,
    MinPositive,
    FirstYear,
    LastYear,
}

const FIELDS: [Field; 8] = [
    Field::MaxPrice,
    Field::MinPrice,
    Field::MinDiscount,
    Field::MinReviews,
    Field::MaxReviews,
    Field::MinPositive,
    Field::FirstYear,
    Field::LastYear,
];

#[derive(Debug, Clone)]
pub enum Message {
    Wishlist(bool),
    OnSale(bool),
    OnlyBets(bool),
    EarlyAccess(bool),
    Input(Field, String),
    Window(Window),
    Playtime(PlaytimeBand),
    AddTag(String),
    RemoveTag(String),
    AddWithoutTag(String),
    RemoveWithoutTag(String),
    Reset,
    Cancel,
    Done,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Stay,
    Close,
    Search(SearchOptions),
}

/// Whether a filter is on. Without the table of playtimes its bands do nothing, so they don't
/// count.
pub fn any_on(filters: &FilterOptions, playtimes: bool) -> bool {
    let idle = FilterOptions {
        playtime: if playtimes {
            Vec::new()
        } else {
            filters.playtime.clone()
        },
        ..FilterOptions::default()
    };
    *filters != idle
}

pub struct Panel {
    without_early_access: bool,
    placeholders: [String; 8],
    currency: String,
    filters: FilterOptions,
    only_bets: bool,
    offers_bets: bool,
    for_owned: bool,
    for_upcoming: bool,
    // The table of playtimes is there: without it the row has nothing to filter by.
    playtimes: bool,
    // Include your wishlist, when the list offers it, and as it was when the panel opened.
    wishlist: Option<bool>,
    shown_wishlist: Option<bool>,
    texts: [String; 8],
    error: Option<(Field, String)>,
    tags: combo_box::State<String>,
    without_tags: combo_box::State<String>,
}

impl Panel {
    pub fn new(
        tags: Vec<String>,
        defaults: &FilterOptions,
        currency: String,
        playtimes: bool,
        options: &SearchOptions,
    ) -> Panel {
        let mut panel = Panel {
            without_early_access: defaults.without_early_access.unwrap_or(false),
            placeholders: placeholders(defaults),
            currency,
            filters: FilterOptions::default(),
            only_bets: false,
            offers_bets: true,
            for_owned: false,
            for_upcoming: false,
            playtimes,
            wishlist: None,
            shown_wishlist: None,
            texts: Default::default(),
            error: None,
            tags: combo_box::State::new(tags.clone()),
            without_tags: combo_box::State::new(tags),
        };
        panel.show(options);
        panel
    }

    /// The panel of a list that has no Bets: Browse lists the whole catalog.
    pub fn without_bets(mut self) -> Panel {
        self.offers_bets = false;
        self
    }

    /// The panel of games you own: what they cost and how many bought them don't count, so
    /// those fields are not there.
    pub fn for_owned(mut self) -> Panel {
        self.for_owned = true;
        self
    }

    /// The panel of the upcoming games: they have no price, reviews or Bets yet, so only the
    /// tags and early access are there.
    pub fn for_upcoming(mut self) -> Panel {
        self.for_upcoming = true;
        self.offers_bets = false;
        self
    }

    /// The row of Playtime is there.
    pub fn offers_playtime(&self) -> bool {
        self.playtimes && !self.for_upcoming
    }

    /// A band is on, so the games without a known playtime don't pass: the panel says it.
    fn leaves_out_unknown_playtimes(&self) -> bool {
        self.offers_playtime() && !self.filters.playtime.is_empty()
    }

    /// The table of playtimes came or went, as after an update: the row follows it.
    pub fn use_playtimes(&mut self, playtimes: bool) {
        self.playtimes = playtimes;
    }

    /// The panel with Include your wishlist first, ticked or not.
    pub fn show_wishlist(&mut self, included: bool) {
        self.wishlist = Some(included);
        self.shown_wishlist = Some(included);
    }

    /// Include your wishlist, when the panel offers it.
    pub fn wishlist(&self) -> Option<bool> {
        self.wishlist
    }

    pub fn show(&mut self, options: &SearchOptions) {
        self.filters = options.filters.clone();
        self.filters.only_discounted |= self.filters.min_discount_percent.is_some();
        self.only_bets = options.only_bets;
        self.texts = texts(&options.filters);
        self.error = None;
    }

    pub fn update(&mut self, options: &SearchOptions, message: Message) -> Action {
        let filters = &mut self.filters;
        match message {
            Message::Wishlist(included) => self.wishlist = self.wishlist.map(|_| included),
            Message::OnSale(on) => {
                filters.only_discounted = on;
                if !on {
                    self.texts[index(Field::MinDiscount)].clear();
                    self.forget_error(Field::MinDiscount);
                }
            }
            Message::OnlyBets(on) => self.only_bets = on,
            Message::EarlyAccess(included) => {
                filters.without_early_access =
                    Some(!included).filter(|without| *without != self.without_early_access);
            }
            Message::Input(field, value) => {
                self.texts[index(field)] = value;
                self.forget_error(field);
            }
            Message::Window(Window(days)) => {
                filters.released_within_days = days;
                for field in [Field::FirstYear, Field::LastYear] {
                    self.forget_error(field);
                }
            }
            Message::Playtime(band) => {
                if filters.playtime.contains(&band) {
                    filters.playtime.retain(|on| *on != band);
                } else {
                    filters.playtime.push(band);
                    filters.playtime.sort_unstable();
                }
            }
            Message::AddTag(tag) => add(&mut filters.tags, tag),
            Message::RemoveTag(tag) => filters.tags.retain(|kept| *kept != tag),
            Message::AddWithoutTag(tag) => add(&mut filters.without_tags, tag),
            Message::RemoveWithoutTag(tag) => filters.without_tags.retain(|kept| *kept != tag),
            Message::Reset => {
                *filters = FilterOptions {
                    without_voted: filters.without_voted,
                    ..FilterOptions::default()
                };
                self.only_bets = false;
                self.wishlist = self.wishlist.map(|_| true);
                self.texts = texts(filters);
                self.error = None;
            }
            Message::Cancel => return Action::Close,
            Message::Done => match with_texts(filters, &self.texts) {
                Ok(filters) => {
                    let changed = SearchOptions {
                        filters,
                        only_bets: self.only_bets,
                        ..options.clone()
                    };
                    return if changed == *options && self.wishlist == self.shown_wishlist {
                        Action::Close
                    } else {
                        Action::Search(changed)
                    };
                }
                Err(error) => self.error = Some(error),
            },
        }

        Action::Stay
    }

    pub fn view(&self) -> Element<'_, Message> {
        let filters = &self.filters;
        let on_sale = filters.only_discounted;

        let price = self.line(
            "Price",
            row![
                self.range(Field::MinPrice, Field::MaxPrice, Some(&self.currency)),
                checkbox(on_sale)
                    .label("On sale, at least")
                    .text_size(font::BAR_SIZE)
                    .on_toggle(Message::OnSale),
                self.number(Field::MinDiscount, on_sale),
                text("%").size(font::BAR_SIZE),
            ]
            .spacing(8)
            .align_y(Center),
            &[Field::MinPrice, Field::MaxPrice, Field::MinDiscount],
        );

        let range =
            (!self.for_owned).then(|| self.range(Field::MinReviews, Field::MaxReviews, None));
        let reviews = self.line(
            "Reviews",
            row![]
                .push(range)
                .push(text("At least").size(font::BAR_SIZE))
                .push(self.number(Field::MinPositive, true))
                .push(text("% positive").size(font::BAR_SIZE))
                .spacing(8)
                .align_y(Center),
            &[Field::MinReviews, Field::MaxReviews, Field::MinPositive],
        );

        let playtime = self.offers_playtime().then(|| {
            let chips = PlaytimeBand::ALL.into_iter().map(|band| {
                let state = if filters.playtime.contains(&band) {
                    Chip::Only
                } else {
                    Chip::Off
                };
                button(text(format::playtime_band(band)).size(font::BAR_SIZE))
                    .padding([4, 10])
                    .style(style::filter_chip(state))
                    .on_press(Message::Playtime(band))
                    .into()
            });
            let unknown = self.leaves_out_unknown_playtimes().then(|| {
                container(
                    text(UNKNOWN_PLAYTIMES)
                        .size(font::NOTE_SIZE)
                        .style(style::muted),
                )
                .padding(padding::left(LABEL_WIDTH + SPACING))
            });
            column![self.line("Playtime", row(chips).spacing(6).align_y(Center), &[])]
                .push(unknown)
                .spacing(4)
        });

        let released = (!self.for_upcoming).then(|| {
            let window = filters.released_within_days;
            let years = window.is_none();
            self.line(
                "Released",
                row![
                    pick_list(windows(window), Some(Window(window)), Message::Window)
                        .text_size(font::BAR_SIZE)
                        .padding([5, 8])
                        .width(WINDOW_WIDTH)
                        .style(style::dropdown)
                        .menu_style(style::menu),
                    self.number(Field::FirstYear, years),
                    text("–").size(font::BAR_SIZE),
                    self.number(Field::LastYear, years),
                ]
                .spacing(6)
                .align_y(Center),
                &[Field::FirstYear, Field::LastYear],
            )
        });

        let tags = row![
            label("Tags"),
            tag_picker(
                "with tag",
                &self.tags,
                &filters.tags,
                Message::AddTag,
                Message::RemoveTag
            ),
            tag_picker(
                "without tag",
                &self.without_tags,
                &filters.without_tags,
                Message::AddWithoutTag,
                Message::RemoveWithoutTag,
            ),
        ]
        .spacing(SPACING);

        let included = !filters
            .without_early_access
            .unwrap_or(self.without_early_access);
        let bets = tooltip(
            text(INFO)
                .font(font::ICONS)
                .size(font::icon(font::NOTE_SIZE)),
            container(text("Games your votes would rank low").size(font::NOTE_SIZE))
                .padding([6, 10])
                .style(style::popup),
            tooltip::Position::Bottom,
        );
        let choices = row![
            label(""),
            checkbox(included)
                .label("Include early access")
                .text_size(font::BAR_SIZE)
                .on_toggle(Message::EarlyAccess),
        ]
        .push(self.offers_bets.then(|| {
            row![
                checkbox(self.only_bets)
                    .label("Bets only")
                    .text_size(font::BAR_SIZE)
                    .on_toggle(Message::OnlyBets),
                bets,
            ]
            .spacing(6)
            .align_y(Center)
        }))
        .spacing(SPACING)
        .align_y(Center);

        let actions = row![
            action("Reset", style::text_button, Message::Reset),
            space().width(Fill),
            action("Cancel", style::text_button, Message::Cancel),
            action("Done", style::primary, Message::Done),
        ]
        .spacing(8)
        .align_y(Center);

        let wishlist = self.wishlist.map(|included| {
            row![
                label(""),
                checkbox(included)
                    .label("Include your wishlist")
                    .text_size(font::BAR_SIZE)
                    .on_toggle(Message::Wishlist),
            ]
            .spacing(SPACING)
            .align_y(Center)
        });

        column![]
            .push(wishlist)
            .push((!self.for_owned && !self.for_upcoming).then_some(price))
            .push((!self.for_upcoming).then_some(reviews))
            .push(playtime)
            .push(released)
            .push(tags)
            .push(choices)
            .push(actions)
            .spacing(14)
            .width(PANEL_WIDTH)
            .into()
    }

    fn line<'a>(
        &'a self,
        name: &'a str,
        content: impl Into<Element<'a, Message>>,
        fields: &[Field],
    ) -> Element<'a, Message> {
        let error = self
            .error
            .as_ref()
            .filter(|(wrong, _)| fields.contains(wrong))
            .map(|(_, error)| {
                container(text(error).size(font::NOTE_SIZE).style(text::danger))
                    .padding(padding::left(LABEL_WIDTH + SPACING))
            });

        column![
            row![label(name), content.into()]
                .spacing(SPACING)
                .align_y(Center)
        ]
        .push(error)
        .spacing(4)
        .into()
    }

    fn range<'a>(&'a self, min: Field, max: Field, unit: Option<&'a str>) -> Element<'a, Message> {
        container(
            row![
                self.number(min, true),
                text("–").size(font::BAR_SIZE),
                self.number(max, true)
            ]
            .push(unit.map(|unit| text(unit).size(font::BAR_SIZE)))
            .spacing(6)
            .align_y(Center),
        )
        .width(RANGE_WIDTH)
        .into()
    }

    fn number(&self, field: Field, enabled: bool) -> Element<'_, Message> {
        text_input(&self.placeholders[index(field)], &self.texts[index(field)])
            .style(style::field)
            .on_input_maybe(enabled.then_some(move |value| Message::Input(field, value)))
            .on_submit(Message::Done)
            .size(font::BAR_SIZE)
            .padding([5, 8])
            .width(NUMBER_WIDTH)
            .into()
    }

    fn forget_error(&mut self, field: Field) {
        if self
            .error
            .as_ref()
            .is_some_and(|(wrong, _)| *wrong == field)
        {
            self.error = None;
        }
    }
}

fn label(name: &str) -> Element<'_, Message> {
    text(name)
        .size(font::BAR_SIZE)
        .style(style::muted)
        .width(LABEL_WIDTH)
        .into()
}

fn action<'a>(
    name: &'a str,
    style: fn(&Theme, button::Status) -> button::Style,
    message: Message,
) -> Element<'a, Message> {
    button(text(name).size(font::BAR_SIZE))
        .style(style)
        .padding([5, 16])
        .on_press(message)
        .into()
}

fn tag_picker<'a>(
    placeholder: &str,
    state: &'a combo_box::State<String>,
    chosen: &'a [String],
    add: fn(String) -> Message,
    remove: fn(String) -> Message,
) -> Element<'a, Message> {
    let chips = row(chosen.iter().map(|tag| {
        button(text!("{tag} ×").size(font::NOTE_SIZE))
            .padding([2, 8])
            .style(style::chip)
            .on_press(remove(tag.clone()))
            .into()
    }))
    .spacing(6)
    .wrap();

    column![
        combo_box(state, placeholder, None, add)
            .input_style(style::field)
            .size(font::BAR_SIZE)
            .padding([5, 8]),
    ]
    .push((!chosen.is_empty()).then_some(chips))
    .spacing(6)
    .width(TAG_WIDTH)
    .into()
}

fn placeholders(defaults: &FilterOptions) -> [String; 8] {
    FIELDS.map(|field| {
        match field {
            Field::MinReviews => defaults.min_reviews.map(format::count),
            Field::MinPositive => defaults
                .min_positive_percent
                .filter(|percent| *percent != 0)
                .map(|percent| percent.to_string()),
            Field::FirstYear => Some("from".to_string()),
            Field::LastYear => Some("to".to_string()),
            Field::MaxPrice | Field::MinPrice | Field::MinDiscount | Field::MaxReviews => None,
        }
        .unwrap_or_else(|| "any".to_string())
    })
}

fn add(tags: &mut Vec<String>, tag: String) {
    if !tags.contains(&tag) {
        tags.push(tag);
    }
}

fn index(field: Field) -> usize {
    FIELDS
        .iter()
        .position(|kept| *kept == field)
        .expect("every field is listed")
}

fn texts(filters: &FilterOptions) -> [String; 8] {
    FIELDS.map(|field| {
        match field {
            Field::MaxPrice => filters.max_price_cents.map(price_text),
            Field::MinPrice => filters.min_price_cents.map(price_text),
            Field::MinDiscount => filters.min_discount_percent.map(|n| n.to_string()),
            Field::MinReviews => filters.min_reviews.map(|n| n.to_string()),
            Field::MaxReviews => filters.max_reviews.map(|n| n.to_string()),
            Field::MinPositive => filters.min_positive_percent.map(|n| n.to_string()),
            Field::FirstYear => filters.release_from_year.map(|year| year.to_string()),
            Field::LastYear => filters.release_to_year.map(|year| year.to_string()),
        }
        .unwrap_or_default()
    })
}

fn price_text(cents: u32) -> String {
    match cents % 100 {
        0 => (cents / 100).to_string(),
        rest => format!("{}.{rest:02}", cents / 100),
    }
}

fn with_texts(
    filters: &FilterOptions,
    texts: &[String; 8],
) -> Result<FilterOptions, (Field, String)> {
    let parsed = |field, parse: fn(&str) -> Result<u32, String>| {
        optional(texts[index(field)].trim(), parse).map_err(|error| (field, error))
    };
    let parsed_percent =
        |field| optional(texts[index(field)].trim(), percent).map_err(|error| (field, error));
    let min_discount_percent = if filters.only_discounted {
        parsed_percent(Field::MinDiscount)?
    } else {
        None
    };

    // With a window the years are off: their texts stay, and none of them counts.
    let release_year = |field| {
        if filters.released_within_days.is_some() {
            return Ok(None);
        }
        optional(texts[index(field)].trim(), year).map_err(|error| (field, error))
    };
    let release_from_year = release_year(Field::FirstYear)?;
    let release_to_year = release_year(Field::LastYear)?;
    if release_from_year
        .zip(release_to_year)
        .is_some_and(|(first, last)| first > last)
    {
        return Err((
            Field::LastYear,
            "The first year comes after the last".to_string(),
        ));
    }

    Ok(FilterOptions {
        release_from_year,
        release_to_year,
        max_price_cents: parsed(Field::MaxPrice, parse_price)?,
        min_price_cents: parsed(Field::MinPrice, parse_price)?,
        min_discount_percent,
        min_reviews: parsed(Field::MinReviews, count)?,
        max_reviews: parsed(Field::MaxReviews, count)?,
        min_positive_percent: parsed_percent(Field::MinPositive)?,
        ..filters.clone()
    })
}

fn optional<T>(text: &str, parse: impl Fn(&str) -> Result<T, String>) -> Result<Option<T>, String> {
    if text.is_empty() {
        Ok(None)
    } else {
        parse(text).map(Some)
    }
}

fn percent(text: &str) -> Result<u8, String> {
    text.trim_end_matches('%')
        .trim()
        .parse()
        .ok()
        .filter(|percent| *percent <= 100)
        .ok_or_else(|| format!("\"{text}\" is not a percent from 0 to 100"))
}

fn year(text: &str) -> Result<i32, String> {
    text.bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| text.parse().ok())
        .flatten()
        .filter(|year| (FIRST_YEAR..=LAST_YEAR).contains(year))
        .ok_or_else(|| format!("\"{text}\" is not a year"))
}

fn count(text: &str) -> Result<u32, String> {
    text.replace([',', '.', ' ', '_'], "")
        .parse()
        .map_err(|_| format!("\"{text}\" is not a number of reviews"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(options: &SearchOptions) -> Panel {
        let defaults = FilterOptions {
            min_reviews: Some(1000),
            min_positive_percent: Some(0),
            without_early_access: Some(true),
            ..FilterOptions::default()
        };
        Panel::new(
            vec!["Metroidvania".to_string()],
            &defaults,
            "€".to_string(),
            true,
            options,
        )
    }

    fn type_in(panel: &mut Panel, options: &SearchOptions, field: Field, value: &str) {
        let typed = panel.update(options, Message::Input(field, value.to_string()));
        assert_eq!(typed, Action::Stay);
    }

    fn done(panel: &mut Panel, options: &SearchOptions) -> SearchOptions {
        match panel.update(options, Message::Done) {
            Action::Search(changed) => changed,
            action => panic!("expected a search, got {action:?}"),
        }
    }

    #[test]
    fn the_menu_offers_every_order_and_shows_the_chosen_one() {
        let options = SearchOptions {
            sort: SortBy::Price,
            ..SearchOptions::default()
        };

        assert_eq!(sorts(&options), (&SORTS[..], Sort(SortBy::Price)));
    }

    #[test]
    fn the_sources_are_all_tastes_signals_and_the_families() {
        assert_eq!(
            sources(vec!["Puzzle".to_string()]),
            [
                Source::AllTastes,
                Source::Signals,
                Source::Family("Puzzle".to_string())
            ]
        );
    }

    #[test]
    fn a_long_family_name_is_shortened_in_the_menu_only() {
        let long = "Metroidvania · Open World Survival Craft".to_string();
        let family = Source::Family(long.clone());

        assert_eq!(family.to_string(), "Metroidvania · Open World…");
        assert_eq!(
            with_source(&SearchOptions::default(), family).family,
            Some(long)
        );
        assert_eq!(
            Source::Family("Puzzle · Mystery".to_string()).to_string(),
            "Puzzle · Mystery"
        );
    }

    #[test]
    fn choosing_a_source_sets_the_family_or_the_signals() {
        let options = SearchOptions {
            signals_only: true,
            ..SearchOptions::default()
        };

        let family = with_source(&options, Source::Family("Puzzle".to_string()));
        let signals = with_source(&family, Source::Signals);

        assert_eq!(
            (family.family.as_deref(), family.signals_only),
            (Some("Puzzle"), false)
        );
        assert_eq!((signals.family, signals.signals_only), (None, true));
        assert_eq!(source(&family), Source::Family("Puzzle".to_string()));
    }

    #[test]
    fn nothing_applies_before_done() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);

        assert_eq!(panel.update(&options, Message::OnSale(true)), Action::Stay);
        assert_eq!(
            panel.update(&options, Message::AddTag("Metroidvania".to_string())),
            Action::Stay
        );
        let changed = done(&mut panel, &options);

        assert!(changed.filters.only_discounted);
        assert_eq!(changed.filters.tags, ["Metroidvania"]);
    }

    #[test]
    fn done_keeps_the_source_and_the_order_of_the_options() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        panel.update(&options, Message::OnlyBets(true));
        let now = SearchOptions {
            family: Some("Puzzle".to_string()),
            sort: SortBy::Price,
            ..options
        };

        let changed = done(&mut panel, &now);

        assert!(changed.only_bets);
        assert_eq!(changed.family.as_deref(), Some("Puzzle"));
        assert_eq!(changed.sort, SortBy::Price);
    }

    #[test]
    fn the_panel_of_upcoming_has_no_bets_only() {
        let options = SearchOptions::default();
        let panel = panel(&options).for_upcoming();

        assert!(panel.for_upcoming);
        assert!(!panel.offers_bets);
    }

    #[test]
    fn the_upcoming_options_go_through_the_panel_and_keep_their_order() {
        let options = UpcomingOptions {
            sort: UpcomingSort::ReleaseDate,
            tags: vec!["Metroidvania".to_string()],
            ..UpcomingOptions::default()
        };
        let mut panel = panel(&upcoming_search(&options)).for_upcoming();
        let search = upcoming_search(&options);
        panel.update(&search, Message::RemoveTag("Metroidvania".to_string()));
        panel.update(&search, Message::AddWithoutTag("Metroidvania".to_string()));
        panel.update(&search, Message::EarlyAccess(true));

        let changed = with_search(&options, done(&mut panel, &search));

        assert_eq!(
            changed,
            UpcomingOptions {
                sort: UpcomingSort::ReleaseDate,
                without_tags: vec!["Metroidvania".to_string()],
                without_early_access: Some(false),
                ..UpcomingOptions::default()
            }
        );
    }

    #[test]
    fn upcoming_takes_its_source_from_the_from_menu() {
        let options = UpcomingOptions::default();

        let family = with_search(
            &options,
            with_source(
                &upcoming_search(&options),
                Source::Family("Puzzle".to_string()),
            ),
        );

        assert_eq!(family.family.as_deref(), Some("Puzzle"));
        assert_eq!(
            source(&upcoming_search(&family)),
            Source::Family("Puzzle".to_string())
        );
    }

    #[test]
    fn only_the_panel_of_browse_has_no_bets_only() {
        let options = SearchOptions::default();

        assert!(panel(&options).offers_bets);
        assert!(!panel(&options).without_bets().offers_bets);
    }

    #[test]
    fn done_without_changes_only_closes() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        panel.update(&options, Message::OnSale(true));
        panel.update(&options, Message::OnSale(false));

        assert_eq!(panel.update(&options, Message::Done), Action::Close);
    }

    #[test]
    fn cancel_drops_the_changes() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        panel.update(&options, Message::OnSale(true));
        type_in(&mut panel, &options, Field::MaxPrice, "20");

        assert_eq!(panel.update(&options, Message::Cancel), Action::Close);
        panel.show(&options);

        assert_eq!(panel.filters, options.filters);
        assert_eq!(panel.texts[index(Field::MaxPrice)], "");
    }

    #[test]
    fn typed_values_apply_on_done() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        panel.update(&options, Message::OnSale(true));
        type_in(&mut panel, &options, Field::MaxPrice, "14,99");
        type_in(&mut panel, &options, Field::MinDiscount, "50%");
        type_in(&mut panel, &options, Field::MinReviews, "1,000");

        let changed = done(&mut panel, &options);

        assert_eq!(changed.filters.max_price_cents, Some(1499));
        assert_eq!(changed.filters.min_discount_percent, Some(50));
        assert_eq!(changed.filters.min_reviews, Some(1000));
        assert_eq!(changed.filters.min_price_cents, None);
    }

    #[test]
    fn the_discount_goes_with_on_sale() {
        let mut options = SearchOptions::default();
        options.filters.min_discount_percent = Some(30);
        let mut panel = panel(&options);

        assert!(panel.filters.only_discounted);

        panel.update(&options, Message::OnSale(false));
        let changed = done(&mut panel, &options);

        assert!(!changed.filters.only_discounted);
        assert_eq!(changed.filters.min_discount_percent, None);
        assert_eq!(panel.texts[index(Field::MinDiscount)], "");
    }

    #[test]
    fn early_access_follows_the_config_until_it_differs() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);

        panel.update(&options, Message::EarlyAccess(true));
        assert_eq!(panel.filters.without_early_access, Some(false));

        panel.update(&options, Message::EarlyAccess(false));
        assert_eq!(panel.filters.without_early_access, None);
    }

    #[test]
    fn an_emptied_field_goes_back_to_its_default() {
        let mut options = SearchOptions::default();
        options.filters.max_price_cents = Some(1500);
        let mut panel = panel(&options);
        type_in(&mut panel, &options, Field::MaxPrice, "");

        let changed = done(&mut panel, &options);

        assert_eq!(changed.filters.max_price_cents, None);
    }

    #[test]
    fn a_wrong_value_keeps_the_panel_open_and_points_at_its_field() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        type_in(&mut panel, &options, Field::MinPositive, "120");

        assert_eq!(panel.update(&options, Message::Done), Action::Stay);
        assert_eq!(
            panel.error,
            Some((
                Field::MinPositive,
                "\"120\" is not a percent from 0 to 100".to_string()
            ))
        );
        assert_eq!(panel.texts[index(Field::MinPositive)], "120");

        type_in(&mut panel, &options, Field::MinPositive, "80");
        assert_eq!(panel.error, None);
    }

    #[test]
    fn the_years_are_empty_one_or_two() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);

        assert_eq!(panel.update(&options, Message::Done), Action::Close);

        type_in(&mut panel, &options, Field::FirstYear, "2024");
        let from = done(&mut panel, &options);
        assert_eq!(
            (from.filters.release_from_year, from.filters.release_to_year),
            (Some(2024), None)
        );

        type_in(&mut panel, &options, Field::FirstYear, "");
        type_in(&mut panel, &options, Field::LastYear, "2019");
        let to = done(&mut panel, &options);
        assert_eq!(
            (to.filters.release_from_year, to.filters.release_to_year),
            (None, Some(2019))
        );

        type_in(&mut panel, &options, Field::FirstYear, "2020");
        type_in(&mut panel, &options, Field::LastYear, "2020");
        let both = done(&mut panel, &options);
        assert_eq!(
            (both.filters.release_from_year, both.filters.release_to_year),
            (Some(2020), Some(2020))
        );
    }

    #[test]
    fn the_years_ignore_the_spaces_around_them() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        type_in(&mut panel, &options, Field::FirstYear, " 2024 ");
        type_in(&mut panel, &options, Field::LastYear, "	2026");

        let changed = done(&mut panel, &options);

        assert_eq!(changed.filters.release_from_year, Some(2024));
        assert_eq!(changed.filters.release_to_year, Some(2026));
    }

    #[test]
    fn a_wrong_year_points_at_its_field() {
        let options = SearchOptions::default();
        for (field, text) in [
            (Field::FirstYear, "20x"),
            (Field::FirstYear, "1969"),
            (Field::FirstYear, "-2024"),
            (Field::LastYear, "2101"),
            (Field::LastYear, "twenty"),
            (Field::LastYear, "20 24"),
        ] {
            let mut panel = panel(&options);
            type_in(&mut panel, &options, field, text);

            assert_eq!(panel.update(&options, Message::Done), Action::Stay);
            assert_eq!(
                panel.error,
                Some((field, format!("\"{}\" is not a year", text.trim())))
            );
        }
    }

    #[test]
    fn the_limits_of_the_years_are_years() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        type_in(&mut panel, &options, Field::FirstYear, "1970");
        type_in(&mut panel, &options, Field::LastYear, "2100");

        let changed = done(&mut panel, &options);

        assert_eq!(changed.filters.release_from_year, Some(1970));
        assert_eq!(changed.filters.release_to_year, Some(2100));
    }

    #[test]
    fn a_first_year_after_the_last_is_a_mistake_of_the_last() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        type_in(&mut panel, &options, Field::FirstYear, "2026");
        type_in(&mut panel, &options, Field::LastYear, "2020");

        assert_eq!(panel.update(&options, Message::Done), Action::Stay);
        assert_eq!(
            panel.error,
            Some((
                Field::LastYear,
                "The first year comes after the last".to_string()
            ))
        );

        type_in(&mut panel, &options, Field::LastYear, "2026");
        assert_eq!(panel.error, None);
        assert_eq!(
            done(&mut panel, &options).filters.release_to_year,
            Some(2026)
        );
    }

    #[test]
    fn the_years_of_the_options_are_shown_and_reset_empties_them() {
        let mut options = SearchOptions::default();
        options.filters.release_from_year = Some(2024);
        options.filters.release_to_year = Some(2026);
        let mut panel = panel(&options);

        assert_eq!(panel.texts[index(Field::FirstYear)], "2024");
        assert_eq!(panel.texts[index(Field::LastYear)], "2026");
        assert_eq!(panel.placeholders[index(Field::FirstYear)], "from");
        assert_eq!(panel.placeholders[index(Field::LastYear)], "to");

        panel.update(&options, Message::Reset);
        let reset = done(&mut panel, &options);

        assert_eq!(reset.filters.release_from_year, None);
        assert_eq!(reset.filters.release_to_year, None);
    }

    #[test]
    fn the_panel_has_the_playtime_and_the_release_date_but_not_for_upcoming() {
        let options = SearchOptions::default();
        let released = panel(&options);
        let upcoming = panel(&options).for_upcoming();

        assert!(released.offers_playtime());
        assert!(!upcoming.offers_playtime());
    }

    #[test]
    fn a_band_is_turned_on_and_off_and_they_stay_in_order() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);

        panel.update(&options, Message::Playtime(PlaytimeBand::Over50));
        panel.update(&options, Message::Playtime(PlaytimeBand::From5To10));
        panel.update(&options, Message::Playtime(PlaytimeBand::From10To20));
        panel.update(&options, Message::Playtime(PlaytimeBand::From10To20));
        let changed = done(&mut panel, &options);

        assert_eq!(
            changed.filters.playtime,
            vec![PlaytimeBand::From5To10, PlaytimeBand::Over50]
        );
    }

    #[test]
    fn the_panel_says_what_the_bands_leave_out_only_while_one_is_on() {
        let options = SearchOptions::default();
        let mut released = panel(&options);
        assert!(!released.leaves_out_unknown_playtimes());

        released.update(&options, Message::Playtime(PlaytimeBand::Over50));
        assert!(released.leaves_out_unknown_playtimes());
        released.use_playtimes(false);
        assert!(!released.leaves_out_unknown_playtimes(), "no table, no row");
        released.use_playtimes(true);

        released.update(&options, Message::Playtime(PlaytimeBand::Over50));
        assert!(!released.leaves_out_unknown_playtimes());
    }

    #[test]
    fn cancel_drops_the_bands_and_done_without_changes_only_closes() {
        let mut options = SearchOptions::default();
        options.filters.playtime = vec![PlaytimeBand::Under5];
        let mut panel = panel(&options);

        panel.update(&options, Message::Playtime(PlaytimeBand::Over50));
        assert_eq!(panel.update(&options, Message::Cancel), Action::Close);
        panel.show(&options);
        assert_eq!(panel.filters.playtime, vec![PlaytimeBand::Under5]);
        assert_eq!(panel.update(&options, Message::Done), Action::Close);
    }

    #[test]
    fn reset_turns_every_band_off_and_applies_after_done() {
        let mut options = SearchOptions::default();
        options.filters.playtime = vec![PlaytimeBand::Under5, PlaytimeBand::Over50];
        let mut panel = panel(&options);

        panel.update(&options, Message::Reset);
        let reset = done(&mut panel, &options);

        assert!(reset.filters.playtime.is_empty());
    }

    #[test]
    fn the_bands_count_as_a_filter_only_with_the_table() {
        let mut filters = FilterOptions::default();
        assert!(!any_on(&filters, true));

        filters.playtime = vec![PlaytimeBand::Under5];
        assert!(any_on(&filters, true));
        assert!(!any_on(&filters, false));

        filters.min_reviews = Some(100);
        assert!(any_on(&filters, false));
    }

    #[test]
    fn the_row_follows_the_table_of_playtimes_even_with_the_panel_already_made() {
        let mut options = SearchOptions::default();
        options.filters.playtime = vec![PlaytimeBand::Under5];
        let mut panel = Panel::new(
            Vec::new(),
            &FilterOptions::default(),
            "€".to_string(),
            false,
            &options,
        );
        assert!(!panel.offers_playtime());

        panel.use_playtimes(true);

        assert!(panel.offers_playtime());
        assert_eq!(panel.filters.playtime, vec![PlaytimeBand::Under5]);
    }

    #[test]
    fn the_menu_has_any_time_and_the_six_windows_and_a_number_written_by_hand() {
        let said = |current| {
            windows(current)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };

        assert_eq!(
            said(None),
            [
                "Any time",
                "Last day",
                "Last week",
                "Last month",
                "Last 3 months",
                "Last 6 months",
                "Last year"
            ]
        );
        assert_eq!(said(Some(30)), said(None));
        assert_eq!(
            said(Some(45)),
            [
                "Any time",
                "Last day",
                "Last week",
                "Last month",
                "Last 45 days",
                "Last 3 months",
                "Last 6 months",
                "Last year"
            ]
        );
    }

    #[test]
    fn a_window_goes_into_the_options_and_takes_the_years_out() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        type_in(&mut panel, &options, Field::FirstYear, "2020");
        type_in(&mut panel, &options, Field::LastYear, "2024");

        panel.update(&options, Message::Window(Window(Some(7))));
        let changed = done(&mut panel, &options);

        assert_eq!(changed.filters.released_within_days, Some(7));
        assert_eq!(changed.filters.release_from_year, None);
        assert_eq!(changed.filters.release_to_year, None);
    }

    #[test]
    fn the_years_keep_their_texts_while_the_window_is_on_and_come_back_with_any_time() {
        let mut options = SearchOptions::default();
        options.filters.release_from_year = Some(2020);
        options.filters.release_to_year = Some(2024);
        let mut panel = panel(&options);

        panel.update(&options, Message::Window(Window(Some(30))));
        assert_eq!(panel.texts[index(Field::FirstYear)], "2020");
        assert_eq!(panel.texts[index(Field::LastYear)], "2024");

        panel.update(&options, Message::Window(Window(None)));
        // The options are as they were: the years count again, and nothing changed.
        assert_eq!(panel.update(&options, Message::Done), Action::Close);
        type_in(&mut panel, &options, Field::FirstYear, "2021");
        let changed = done(&mut panel, &options);

        assert_eq!(changed.filters.released_within_days, None);
        assert_eq!(changed.filters.release_from_year, Some(2021));
        assert_eq!(changed.filters.release_to_year, Some(2024));
    }

    #[test]
    fn a_wrong_year_does_not_count_while_the_window_is_on() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        type_in(&mut panel, &options, Field::FirstYear, "20x");
        panel.update(&options, Message::Window(Window(Some(90))));

        let changed = done(&mut panel, &options);

        assert_eq!(panel.error, None);
        assert_eq!(changed.filters.released_within_days, Some(90));
        panel.update(&options, Message::Window(Window(None)));
        assert_eq!(panel.update(&options, Message::Done), Action::Stay);
        assert_eq!(
            panel.error,
            Some((Field::FirstYear, "\"20x\" is not a year".to_string()))
        );
        panel.update(&options, Message::Window(Window(Some(90))));
        assert_eq!(panel.error, None);
    }

    #[test]
    fn the_window_of_the_options_is_shown_and_reset_goes_back_to_any_time() {
        let mut options = SearchOptions::default();
        options.filters.released_within_days = Some(45);
        let mut panel = panel(&options);
        assert_eq!(panel.filters.released_within_days, Some(45));

        panel.update(&options, Message::Reset);
        let reset = done(&mut panel, &options);

        assert_eq!(reset.filters.released_within_days, None);
    }

    #[test]
    fn a_tag_is_added_once_and_removed() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        let tag = || "Metroidvania".to_string();

        panel.update(&options, Message::AddTag(tag()));
        panel.update(&options, Message::AddTag(tag()));
        assert_eq!(panel.filters.tags, [tag()]);

        panel.update(&options, Message::RemoveTag(tag()));
        assert!(panel.filters.tags.is_empty());
    }

    #[test]
    fn reset_empties_the_panel_and_applies_only_after_done() {
        let mut options = SearchOptions {
            family: Some("Puzzle".to_string()),
            only_bets: true,
            ..SearchOptions::default()
        };
        options.filters.without_voted = true;
        options.filters.max_price_cents = Some(1500);
        options.filters.tags = vec!["Metroidvania".to_string()];
        let mut panel = panel(&options);
        type_in(&mut panel, &options, Field::MinPrice, "5");

        assert_eq!(panel.update(&options, Message::Reset), Action::Stay);
        assert!(panel.texts.iter().all(String::is_empty));
        let reset = done(&mut panel, &options);

        let mut expected = SearchOptions {
            family: Some("Puzzle".to_string()),
            ..SearchOptions::default()
        };
        expected.filters.without_voted = true;
        assert_eq!(reset, expected);
    }

    #[test]
    fn the_fields_show_the_current_options() {
        let mut options = SearchOptions::default();
        options.filters.max_price_cents = Some(1500);
        options.filters.min_price_cents = Some(499);

        let panel = panel(&options);

        assert_eq!(panel.texts[index(Field::MaxPrice)], "15");
        assert_eq!(panel.texts[index(Field::MinPrice)], "4.99");
        assert_eq!(panel.texts[index(Field::MinReviews)], "");
    }

    #[test]
    fn the_empty_fields_show_the_values_of_the_config() {
        let panel = panel(&SearchOptions::default());

        assert_eq!(panel.placeholders[index(Field::MinReviews)], "1,000");
        assert_eq!(panel.placeholders[index(Field::MinPositive)], "any");
        assert_eq!(panel.placeholders[index(Field::MaxPrice)], "any");
        assert!(panel.without_early_access);
    }

    #[test]
    fn the_wishlist_is_offered_only_when_asked() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);

        assert_eq!(panel.wishlist(), None);
        panel.update(&options, Message::Wishlist(false));
        assert_eq!(panel.wishlist(), None);

        panel.show_wishlist(true);
        assert_eq!(panel.wishlist(), Some(true));
    }

    #[test]
    fn leaving_out_the_wishlist_alone_is_a_change() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        panel.show_wishlist(true);

        panel.update(&options, Message::Wishlist(false));

        assert_eq!(done(&mut panel, &options), options);
        assert_eq!(panel.wishlist(), Some(false));
    }

    #[test]
    fn the_wishlist_unchanged_closes_the_panel() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        panel.show_wishlist(false);

        assert_eq!(panel.update(&options, Message::Done), Action::Close);
    }

    #[test]
    fn reset_includes_the_wishlist_again() {
        let options = SearchOptions::default();
        let mut panel = panel(&options);
        panel.show_wishlist(false);

        panel.update(&options, Message::Reset);

        assert_eq!(panel.wishlist(), Some(true));
    }
}
