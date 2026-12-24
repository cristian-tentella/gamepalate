//! The gallery of the design tools: the foundations and the components of the app, in light and
//! dark side by side. Every piece is made by the same functions as the screens, or by their
//! styles; what lives only inside a screen has a link to the state that shows it.

use std::time::Instant;

use gamepalate_app::{Currency, Discount, Price, Reviews, ThemeChoice};
use iced::{
    Center, Element, Fill, Length, Rectangle, Task, Theme, Vector,
    advanced::widget::{
        Operation, operate,
        operation::{Outcome, Scrollable},
    },
    border,
    widget::{
        Id, button, column, container, image, pick_list, progress_bar, row, scrollable, slider,
        space, stack, text, text_editor, text_input, themer, toggler,
    },
};

use crate::{
    app::{self, App, Page, search, theme},
    font, format, ring,
    screen::{
        self, Toasts, game, game_list,
        note_menu::{Current, NoteMenu},
        profile, setup,
        showcase::{self, images::Picture, media},
    },
    studio::Message,
    studio_states::STATES,
    style, video,
};

const GALLERY: Id = Id::new("studio-gallery");

pub(crate) const SEEN: &str = "Visti negli stati";

/// What a piece is drawn with. The elements borrow from the gallery and the app.
#[derive(Clone, Copy)]
struct Context<'a> {
    gallery: &'a Gallery,
    app: &'a App,
    choice: ThemeChoice,
}

type Variants<'a> = Vec<(&'static str, Element<'a, Message>)>;

pub(crate) struct Piece {
    pub family: &'static str,
    pub name: &'static str,
    function: &'static str,
    used: &'static str,
    variants: for<'a> fn(Context<'a>) -> Variants<'a>,
}

/// What lives inside a screen, with the state that shows it.
#[derive(Debug)]
pub(crate) struct Seen {
    pub name: &'static str,
    pub group: &'static str,
    pub state: &'static str,
}

/// The place of the state a link opens.
pub(crate) fn state_of(seen: &Seen) -> Option<usize> {
    STATES
        .iter()
        .position(|state| state.group == seen.group && state.name == seen.state)
}

pub(crate) fn found_pieces(search: &str) -> impl Iterator<Item = &'static Piece> {
    let search = search.trim().to_lowercase();
    PIECES.iter().filter(move |piece| {
        format!("{} {}", piece.family, piece.name)
            .to_lowercase()
            .contains(&search)
    })
}

pub(crate) fn found_seen(search: &str) -> impl Iterator<Item = &'static Seen> {
    let search = search.trim().to_lowercase();
    SEEN_IN_STATES.iter().filter(move |seen| {
        format!("{SEEN} {}", seen.name)
            .to_lowercase()
            .contains(&search)
    })
}

/// What the pieces borrow: the fields, the toasts and the drawn picture.
pub(crate) struct Gallery {
    note: NoteMenu,
    note_text: text_editor::Content,
    undo: Toasts,
    saved: Toasts,
    picture: Picture,
    loading: Picture,
    failed: Picture,
    handle: image::Handle,
    currency: Currency,
    since: Instant,
}

impl Gallery {
    /// The task asks for the drawn picture, which only the window can hand over.
    pub(crate) fn new() -> (Gallery, Task<Message>) {
        let handle = drawn();
        let mut undo = Toasts::default();
        let mut saved = Toasts::default();
        // The toasts of the gallery stay: their tasks are dropped
        let _ = undo.show("Vote saved".to_string(), true, |_| Message::Inert);
        let _ = saved.show_with_icon(font::CHECK, "Copied".to_string(), |_| Message::Inert);
        let gallery = Gallery {
            note: NoteMenu::default(),
            note_text: text_editor::Content::with_text("Try it after Christmas"),
            undo,
            saved,
            picture: Picture::Loading,
            loading: Picture::Loading,
            failed: Picture::Failed,
            handle: handle.clone(),
            currency: Currency::italian(),
            since: Instant::now(),
        };
        let allocated =
            image::allocate(handle).map(|allocation| Message::Allocated(allocation.ok()));

        (gallery, allocated)
    }

    pub(crate) fn allocated(&mut self, allocation: Option<image::Allocation>) {
        self.picture = match allocation {
            Some(allocation) => Picture::Ready(allocation),
            None => Picture::Failed,
        };
    }

    pub(crate) fn view<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let mut list = column![].spacing(28).padding(24).width(Fill);
        let mut family = "";
        for piece in PIECES {
            if piece.family != family {
                family = piece.family;
                list = list.push(heading(family));
            }
            list = list.push(self.piece(app, piece));
        }
        list = list.push(heading(SEEN)).push(seen_list());

        container(scrollable(list).id(GALLERY).width(Fill).height(Fill))
            .width(Fill)
            .height(Fill)
            .style(style::zoom)
            .into()
    }

    fn piece<'a>(&'a self, app: &'a App, piece: &'static Piece) -> Element<'a, Message> {
        let title = row![
            text(piece.name).size(font::INFO_SIZE).font(font::SEMIBOLD),
            muted(piece.function),
        ]
        .spacing(10)
        .align_y(Center)
        .wrap();
        let panes =
            [ThemeChoice::Light, ThemeChoice::Dark].map(|choice| self.pane(app, piece, choice));

        container(column![title, muted(piece.used), row(panes).spacing(12)].spacing(8))
            .id(Id::new(piece.name))
            .width(Fill)
            .into()
    }

    /// The variants of a piece on a background of `theme`.
    fn pane<'a>(
        &'a self,
        app: &'a App,
        piece: &Piece,
        choice: ThemeChoice,
    ) -> Element<'a, Message> {
        let context = Context {
            gallery: self,
            app,
            choice,
        };
        let variants = row((piece.variants)(context)
            .into_iter()
            .map(|(label, element)| {
                let label = (!label.is_empty()).then(|| muted(label));
                column![element].push(label).spacing(6).into()
            }))
        .spacing(16)
        .wrap()
        .vertical_spacing(14);
        let pane = container(variants)
            .padding(16)
            .width(Fill)
            .style(|theme: &Theme| {
                let background = theme.extended_palette().background;
                container::Style {
                    background: Some(background.base.color.into()),
                    text_color: Some(background.base.text),
                    border: border::rounded(8).color(background.strong.color).width(1),
                    ..container::Style::default()
                }
            });

        themer(Some(theme::theme(choice)), pane).into()
    }
}

/// Scrolls the gallery to the piece called `name`.
pub(crate) fn reveal(name: &'static str) -> Task<Message> {
    operate(Find {
        target: Id::new(name),
        top: None,
        found: None,
    })
    .then(|offset| {
        iced::widget::operation::scroll_to(
            GALLERY,
            scrollable::AbsoluteOffset { x: 0.0, y: offset },
        )
    })
}

/// How far down the content of the gallery the target starts.
struct Find {
    target: Id,
    top: Option<f32>,
    found: Option<f32>,
}

impl Operation<f32> for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<f32>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.target) {
            self.found = Some(bounds.y);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        _translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&GALLERY) {
            self.top = Some(bounds.y);
        }
    }

    fn finish(&self) -> Outcome<f32> {
        match (self.found, self.top) {
            (Some(found), Some(top)) => Outcome::Some(found - top),
            _ => Outcome::None,
        }
    }
}

/// A picture drawn here, so that the gallery needs no file and no picture of Steam.
fn drawn() -> image::Handle {
    const WIDTH: u32 = 184;
    const HEIGHT: u32 = 88;
    let pixels = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let hill = y > 50 + (x % 60).abs_diff(30) / 2;
            match hill {
                true => [4, 90, 110, 255],
                false => [(60 + x / 2) as u8, 160, (180 + y / 2) as u8, 255],
            }
        })
        .collect::<Vec<u8>>();

    image::Handle::from_rgba(WIDTH, HEIGHT, pixels)
}

fn heading<'a>(family: &'a str) -> Element<'a, Message> {
    column![
        text(family).size(font::PRICE_SIZE).font(font::SEMIBOLD),
        style::separator(),
    ]
    .spacing(6)
    .into()
}

fn seen_list<'a>() -> Element<'a, Message> {
    let links = SEEN_IN_STATES.iter().map(|seen| {
        let link = button(text(seen.name).size(font::BAR_SIZE))
            .padding(0)
            .style(style::link)
            .on_press(Message::Show(seen));

        row![
            link,
            text!("{} · {}", seen.group, seen.state)
                .size(font::NOTE_SIZE)
                .style(style::muted),
        ]
        .spacing(10)
        .align_y(Center)
        .into()
    });

    column![muted(
        "Vivono dentro una schermata: il collegamento apre lo stato in cui si vedono."
    )]
    .extend(links)
    .spacing(10)
    .into()
}

fn muted<'a, M: 'a>(line: &'a str) -> Element<'a, M> {
    text(line).size(font::NOTE_SIZE).style(style::muted).into()
}

// The helpers of the pieces

/// The four statuses of a button, drawn as if the pointer were there.
fn statuses<'a>(
    label: &'a str,
    style: impl Fn(&Theme, button::Status) -> button::Style + Clone + 'a,
) -> Variants<'a> {
    [
        ("normale", button::Status::Active),
        ("hover", button::Status::Hovered),
        ("premuto", button::Status::Pressed),
        ("disabilitato", button::Status::Disabled),
    ]
    .map(|(name, status)| (name, frozen(label, style.clone(), status)))
    .into()
}

fn frozen<'a>(
    label: &'a str,
    style: impl Fn(&Theme, button::Status) -> button::Style + 'a,
    status: button::Status,
) -> Element<'a, Message> {
    button(text(label).size(font::BAR_SIZE))
        .padding([6, 12])
        .style(move |theme, _| style(theme, status))
        .on_press(Message::Inert)
        .into()
}

fn icon<'a, M: 'a>(symbol: char, size: f32) -> Element<'a, M> {
    text(symbol).font(font::ICONS).size(font::icon(size)).into()
}

fn boxed<'a>(
    content: impl Into<Element<'a, Message>>,
    style: impl Fn(&Theme) -> container::Style + 'a,
) -> Element<'a, Message> {
    container(content).padding([2, 8]).style(style).into()
}

fn small<'a>(line: &'a str) -> text::Text<'a> {
    text(line).size(font::NOTE_SIZE)
}

fn inert<M: 'static>(element: Element<'_, M>) -> Element<'_, Message> {
    element.map(|_| Message::Inert)
}

// Fondamenta

fn swatch<'a>(name: &'a str, color: iced::Color, used: &'a str) -> Element<'a, Message> {
    let [r, g, b, _] = color.into_rgba8();
    let square = container(space())
        .width(96)
        .height(40)
        .style(move |theme: &Theme| container::Style {
            background: Some(color.into()),
            border: border::rounded(6)
                .color(theme.extended_palette().background.strong.color)
                .width(1),
            ..container::Style::default()
        });

    column![
        square,
        small(name).font(font::SEMIBOLD),
        text!("#{r:02x}{g:02x}{b:02x}").size(font::NOTE_SIZE),
        muted(used),
    ]
    .spacing(2)
    .width(96)
    .into()
}

fn colors<'a>(context: Context<'a>) -> Variants<'a> {
    let theme = theme::theme(context.choice);
    let palette = theme.extended_palette();
    let steam = |style: fn(&Theme) -> text::Style| {
        style(&theme).color.unwrap_or(palette.background.base.text)
    };
    let red = style::deck_chip(Some(false))(&theme)
        .text_color
        .unwrap_or(palette.background.base.text);

    [
        ("Sfondo", palette.background.base.color, "finestra"),
        ("Testo", palette.background.base.text, "testo e icone"),
        (
            "Primario",
            palette.primary.base.color,
            "azioni, scheda attiva",
        ),
        (
            "Accento",
            palette.success.base.color,
            "recensioni, sconti, punti",
        ),
        ("Pericolo", palette.danger.base.color, "errori, elimina"),
        ("Avviso", palette.warning.base.color, "Puntata"),
        (
            "Debole",
            palette.background.weak.color,
            "riga scelta, attesa",
        ),
        ("Forte", palette.background.strong.color, "bordi"),
        (
            "Primario debole",
            palette.primary.weak.color,
            "scelta colorata",
        ),
        (
            "Primario forte",
            palette.primary.strong.color,
            "pallino della nota",
        ),
        ("Deck, verde", steam(style::verified), "Steam Deck, gira"),
        ("Deck, giallo", steam(style::playable), "Steam Deck, avviso"),
        ("Deck, rosso", red, "Steam Deck, non gira"),
    ]
    .map(|(name, color, used)| ("", swatch(name, color, used)))
    .into()
}

fn type_sizes<'a>(_: Context<'a>) -> Variants<'a> {
    let line = |size: f32, used: &'static str, font| {
        row![
            text!("{size}").size(font::NOTE_SIZE).width(24),
            text(used).size(size).font(font),
        ]
        .spacing(10)
        .align_y(Center)
    };
    let sizes = column![
        line(font::STAT_SIZE, "Recensioni 92%", font::BOLD),
        line(font::TITLE_SIZE, "Titolo del gioco", font::SEMIBOLD),
        line(font::PRICE_SIZE, "Intestazione, prezzo", font::SEMIBOLD),
        line(font::AMOUNT_SIZE, "19,99€", font::SEMIBOLD),
        line(font::INFO_SIZE, "Descrizione", font::REGULAR),
        line(font::VOTE_SIZE, "Voto", font::REGULAR),
        line(font::BAR_SIZE, "Barra e pulsanti", font::REGULAR),
        line(font::NOTE_SIZE, "Note", font::REGULAR),
    ]
    .spacing(6);
    let weights = column![
        text("Regular").size(font::INFO_SIZE),
        text("SemiBold").size(font::INFO_SIZE).font(font::SEMIBOLD),
        text("Bold").size(font::INFO_SIZE).font(font::BOLD),
    ]
    .spacing(6);

    vec![("", sizes.into()), ("", weights.into())]
}

/// Every symbol of the subset in `fonts/`.
const SYMBOLS: [char; 31] = [
    '\u{E8DC}', '\u{E8DB}', '\u{E866}', '\u{E745}', '\u{E668}', '\u{E14B}', '\u{E15B}', '\u{EA0B}',
    '\u{E8B5}', '\u{F001}', '\u{E5D5}', '\u{E5CD}', '\u{E8B8}', '\u{E853}', '\u{E88E}', '\u{E5CB}',
    '\u{E5CC}', '\u{E5CF}', '\u{E8B6}', '\u{E518}', '\u{E51C}', '\u{E037}', '\u{E034}', '\u{E042}',
    '\u{E050}', '\u{E04F}', '\u{E002}', '\u{F083}', '\u{E86C}', '\u{E3C6}', '\u{E3E0}',
];

fn icons<'a>(_: Context<'a>) -> Variants<'a> {
    SYMBOLS
        .map(|symbol| {
            let code = text!("{:X}", u32::from(symbol)).size(font::NOTE_SIZE);
            let cell = column![icon(symbol, 16.0), code]
                .spacing(2)
                .width(32)
                .align_x(Center);
            ("", cell.into())
        })
        .into()
}

fn spaces<'a>(_: Context<'a>) -> Variants<'a> {
    [2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 32]
        .map(|width| {
            let bar = container(space())
                .width(width)
                .height(24)
                .style(style::badge);
            let cell = column![bar, text!("{width}").size(font::NOTE_SIZE)]
                .spacing(4)
                .align_x(Center);
            ("", cell.into())
        })
        .into()
}

fn radii<'a>(_: Context<'a>) -> Variants<'a> {
    [
        ("2", 2.0),
        ("3", 3.0),
        ("4", 4.0),
        ("6", 6.0),
        ("8", 8.0),
        ("10", 10.0),
        ("12", 12.0),
        ("16", 16.0),
        ("22", 22.0),
        ("pieno", 999.0),
    ]
    .map(|(name, radius)| {
        let square = container(space())
            .width(44)
            .height(44)
            .style(move |theme: &Theme| container::Style {
                background: Some(theme.extended_palette().background.weak.color.into()),
                border: border::rounded(radius)
                    .color(theme.extended_palette().primary.base.color)
                    .width(1),
                ..container::Style::default()
            });
        (name, square.into())
    })
    .into()
}

// Pulsanti

fn primary<'a>(_: Context<'a>) -> Variants<'a> {
    statuses("Continue", style::primary)
}

fn secondary<'a>(_: Context<'a>) -> Variants<'a> {
    statuses("Reset filters", style::secondary)
}

fn danger<'a>(_: Context<'a>) -> Variants<'a> {
    statuses("Delete", style::danger)
}

fn link<'a>(_: Context<'a>) -> Variants<'a> {
    statuses("Get an API key", style::link)
}

fn text_button<'a>(_: Context<'a>) -> Variants<'a> {
    statuses("Read more", style::text_button)
}

fn outlined<'a>(_: Context<'a>) -> Variants<'a> {
    statuses("Open in Steam", style::outlined)
}

fn quiet<'a>(_: Context<'a>) -> Variants<'a> {
    statuses("Reset", style::quiet_action)
}

fn key_buttons<'a>(_: Context<'a>) -> Variants<'a> {
    let mut variants = statuses("Later", style::key_action);
    let button = |press| game::key_button("L", "More like this", font::BAR_SIZE, press);
    variants.push(("con il tasto, passaci sopra", button(Some(Message::Inert))));
    variants.push(("smorzato", button(None)));
    variants
}

fn vote<'a>(_: Context<'a>) -> Variants<'a> {
    let one = |flashed, press| {
        game::vote_button(
            "1",
            game::PICKS[0].1,
            game::tip(game::PICKS[0].1, 2.0, 2.0),
            true,
            Length::Fixed(150.0),
            press,
            flashed,
        )
    };
    let group = |element| {
        container(element)
            .height(game::VOTE_HEIGHT)
            .padding(1)
            .style(style::vote_group)
            .into()
    };
    let frozen = |status| {
        let style = style::vote(false, style::Segment::Alone);
        button(small("Would try").font(font::SEMIBOLD).center())
            .width(150)
            .height(Fill)
            .style(move |theme, _| style(theme, status))
            .on_press(Message::Inert)
            .into()
    };

    vec![
        ("passaci sopra", group(one(false, Some(Message::Inert)))),
        ("appena scelto", group(one(true, Some(Message::Inert)))),
        ("disabilitato", group(one(false, None))),
        ("hover", group(frozen(button::Status::Hovered))),
        ("premuto", group(frozen(button::Status::Pressed))),
    ]
}

fn vote_row<'a>(context: Context<'a>) -> Variants<'a> {
    let row = |played: bool| {
        let button = |key, pick| {
            game::vote_button(
                key,
                pick,
                game::tip(pick, 2.0, 2.0),
                true,
                Length::Fixed(150.0),
                Some(Message::Inert),
                false,
            )
        };
        let note = context.gallery.note.note(
            Current {
                text: None,
                waits: false,
            },
            Some(Message::Inert),
            |_| Message::Inert,
        );
        let save = game::save_button(false, Some(Message::Inert));
        game::vote_buttons(button, played, Some(save), Some(note))
    };

    vec![
        ("nella pagina del gioco", row(false).wrap().into()),
        ("con Played", row(true).wrap().into()),
    ]
}

fn segments<'a>(_: Context<'a>) -> Variants<'a> {
    let group = |chosen: usize| {
        let choices = ["Released", "Upcoming"]
            .into_iter()
            .enumerate()
            .map(|(index, label)| (label, index == chosen, Message::Inert))
            .collect();
        container(game::segmented(choices))
            .height(game::VOTE_HEIGHT)
            .width(220)
            .into()
    };

    vec![
        ("il primo scelto", group(0)),
        ("il secondo scelto", group(1)),
    ]
}

fn refine_modes<'a>(_: Context<'a>) -> Variants<'a> {
    let mode = |chosen: bool, status| {
        let title = text("Play")
            .size(font::BAR_SIZE)
            .font(font::SEMIBOLD)
            .style(style::refine_mode_title(chosen));
        let card = column![title, muted("Games you own and haven't really played")].spacing(2);
        button(card)
            .width(300)
            .padding([8, 10])
            .style(move |theme, _| style::refine_mode(chosen)(theme, status))
            .on_press(Message::Inert)
            .into()
    };

    vec![
        ("scelta", mode(true, button::Status::Active)),
        ("non scelta", mode(false, button::Status::Active)),
        ("hover", mode(false, button::Status::Hovered)),
    ]
}

fn tabs<'a>(context: Context<'a>) -> Variants<'a> {
    let bar = |page| {
        let tabs = row![
            inert(context.app.tab("Discover", Page::Discover)),
            inert(context.app.tab("Library", page)),
        ]
        .spacing(20);
        container(tabs).height(40).into()
    };

    vec![("attiva quella della pagina aperta", bar(Page::Library))]
}

fn column_headings<'a>(_: Context<'a>) -> Variants<'a> {
    statuses("Price ↓", style::column_heading)
}

fn arrows<'a>(_: Context<'a>) -> Variants<'a> {
    let arrows = row![
        inert(media::arrow(media::LEFT, showcase::Message::ToggleAbout)),
        inert(media::arrow(media::RIGHT, showcase::Message::ToggleAbout)),
    ]
    .spacing(8);

    vec![("passaci sopra", arrows.into())]
}

fn closing<'a>(_: Context<'a>) -> Variants<'a> {
    let close = |status| {
        button(icon('\u{E5CD}', 14.0))
            .padding(6)
            .style(move |theme, _| style::sheet_close(theme, status))
            .on_press(Message::Inert)
            .into()
    };

    vec![
        ("normale", close(button::Status::Active)),
        ("hover", close(button::Status::Hovered)),
    ]
}

fn window_buttons<'a>(_: Context<'a>) -> Variants<'a> {
    let buttons = row![
        inert(app::frame::window_button(
            '\u{E15B}',
            app::frame::WindowAction::Minimize
        )),
        inert(app::frame::window_button(
            '\u{E3C6}',
            app::frame::WindowAction::ToggleMaximize
        )),
        inert(app::frame::window_button(
            '\u{E5CD}',
            app::frame::WindowAction::Close
        )),
    ];
    let hovered = |style: fn(&Theme, button::Status) -> button::Style| {
        button(container(icon('\u{E5CD}', 14.0)).center(Fill))
            .width(46)
            .height(Fill)
            .padding(0)
            .style(move |theme, _| style(theme, button::Status::Hovered))
            .on_press(Message::Inert)
    };

    vec![
        ("passaci sopra", container(buttons).height(40).into()),
        (
            "hover",
            container(hovered(style::window_button)).height(40).into(),
        ),
        (
            "hover, chiudi",
            container(hovered(style::close_button)).height(40).into(),
        ),
    ]
}

// Chip e segni

fn filter_chips<'a>(_: Context<'a>) -> Variants<'a> {
    [
        ("spento", style::Chip::Off, button::Status::Active),
        ("hover", style::Chip::Off, button::Status::Hovered),
        ("solo questi", style::Chip::Only, button::Status::Active),
        ("nascosti", style::Chip::Hide, button::Status::Active),
    ]
    .map(|(name, state, status)| {
        let chip = button(small("Roguelike"))
            .padding([3, 10])
            .style(move |theme, _| style::filter_chip(state)(theme, status))
            .on_press(Message::Inert);
        (name, chip.into())
    })
    .into()
}

fn plain_chips<'a>(_: Context<'a>) -> Variants<'a> {
    let chip = |status| {
        button(small("Spoiler"))
            .padding([2, 10])
            .style(move |theme, _| style::chip(theme, status))
            .on_press(Message::Inert)
            .into()
    };

    vec![
        ("normale", chip(button::Status::Active)),
        ("hover", chip(button::Status::Hovered)),
    ]
}

fn choice<'a>(
    label: &'a str,
    style: impl Fn(&Theme, button::Status) -> button::Style + 'a,
) -> Element<'a, Message> {
    button(small(label))
        .padding([3, 10])
        .style(style)
        .on_press(Message::Inert)
        .into()
}

fn choices<'a>(_: Context<'a>) -> Variants<'a> {
    vec![
        ("scelta", choice("Positive", style::choice(true))),
        ("non scelta", choice("All", style::choice(false))),
        (
            "primario",
            choice("Auto", style::tinted(style::Tone::Primary, true)),
        ),
        (
            "accento",
            choice("More", style::tinted(style::Tone::Success, true)),
        ),
        (
            "avviso",
            choice("Less", style::tinted(style::Tone::Warning, true)),
        ),
        (
            "pericolo",
            choice("Never", style::tinted(style::Tone::Danger, true)),
        ),
        (
            "non scelta, colorata",
            choice("Never", style::tinted(style::Tone::Danger, false)),
        ),
    ]
}

fn tags<'a>(_: Context<'a>) -> Variants<'a> {
    vec![
        ("normale", inert(showcase::chip("Co-op", style::tag))),
        (
            "testo lungo",
            inert(showcase::chip(
                "Choose Your Own Adventure with Multiple Endings",
                style::tag,
            )),
        ),
    ]
}

fn discounts<'a>(_: Context<'a>) -> Variants<'a> {
    vec![
        ("", game::discount_badge(20)),
        ("il più alto", game::discount_badge(95)),
        ("in una riga", game_list::out_now()),
    ]
}

fn bet<'a>(_: Context<'a>) -> Variants<'a> {
    vec![("", game::bet_label())]
}

fn deck<'a>(_: Context<'a>) -> Variants<'a> {
    [
        ("gira", Some(true)),
        ("non gira", Some(false)),
        ("non si sa", None),
    ]
    .map(|(name, runs)| {
        (
            name,
            inert(showcase::chip("Steam Deck ↗", style::deck_chip(runs))),
        )
    })
    .into()
}

fn keycaps<'a>(_: Context<'a>) -> Variants<'a> {
    let flashed = container(small("1"))
        .center_x(20)
        .center_y(20)
        .style(style::keycap(true));

    vec![
        ("accanto alle azioni", game::keycap("D").into()),
        ("lungo", game::keycap("Space").into()),
        ("appena usato", flashed.into()),
        ("smorzato", inert(search::keycap("Esc"))),
    ]
}

fn badges<'a>(_: Context<'a>) -> Variants<'a> {
    let dotted = |badge: fn(&Theme) -> container::Style| {
        let button = app::bar_icon('\u{E5D5}', None);
        container(inert(app::badged(button, badge)))
            .height(40)
            .into()
    };

    vec![
        ("nuova versione", dotted(style::badge)),
        ("aggiornamento", dotted(style::primary_badge)),
    ]
}

fn dots<'a>(context: Context<'a>) -> Variants<'a> {
    let note = |waits| {
        context.gallery.note.note(
            Current {
                text: Some("Try it after Christmas"),
                waits,
            },
            Some(Message::Inert),
            |_| Message::Inert,
        )
    };

    vec![
        ("nota in attesa", note(true)),
        ("nota salvata", note(false)),
    ]
}

fn automatic<'a>(_: Context<'a>) -> Variants<'a> {
    vec![("", screen::automatic_mark())]
}

// Campi

fn field_variants<'a>(
    value: &'a str,
    placeholder: &'a str,
    style: fn(&Theme, text_input::Status) -> text_input::Style,
    statuses: &[(&'static str, text_input::Status)],
) -> Variants<'a> {
    statuses
        .iter()
        .map(|&(name, status)| {
            let field = text_input(placeholder, value)
                .on_input(|_| Message::Inert)
                .style(move |theme, _| style(theme, status))
                .padding(8)
                .size(font::BAR_SIZE)
                .width(180);
            (name, field.into())
        })
        .collect()
}

const FIELD_STATUSES: [(&str, text_input::Status); 4] = [
    ("normale", text_input::Status::Active),
    ("hover", text_input::Status::Hovered),
    ("attivo", text_input::Status::Focused { is_hovered: false }),
    ("disabilitato", text_input::Status::Disabled),
];

fn fields<'a>(_: Context<'a>) -> Variants<'a> {
    let mut variants = field_variants("", "API key", style::field, &FIELD_STATUSES);
    variants.extend(field_variants(
        "A very long value that does not fit in the field at all",
        "",
        style::field,
        &[("testo lungo", text_input::Status::Active)],
    ));
    variants
}

fn wrong_fields<'a>(_: Context<'a>) -> Variants<'a> {
    let mut variants = field_variants(
        "1234",
        "",
        style::wrong_field,
        &[
            ("errore", text_input::Status::Active),
            (
                "errore, attivo",
                text_input::Status::Focused { is_hovered: false },
            ),
        ],
    );
    let line = small("Steam rejected the key").style(style::accent);
    variants.push(("con la riga sotto", line.into()));
    variants
}

fn search_fields<'a>(_: Context<'a>) -> Variants<'a> {
    let field = |value: &'a str| {
        let input = text_input("Search games", value)
            .on_input(|_| Message::Inert)
            .style(style::bare_field)
            .size(font::INFO_SIZE)
            .width(180);
        container(
            row![icon(search::LENS, 14.0), input]
                .spacing(8)
                .align_y(Center),
        )
        .padding(10)
        .style(style::popup)
        .into()
    };

    vec![("vuota", field("")), ("scritta", field("hollow"))]
}

fn editor<'a>(context: Context<'a>) -> Variants<'a> {
    let field = |content: &'a text_editor::Content| {
        let editor = text_editor(content)
            .placeholder("Note")
            .on_action(|_| Message::Inert)
            .style(style::bare_editor)
            .size(font::NOTE_SIZE)
            .height(64);
        container(editor).width(240).style(style::popup).into()
    };

    vec![("clicca per scriverci", field(&context.gallery.note_text))]
}

fn dropdowns<'a>(_: Context<'a>) -> Variants<'a> {
    const ORDERS: [&str; 3] = ["Most helpful", "Most recent", "Funny"];
    let list = |status: Option<pick_list::Status>| {
        pick_list(ORDERS, Some(ORDERS[0]), |_| Message::Inert)
            .style(move |theme, live| style::dropdown(theme, status.unwrap_or(live)))
            .menu_style(style::menu)
            .text_size(font::NOTE_SIZE)
            .into()
    };

    vec![
        ("clicca per aprirlo", list(None)),
        ("hover", list(Some(pick_list::Status::Hovered))),
        (
            "aperto",
            list(Some(pick_list::Status::Opened { is_hovered: false })),
        ),
    ]
}

fn switches<'a>(_: Context<'a>) -> Variants<'a> {
    use toggler::Status::{Active, Disabled, Hovered};

    [
        ("spento", Active { is_toggled: false }),
        ("acceso", Active { is_toggled: true }),
        ("hover", Hovered { is_toggled: false }),
        ("hover, acceso", Hovered { is_toggled: true }),
        ("disabilitato", Disabled { is_toggled: false }),
    ]
    .map(|(name, status)| {
        let on = matches!(
            status,
            Active { is_toggled: true } | Hovered { is_toggled: true }
        );
        let switch = toggler(on)
            .on_toggle(|_| Message::Inert)
            .style(move |theme, _| style::switch(theme, status));
        (name, switch.into())
    })
    .into()
}

fn sliders<'a>(_: Context<'a>) -> Variants<'a> {
    let bar = |style: fn(&Theme, slider::Status) -> slider::Style, status| {
        slider(0.0..=100.0, 40.0, |_| Message::Inert)
            .style(move |theme, _| style(theme, status))
            .width(160)
            .into()
    };

    vec![
        ("Sfoglia", bar(style::scrubber, slider::Status::Active)),
        (
            "Sfoglia, hover",
            bar(style::scrubber, slider::Status::Hovered),
        ),
        (
            "trailer",
            bar(style::video_position, slider::Status::Active),
        ),
    ]
}

// Contenitori

fn windows<'a>(_: Context<'a>) -> Variants<'a> {
    let dialog = column![
        text("Delete this list?").size(font::INFO_SIZE),
        row![
            button(small("Delete"))
                .style(style::danger)
                .on_press(Message::Inert),
            button(small("Cancel"))
                .style(style::text_button)
                .on_press(Message::Inert),
        ]
        .spacing(8),
    ]
    .spacing(12);

    vec![(
        "conferme, menu, popup",
        container(dialog).padding(16).style(style::popup).into(),
    )]
}

fn cards<'a>(_: Context<'a>) -> Variants<'a> {
    let card = container(small("A card of Profile"))
        .padding(16)
        .width(200)
        .style(style::card);

    vec![("", card.into())]
}

fn review<'a>(_: Context<'a>) -> Variants<'a> {
    let quote = container(small("“Just one more run.”"))
        .padding(10)
        .width(Fill)
        .style(style::review_quote);
    let body = "The combat stays good after a hundred hours, and every run tells a little more \
                of the story.";
    let card = container(column![small(body), quote].spacing(10))
        .padding(14)
        .width(300)
        .style(style::review_card);

    vec![("con testo lungo e citazione", card.into())]
}

fn verdicts<'a>(_: Context<'a>) -> Variants<'a> {
    let verdict = |recommended: bool| {
        let thumb = match recommended {
            true => font::THUMB_UP,
            false => font::THUMB_DOWN,
        };
        let line = small(format::verdict(recommended)).font(font::SEMIBOLD);
        container(row![icon(thumb, 11.0), line].spacing(6).align_y(Center))
            .padding([3, 10])
            .style(style::review_verdict(recommended))
            .into()
    };

    vec![("sì", verdict(true)), ("no", verdict(false))]
}

fn drop_zones<'a>(_: Context<'a>) -> Variants<'a> {
    let zone = |hovering| {
        container(small("Drop catalog.sqlite here"))
            .center_x(200)
            .center_y(80)
            .style(style::drop_zone(hovering))
            .into()
    };

    vec![("normale", zone(false)), ("file sopra", zone(true))]
}

fn toasts<'a>(context: Context<'a>) -> Variants<'a> {
    let held = |toasts: &'a Toasts| {
        let toast = toasts.view(Message::Inert);
        container(toast.unwrap_or_else(|| space().into()))
            .width(230)
            .height(70)
            .into()
    };

    vec![
        ("con Undo", held(&context.gallery.undo)),
        ("con icona", held(&context.gallery.saved)),
    ]
}

fn tooltips<'a>(_: Context<'a>) -> Variants<'a> {
    let tip = |line: &'a str| boxed(small(line), style::popup);

    vec![
        ("passaci sopra", game::tipped_key("Space", "Skip for now")),
        ("aperto", tip("Skip for now")),
        (
            "testo lungo",
            tip("Counts in your taste after 2 hours of play"),
        ),
    ]
}

fn veils<'a>(context: Context<'a>) -> Variants<'a> {
    let veiled = |style: fn(&Theme) -> container::Style| {
        let picture = image(context.gallery.handle.clone()).width(184).height(88);
        let veil = container(small("19,99€").font(font::SEMIBOLD))
            .center(Fill)
            .style(style);
        container(stack![picture, veil]).width(184).into()
    };

    vec![
        ("velo", veiled(style::veil)),
        ("velo dei fogli", veiled(style::frosted_veil)),
    ]
}

// Il gioco

fn titles<'a>(_: Context<'a>) -> Variants<'a> {
    let long = "The Extraordinary Voyage of the Lighthouse Keeper: Complete Definitive Edition";

    vec![
        ("in Discover", game::title("Hollow Harbor")),
        (
            "nella pagina di un gioco",
            game::detail_title("Hollow Harbor"),
        ),
        (
            "testo lungo",
            container(game::title(long)).width(360).into(),
        ),
    ]
}

fn bet_titles<'a>(_: Context<'a>) -> Variants<'a> {
    vec![("", game::named(game::title("Hollow Harbor"), Some(10)))]
}

fn price(discount: Option<u8>) -> Price {
    Price {
        original_cents: 1999,
        discount: discount.map(|percent| Discount {
            percent,
            final_cents: 1999 * u32::from(100 - percent) / 100,
            end: None,
        }),
    }
}

fn prices<'a>(context: Context<'a>) -> Variants<'a> {
    let currency = &context.gallery.currency;

    vec![
        ("pieno", game::price_row(&price(None), currency, 4.0)),
        ("scontato", game::price_row(&price(Some(40)), currency, 4.0)),
    ]
}

fn figures<'a>(context: Context<'a>) -> Variants<'a> {
    let currency = &context.gallery.currency;
    let reviews = Reviews {
        total: 12_480,
        positive: 11_482,
    };
    let figures = |reviews: Option<&Reviews>, price: Option<Option<&Price>>| {
        let reviews = reviews.map(|reviews| (reviews, Message::Inert));
        container(game::detail_figures(reviews, price, currency))
            .width(300)
            .into()
    };
    let full = price(Some(40));

    vec![
        ("con lo sconto", figures(Some(&reviews), Some(Some(&full)))),
        ("senza prezzo", figures(Some(&reviews), Some(None))),
        ("senza recensioni", figures(None, Some(Some(&full)))),
    ]
}

fn review_figures<'a>(_: Context<'a>) -> Variants<'a> {
    let reviews = |total, positive| Reviews { total, positive };

    vec![
        ("", game::reviews(&reviews(12_480, 11_482), None::<Message>)),
        (
            "che aprono il foglio",
            game::reviews(&reviews(12_480, 11_482), Some(Message::Inert)),
        ),
        ("nessuna", game::reviews(&reviews(0, 0), None::<Message>)),
    ]
}

fn release<'a>(_: Context<'a>) -> Variants<'a> {
    vec![
        ("con il giorno", game::coming("Coming 12 March".to_string())),
        ("senza data", game::coming("Coming soon".to_string())),
    ]
}

fn list_rows<'a>(context: Context<'a>) -> Variants<'a> {
    let line = |name: &str, current: bool, status, picture: &'a Picture| {
        let row = row![
            game_list::row_picture(Some(picture)),
            game_list::row_name(None, name),
            game_list::row_price(Some(price(Some(40))), None, &context.gallery.currency),
        ]
        .spacing(10)
        .align_y(Center);
        button(row)
            .width(340)
            .height(game_list::ROW_HEIGHT)
            .style(move |theme, _| style::list_row(current)(theme, status))
            .on_press(Message::Inert)
            .into()
    };
    let picture = &context.gallery.picture;
    let active = button::Status::Active;

    vec![
        ("normale", line("Hollow Harbor", false, active, picture)),
        (
            "hover",
            line("Hollow Harbor", false, button::Status::Hovered, picture),
        ),
        ("scelta", line("Hollow Harbor", true, active, picture)),
        (
            "testo lungo, immagine in arrivo",
            line(
                "The Extraordinary Voyage of the Lighthouse Keeper: Complete Definitive Edition",
                false,
                active,
                &context.gallery.loading,
            ),
        ),
    ]
}

fn links<'a>(_: Context<'a>) -> Variants<'a> {
    vec![
        (
            "nella pagina di un gioco",
            game::links(|_| Some(Message::Inert)),
        ),
        (
            "smorzati",
            game::link_buttons(&game::Link::ALL, font::NOTE_SIZE, |_| None::<Message>).into(),
        ),
    ]
}

fn save_and_note<'a>(context: Context<'a>) -> Variants<'a> {
    let note = |text, press| {
        context
            .gallery
            .note
            .note(Current { text, waits: false }, press, |_| Message::Inert)
    };

    vec![
        ("da salvare", game::save_button(false, Some(Message::Inert))),
        ("salvato", game::save_button(true, Some(Message::Inert))),
        ("disabilitato", game::save_button(false, None)),
        ("senza nota", note(None, Some(Message::Inert))),
        ("con la nota", note(Some("Co-op"), Some(Message::Inert))),
    ]
}

fn played<'a>(_: Context<'a>) -> Variants<'a> {
    let press = || Some(Message::Inert);

    vec![
        (
            "in Refine",
            game::backlog_buttons(true, press(), press(), press())
                .wrap()
                .into(),
        ),
        ("dal popup", game::open_in_steam_button(press())),
        (
            "disabilitati",
            game::backlog_buttons(true, None::<Message>, None, None)
                .wrap()
                .into(),
        ),
    ]
}

// Misure e attese

fn bars<'a>(_: Context<'a>) -> Variants<'a> {
    let bar = |value: f32, style: fn(&Theme) -> progress_bar::Style| {
        progress_bar(0.0..=100.0, value)
            .length(160)
            .girth(6)
            .style(style)
            .into()
    };

    vec![
        ("10%", bar(10.0, style::meter)),
        ("60%", bar(60.0, style::meter)),
        ("accento", bar(60.0, style::accent_meter)),
        ("smorzata", bar(60.0, style::quiet_meter)),
        (
            "sulle copertine",
            container(bar(60.0, style::weight_bar))
                .padding(8)
                .style(style::capsule_strip)
                .into(),
        ),
        (
            "con il conto",
            inert(profile::label_bar("Would try", 7, 10)),
        ),
    ]
}

fn rings<'a>(_: Context<'a>) -> Variants<'a> {
    [("10%", 0.1), ("60%", 0.6), ("98%", 0.98)]
        .map(|(name, filled)| (name, ring::ring(ring::Ring(filled), 24.0)))
        .into()
}

fn steps<'a>(_: Context<'a>) -> Variants<'a> {
    use setup::StepState::{Current, Done, Next};

    let line = |reached| {
        container(space())
            .width(24)
            .height(2)
            .style(style::step_line(reached))
    };
    let steps = row![
        inert(setup::dot(Done)),
        line(true),
        inert(setup::dot(Current)),
        line(false),
        inert(setup::dot(Next)),
    ]
    .spacing(8)
    .align_y(Center);

    vec![("fatto, in corso, da fare", steps.into())]
}

fn skeletons<'a>(_: Context<'a>) -> Variants<'a> {
    let bone = |width: f32, height: f32| {
        container(space())
            .width(width)
            .height(height)
            .style(style::skeleton)
    };
    let card = column![bone(230.0, 108.0), bone(180.0, 26.0), bone(130.0, 14.0)].spacing(10);

    vec![("mentre arriva il gioco", card.into())]
}

fn spinners<'a>(context: Context<'a>) -> Variants<'a> {
    let spinner = container(video::spinner(context.gallery.since))
        .center_x(64)
        .center_y(64);

    vec![("", spinner.into())]
}

fn pictures<'a>(context: Context<'a>) -> Variants<'a> {
    let framed = |picture| inert(media::framed(Some(picture), 184.0, 88.0, 1.0));

    vec![
        ("pronta", framed(&context.gallery.picture)),
        ("in arrivo", framed(&context.gallery.loading)),
        ("mancante", framed(&context.gallery.failed)),
    ]
}

macro_rules! pieces {
    ($($family:literal => { $($name:literal, $function:literal, $used:literal, $variants:ident;)+ })+) => {
        [$($(Piece {
            family: $family,
            name: $name,
            function: $function,
            used: $used,
            variants: $variants,
        },)+)+]
    };
}

pub(crate) const PIECES: &[Piece] = &pieces! {
    "Fondamenta" => {
        "Colori", "app::theme, style", "Tema chiaro e scuro, con l'uso di ogni colore", colors;
        "Testo", "font", "Atkinson Hyperlegible Next, Regular, SemiBold e Bold", type_sizes;
        "Icone", "font::ICONS", "Material Symbols, solo quelle usate dall'app", icons;
        "Spazi", "spacing, padding", "Contati il 24 dicembre 2026; il più comune è 8", spaces;
        "Raggi", "border::radius", "Contati il 24 dicembre 2026; i più comuni sono 6 e 8", radii;
    }
    "Pulsanti" => {
        "Primario", "style::primary", "Setup, finestre di conferma, nuova versione", primary;
        "Secondario", "style::secondary", "Filtri, liste vuote, Settings", secondary;
        "Pericolo", "style::danger", "Elimina una lista o una famiglia", danger;
        "Link", "style::link", "Setup, Settings, fogli", link;
        "Di testo", "style::text_button", "Recensioni, finestre di conferma", text_button;
        "Con bordo", "style::outlined", "Azioni nella pagina del gioco", outlined;
        "Discreto", "style::quiet_action", "Accanto ai filtri e alle liste", quiet;
        "Con il tasto", "game::key_button", "Azioni con una scorciatoia", key_buttons;
        "Voto", "game::vote_button", "Discover, Votes e pagina del gioco", vote;
        "Gruppo di voti", "game::vote_buttons", "Barra dei voti", vote_row;
        "A segmenti", "game::segmented", "Released e Upcoming, liste di Votes, Play e Buy", segments;
        "Modalità di Refine", "style::refine_mode", "Barra laterale di Refine", refine_modes;
        "Scheda della barra", "App::tab", "Barra in alto", tabs;
        "Intestazione di colonna", "style::column_heading", "Sfoglia", column_headings;
        "Frecce", "media::arrow", "Galleria delle immagini", arrows;
        "Chiusura", "style::sheet_close", "Fogli e pagina di un gioco", closing;
        "Della finestra", "app::window_button", "Angolo in alto a destra", window_buttons;
    }
    "Chip e segni" => {
        "Chip dei filtri", "style::filter_chip", "Filtri, Sfoglia, More like this", filter_chips;
        "Chip semplice", "style::chip", "Spoiler, tag dei filtri, popup di Library", plain_chips;
        "Scelta colorata", "style::choice, style::tinted", "Recensioni, popup di Library", choices;
        "Tag", "showcase::chip", "Features", tags;
        "Sconto", "game::discount_badge", "Prezzo, righe di lista", discounts;
        "Puntata", "game::bet_label", "Discover", bet;
        "Steam Deck", "style::deck_chip", "Features", deck;
        "Tasto", "game::keycap", "Accanto alle azioni, ricerca", keycaps;
        "Badge", "app::badged", "Icone della barra", badges;
        "Pallino", "note_menu::note", "Note in attesa di essere salvata", dots;
        "Segno dell'automatico", "screen::automatic_mark", "Profile, popup di Library", automatic;
    }
    "Campi" => {
        "Campo di testo", "style::field", "Setup, Settings, recensioni", fields;
        "Campo con errore", "style::wrong_field", "Chiave nel setup", wrong_fields;
        "Ricerca", "style::bare_field", "Ricerca sopra le pagine", search_fields;
        "Editor della nota", "style::bare_editor", "Menu di Note", editor;
        "Menu a tendina", "style::dropdown, style::menu", "Settings, filtri, recensioni", dropdowns;
        "Interruttore", "style::switch", "Settings, setup", switches;
        "Cursore", "style::scrubber, style::video_position", "Sfoglia, trailer", sliders;
    }
    "Contenitori" => {
        "Finestra", "style::popup", "Conferme, menu, popup", windows;
        "Card", "style::card", "Profile, Settings", cards;
        "Card di una recensione", "style::review_card, review_quote", "Foglio Reviews", review;
        "Verdetto", "style::review_verdict", "Foglio Reviews", verdicts;
        "Zona di rilascio", "style::drop_zone", "Setup, Settings", drop_zones;
        "Avviso", "screen::Toasts", "In basso, sopra le pagine", toasts;
        "Tooltip", "game::tipped_key, style::popup", "Icone, tasti, voti", tooltips;
        "Veli", "style::veil, style::frosted_veil", "Sotto finestre e fogli", veils;
    }
    "Il gioco" => {
        "Titolo", "game::title, game::detail_title", "Discover, pagina del gioco", titles;
        "Titolo con Puntata", "game::named", "Discover", bet_titles;
        "Prezzo", "game::price_row", "Discover, pagina del gioco", prices;
        "Cifre", "game::detail_figures", "Pagina di un gioco", figures;
        "Recensioni", "game::reviews", "Discover", review_figures;
        "Data d'uscita", "game::coming", "Giochi in arrivo", release;
        "Riga di lista", "game_list", "Refine, Votes e ricerca", list_rows;
        "Link ai negozi", "game::links", "Sotto le immagini", links;
        "Save e Note", "game::save_button, note_menu::note", "Accanto ai voti", save_and_note;
        "Già giocato", "game::backlog_buttons", "Refine, pagina di un gioco", played;
    }
    "Misure e attese" => {
        "Barre", "style::meter e simili", "Setup, aggiornamento, Profile, Library", bars;
        "Anello", "ring::ring", "Aggiornamento nella barra", rings;
        "Passi del setup", "setup::dot", "Setup", steps;
        "Scheletro", "style::skeleton", "Discover che carica", skeletons;
        "Rotella del video", "video::spinner", "Trailer in arrivo", spinners;
        "Immagine", "media::framed", "Galleria delle immagini", pictures;
    }
};

pub(crate) const SEEN_IN_STATES: &[Seen] = &{
    const fn seen(name: &'static str, group: &'static str, state: &'static str) -> Seen {
        Seen { name, group, state }
    }

    [
        seen("Copertine di Library", "Library", "Molti giochi"),
        seen("Popup di Library", "Library", "Popup di un gioco"),
        seen("Card di una famiglia", "Profile", "Molti voti e famiglie"),
        seen(
            "Editor di una famiglia",
            "Profile",
            "Editor di una famiglia",
        ),
        seen("Pannello dei filtri", "Discover", "Filtri aperti"),
        seen("Menu di Save", "Discover", "Menu di Save aperto"),
        seen("Menu di Note", "Discover", "Menu di Note aperto"),
        seen("Fogli del gioco", "Discover", "Foglio Reviews"),
        seen("Striscia delle immagini", "Discover", "Gioco pronto"),
        seen("Barra del trailer", "Discover", "Trailer in riproduzione"),
        seen("Riga e cursore di Sfoglia", "Sopra le pagine", "Sfoglia"),
        seen("Righe di Settings", "Settings", "Pagina intera"),
        seen("Pagine del setup", "Primo avvio", "Benvenuto"),
        seen("Barra dell'app", "Discover", "Gioco pronto"),
        seen(
            "Popup dell'account",
            "Sopra le pagine",
            "Popup dell'account",
        ),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_data::alone;

    #[test]
    fn every_piece_of_the_gallery_is_built_in_light_and_dark() {
        if !alone("studio_gallery::tests::every_piece_of_the_gallery_is_built_in_light_and_dark") {
            return;
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let _runtime = runtime.enter();
        let (app, _) = App::new(None, false);
        let (gallery, _) = Gallery::new();

        for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
            let context = Context {
                gallery: &gallery,
                app: &app,
                choice,
            };
            for piece in PIECES {
                assert!(!(piece.variants)(context).is_empty(), "{}", piece.name);
            }
        }
        let _ = gallery.view(&app);
    }

    #[test]
    fn every_link_of_the_gallery_opens_a_state() {
        for seen in SEEN_IN_STATES {
            assert!(state_of(seen).is_some(), "{}", seen.name);
        }
    }

    #[test]
    fn no_two_pieces_scroll_to_the_same_place() {
        let mut names: Vec<_> = PIECES.iter().map(|piece| piece.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PIECES.len());
    }
}
