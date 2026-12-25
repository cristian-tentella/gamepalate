mod about;
mod deck;
mod descriptions;
pub(crate) mod images;
mod loops;
pub(crate) mod media;
pub(crate) mod pages;
mod review_sheet;
mod reviews;
mod sight;
mod tags;
pub(crate) mod trailers;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gamepalate_app::{
    AppId, Block, GameDetails, GameTagsView, Gamepalate, PlaytimeBand, TrailerPlace,
    reviews::{ReviewPage, ReviewQuery},
};
use iced::{
    Center, ContentFit, Element, Fill, Shrink, Subscription, Task, padding,
    widget::{
        Id, button, column, container, image, mouse_area, opaque, operation, row, scrollable,
        scrollable::{AbsoluteOffset, RelativeOffset},
        space, stack, text, tooltip,
    },
    window,
};

use self::{
    descriptions::{Description, Descriptions},
    images::{Images, Picture},
    loops::Loops,
    media::Item,
    pages::{Page, Pages},
    reviews::{Request, ReviewLists},
    trailers::{Due, Trailers},
};
use super::game;
use crate::{
    app::{
        PAGE_TOP,
        backdrop::{self, Blurred},
    },
    font, format, style, video,
};
use media::next_index;
pub use media::{SCREENSHOT_WIDTH, Thumbnails, max_screenshot_width, screenshot_width};
pub(super) use tags::tags_body;

pub const AHEAD: usize = 5;
pub const BEHIND: usize = 5;
const DETAILS_AHEAD: usize = 3;
const SHEET: Id = Id::new("showcase-sheet");
pub(super) const SCROLL_STEP: f32 = 60.0;
const PLAY: char = '\u{E037}';
const MEASURE: f32 = 680.0;
const BODY_SIZE: f32 = 16.0;
const SHEET_INSET: f32 = 40.0;
const SHEET_MARGIN: f32 = 32.0;
// About a space at the size of the notes, between two tags.
const TAG_SPACING: f32 = 4.0;
const BAND_ICON_GAP: f32 = 3.0;
// Between two lines of small text that go together, and the lines of the tags when they wrap.
pub const LINE_SPACING: f32 = 4.0;
const CLOSE_SIZE: f32 = 32.0;
const TITLE_SIZE: f32 = 16.0;
const CLOSE: char = '\u{E5CD}';
/// The pause in typing the hours before the reviews are asked again.
const HOURS_PAUSE: Duration = Duration::from_millis(500);

pub struct Showcase {
    gamepalate: Arc<Gamepalate>,
    images: Images,
    pub(crate) pages: Pages,
    descriptions: Descriptions,
    reviews: ReviewLists,
    spoilers: HashSet<(String, usize)>,
    expanded: HashSet<String>,
    hours_typed: String,
    has_reviews: bool,
    extras: Images,
    /// The index of the item of the gallery shown, in the order `place` gives.
    pub(crate) item: usize,
    place: TrailerPlace,
    last_screenshot: Option<String>,
    pub(crate) shown: Option<AppId>,
    browsing: bool,
    zoomed: bool,
    pub(crate) popups: Popups,
    tags: Option<GameTagsView>,
    hovered: bool,
    originals: HashMap<String, Picture>,
    thumbnails: HashMap<String, Picture>,
    pub(crate) trailers: Trailers,
    loops: Loops,
    /// The rows of thumbnails under the gallery and under the zoom, with how far each is scrolled.
    row_ids: [Id; 2],
    row_scroll: [Option<scrollable::Viewport>; 2],
    /// How high the thumbnails under the gallery are on this screen.
    thumbnails_size: Thumbnails,
    /// A new Game came: the rows go back to their start, wherever they were scrolled.
    rewind_rows: bool,
}

/// For the design tools, whose states check that the pictures are missing.
#[cfg(feature = "studio")]
impl Showcase {
    pub(crate) fn picture_failed(&self, url: &str) -> bool {
        matches!(self.images.get(url), Some(images::Picture::Failed))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Original,
    Thumbnail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Popup {
    About,
    Tags,
    Reviews,
    Features,
}

impl Popup {
    fn label(self) -> &'static str {
        match self {
            Popup::About => "Description",
            Popup::Tags => "Tags",
            Popup::Reviews => "Reviews",
            Popup::Features => "Features",
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Popups {
    pub(crate) open: Option<Popup>,
    /// Waiting for the blurred picture of the page, taken before the sheet covers it.
    opening: Option<Popup>,
    backdrop: Option<image::Handle>,
    all_tags: bool,
}

impl Popups {
    /// True when the sheet needs a picture of the page first. Going from one sheet to another
    /// keeps the picture of the first.
    fn toggle(&mut self, popup: Popup, allowed: bool) -> bool {
        if !allowed {
            return false;
        }
        if self.open.is_some() {
            if self.open == Some(popup) {
                self.close();
            } else {
                self.open = Some(popup);
            }
            return false;
        }
        if self.opening == Some(popup) {
            self.opening = None;
            return false;
        }
        let asked = self.opening.is_some();
        self.opening = Some(popup);
        !asked
    }

    /// The picture has come, or there is none: the sheet waiting for it shows up.
    fn pictured(&mut self, backdrop: Option<image::Handle>) {
        if let Some(popup) = self.opening.take() {
            self.open = Some(popup);
            self.backdrop = backdrop;
        }
    }

    fn close(&mut self) {
        self.open = None;
        self.opening = None;
        self.backdrop = None;
    }

    fn is_shown_or_coming(&self) -> bool {
        self.open.is_some() || self.opening.is_some()
    }

    fn is(&self, popup: Popup) -> bool {
        self.open == Some(popup)
    }
}

enum Shown<'a> {
    Wanted,
    Thumbnail,
    Last(&'a String),
}

#[derive(Clone, Debug)]
pub enum Message {
    ImageLoaded(String, Option<image::Handle>),
    ImageAllocated(String, Option<image::Allocation>),
    VersionLoaded(Version, String, Option<image::Handle>),
    VersionAllocated(Version, String, Option<image::Allocation>),
    DetailsLoaded(AppId, Result<Option<Arc<GameDetails>>, String>),
    DescriptionLoaded(AppId, Result<Option<Arc<Vec<Block>>>, String>),
    ReviewsLoaded(Request, Result<Arc<ReviewPage>, String>),
    WindowFound(Option<window::Id>),
    Screenshot(window::Screenshot),
    Blurred(Option<Arc<Blurred>>),
    ExtraLoaded(String, Option<image::Handle>),
    ExtraAllocated(String, Option<image::Allocation>),
    OpenLink(String),
    PreviousScreenshot,
    NextScreenshot,
    ShowScreenshot(usize),
    RetryDetails,
    Zoom,
    CloseZoom,
    ToggleAbout,
    ToggleTags,
    ToggleAllTags,
    ToggleReviews,
    MoreReviews,
    FilterReviews(ReviewQuery),
    TypeHours(String),
    ApplyHours(String),
    RetryReviews,
    ShowSpoiler(String, usize),
    ExpandReview(String),
    ClosePopup,
    ScrollUp,
    ScrollDown,
    Close,
    /// The sheet of the features, on the page of one game.
    ToggleFeatureSheet,
    Hover(bool),
    RowScrolled(media::Row, scrollable::Viewport),
    PlayTrailer,
    PlayOrPause,
    SwitchMute,
    Trailer(video::Message),
    Measured(video::Surface),
    /// A video of the description, by the index of its block.
    Loop(usize, video::Message),
    /// Whether more than a quarter of the height of a video of the description shows.
    LoopSight(usize, bool),
    LoopMeasured(video::Surface),
}

impl Showcase {
    pub fn new(gamepalate: &Arc<Gamepalate>, thumbnails_size: Thumbnails) -> Showcase {
        Showcase {
            gamepalate: Arc::clone(gamepalate),
            images: Images::default(),
            pages: Pages::default(),
            descriptions: Descriptions::default(),
            reviews: ReviewLists::default(),
            spoilers: HashSet::new(),
            expanded: HashSet::new(),
            hours_typed: String::new(),
            has_reviews: false,
            extras: Images::default(),
            item: 0,
            place: gamepalate.gui_settings().trailers,
            last_screenshot: None,
            shown: None,
            browsing: false,
            zoomed: false,
            popups: Popups::default(),
            tags: None,
            hovered: false,
            originals: HashMap::new(),
            thumbnails: HashMap::new(),
            trailers: Trailers::default(),
            loops: Loops::default(),
            row_ids: [Id::unique(), Id::unique()],
            row_scroll: [None; 2],
            thumbnails_size,
            rewind_rows: false,
        }
    }

    /// A new facade after an update, with the same game shown.
    pub fn use_gamepalate(&mut self, gamepalate: &Arc<Gamepalate>) {
        self.gamepalate = Arc::clone(gamepalate);
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let before = (self.item, self.zoomed);
        match message {
            Message::ScrollUp | Message::ScrollDown if self.popups.open.is_none() => {}
            Message::ScrollUp => return scroll_sheet(-SCROLL_STEP),
            Message::ScrollDown => return scroll_sheet(SCROLL_STEP),
            Message::ImageLoaded(url, None) => self.images.loaded(url, None),
            Message::ImageLoaded(url, Some(handle)) => {
                return image::allocate(handle)
                    .map(move |allocation| Message::ImageAllocated(url.clone(), allocation.ok()));
            }
            Message::ImageAllocated(url, allocation) => self.images.loaded(url, allocation),
            Message::VersionLoaded(version, url, Some(handle)) => {
                return image::allocate(handle).map(move |allocation| {
                    Message::VersionAllocated(version, url.clone(), allocation.ok())
                });
            }
            Message::VersionLoaded(version, url, None) => self.version_loaded(version, &url, None),
            Message::VersionAllocated(version, url, allocation) => {
                self.version_loaded(version, &url, allocation);
            }
            Message::DetailsLoaded(id, result) => self.pages.loaded(id, result),
            Message::DescriptionLoaded(id, result) => self.descriptions.loaded(id, result),
            Message::ReviewsLoaded(request, result) => self.reviews.loaded(request, result),
            Message::WindowFound(window) => {
                match window.filter(|_| self.popups.opening.is_some()) {
                    Some(window) => return window::screenshot(window).map(Message::Screenshot),
                    None => self.popups.pictured(None),
                }
            }
            Message::Screenshot(screenshot) => {
                if self.popups.opening.is_some() {
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                backdrop::blur(&screenshot, PAGE_TOP)
                            })
                            .await
                        },
                        |blurred| Message::Blurred(blurred.ok().map(Arc::new)),
                    );
                }
            }
            Message::Blurred(blurred) => self
                .popups
                .pictured(blurred.map(|blurred| blurred.handle.clone())),
            Message::ExtraLoaded(url, None) => self.extras.loaded(url, None),
            Message::ExtraLoaded(url, Some(handle)) => {
                return image::allocate(handle)
                    .map(move |allocation| Message::ExtraAllocated(url.clone(), allocation.ok()));
            }
            Message::ExtraAllocated(url, allocation) => self.extras.loaded(url, allocation),
            Message::OpenLink(url) => super::open(url),
            Message::PreviousScreenshot | Message::NextScreenshot if self.popups.open.is_some() => {
            }
            Message::PreviousScreenshot => self.show_screenshot(self.item.saturating_sub(1)),
            Message::NextScreenshot => {
                self.show_screenshot(next_index(self.item, self.item_count()));
            }
            Message::ShowScreenshot(index) => self.show_screenshot(index),
            Message::RetryDetails => {
                if let Some(id) = self.shown {
                    self.pages.retry(id);
                }
            }
            Message::Zoom => self.zoomed = self.current_screenshot().is_some(),
            Message::CloseZoom => self.zoomed = false,
            Message::ToggleAbout => return self.toggle(Popup::About, self.can_open_popup()),
            Message::ToggleTags => return self.toggle(Popup::Tags, self.can_open_popup()),
            Message::ToggleFeatureSheet => {
                return self.toggle(Popup::Features, self.can_open_popup());
            }
            Message::ToggleAllTags => self.popups.all_tags = !self.popups.all_tags,
            Message::ToggleReviews => {
                return self.toggle(Popup::Reviews, self.can_open_popup() && self.has_reviews);
            }
            Message::MoreReviews => return self.more_reviews(),
            Message::RetryReviews => return self.retry_reviews(),
            Message::FilterReviews(query) => return self.filter_reviews(query),
            Message::TypeHours(typed) => {
                self.hours_typed = review_sheet::hours_typed(&typed);
                let typed = self.hours_typed.clone();
                return Task::perform(tokio::time::sleep(HOURS_PAUSE), move |()| {
                    Message::ApplyHours(typed.clone())
                });
            }
            Message::ApplyHours(typed) if typed == self.hours_typed => {
                let query = ReviewQuery {
                    min_hours: review_sheet::min_hours(&typed),
                    ..self.reviews.query()
                };
                return self.filter_reviews(query);
            }
            Message::ApplyHours(_) => {}
            Message::ShowSpoiler(id, index) => {
                self.spoilers.insert((id, index));
            }
            Message::ExpandReview(id) => {
                self.expanded.insert(id);
            }
            Message::ClosePopup => self.popups.close(),
            Message::Close => {
                self.zoomed = false;
                self.popups.close();
            }
            Message::Hover(hovered) => self.hovered = hovered,
            Message::RowScrolled(row, viewport) => self.row_scroll[row as usize] = Some(viewport),
            Message::PlayTrailer => self.play_trailer(),
            Message::PlayOrPause => self.play_or_pause(),
            Message::SwitchMute => {
                if let (false, Some(Item::Trailer(index))) = (self.is_open(), self.current_item()) {
                    self.trailers.switch_mute(index);
                }
            }
            Message::Trailer(message) => self.trailers.update(message),
            Message::Measured(surface) => self.trailers.measured(surface),
            Message::Loop(index, message) => self.loops.update(index, message),
            Message::LoopSight(index, in_sight) => self.loops.sight(index, in_sight),
            Message::LoopMeasured(surface) => self.loops.measured(surface.software),
        }
        if self.is_open() {
            self.trailers.stop();
        }
        self.sync_loops();
        self.autoplay();

        let reveal = if (self.item, self.zoomed) == before {
            Task::none()
        } else {
            self.reveal()
        };
        Task::batch([reveal, self.load_shown()])
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            self.trailers.subscription().map(Message::Trailer),
            self.loops
                .subscription()
                .map(|(index, message)| Message::Loop(index, message)),
        ])
    }

    /// Stops the trailer, for what covers the gallery or takes the place of the screen.
    pub fn stop_trailer(&mut self) {
        self.trailers.stop();
    }

    /// The search or a game over the screen, or the screen set aside: the videos of the About
    /// sheet stop, and play again once nothing covers them.
    pub fn cover(&mut self, covered: bool) {
        self.loops.cover(covered);
        self.sync_loops();
    }

    /// The videos of the description play only in the About sheet of the game shown.
    fn sync_loops(&mut self) {
        let blocks = match self.shown.filter(|_| self.popups.is(Popup::About)) {
            Some(id) => match self.descriptions.get(id) {
                Some(Description::Ready(blocks)) => Some(blocks.as_slice()),
                _ => None,
            },
            None => None,
        };
        self.loops.sync(blocks);
    }

    fn play_trailer(&mut self) {
        let Some(Item::Trailer(index)) = self.current_item() else {
            return;
        };
        if let Some(manifest_url) = self
            .trailer(index)
            .map(|trailer| trailer.manifest_url.clone())
        {
            self.trailers.play(index, &manifest_url);
        }
    }

    /// `P` does nothing under a sheet or the zoom.
    fn play_or_pause(&mut self) {
        if self.is_open() {
            return;
        }
        let Some(Item::Trailer(index)) = self.current_item() else {
            return;
        };
        if let Some(manifest_url) = self
            .trailer(index)
            .map(|trailer| trailer.manifest_url.clone())
        {
            self.trailers.play_or_pause(index, &manifest_url);
        }
    }

    /// The armed trailer starts by itself, when the gallery shows it.
    fn autoplay(&mut self) {
        let Some(armed) = self.trailers.armed() else {
            return;
        };
        let page = self.shown.and_then(|id| self.pages.get(id));
        let due = match page {
            _ if self.is_open() => Due::Never,
            Some(Page::Ready(details)) => match media::item_of(details, self.place, self.item) {
                Some(Item::Trailer(index)) if index == armed => details
                    .store
                    .trailers
                    .get(index)
                    .map_or(Due::Never, |trailer| {
                        Due::Play(index, trailer.manifest_url.clone())
                    }),
                _ => Due::Never,
            },
            Some(Page::Loading(_)) | None if self.shown.is_some() => Due::Wait,
            _ => Due::Never,
        };
        self.trailers.autoplay(due);
    }

    fn load_shown(&mut self) -> Task<Message> {
        Task::batch([
            self.load_versions(),
            self.load_description(),
            self.load_extras(),
            self.load_reviews(),
        ])
    }

    /// The sheet shows up once the page behind it is blurred.
    fn toggle(&mut self, popup: Popup, allowed: bool) -> Task<Message> {
        let picture = if self.popups.toggle(popup, allowed) {
            window::latest().map(Message::WindowFound)
        } else {
            Task::none()
        };

        Task::batch([picture, self.load_shown()])
    }

    fn filter_reviews(&mut self, query: ReviewQuery) -> Task<Message> {
        if !self.reviews.choose(query) {
            return Task::none();
        }

        Task::batch([
            operation::snap_to(SHEET, RelativeOffset::START),
            self.load_reviews(),
        ])
    }

    /// The blurred page no longer fits the window: the veil stays alone.
    pub fn resized(&mut self) {
        self.popups.backdrop = None;
    }

    fn can_open_popup(&self) -> bool {
        !self.zoomed && self.shown.is_some()
    }

    pub fn follow(&mut self, current: Option<AppId>, has_reviews: bool) {
        self.has_reviews = has_reviews;
        if current != self.shown {
            self.shown = current;
            self.item = 0;
            self.row_scroll = [None; 2];
            self.rewind_rows = true;
            self.trailers.arm(0);
            self.last_screenshot = None;
            self.browsing = false;
            self.zoomed = false;
            self.popups.close();
            self.loops.clear();
            self.spoilers.clear();
            self.expanded.clear();
            self.tags = current.and_then(|id| self.gamepalate.game_tags(id));
            self.originals.clear();
            self.autoplay();
        }
    }

    pub fn load(
        &mut self,
        upcoming: &[AppId],
        nearby: &[AppId],
        similar: &[AppId],
    ) -> Task<Message> {
        let rewind = self.rewind_rows();
        if upcoming.is_empty() {
            return rewind;
        }
        let details = self.load_details(upcoming, nearby);
        let images = self.load_images(upcoming, nearby, similar);
        self.descriptions.keep_only(nearby);
        self.reviews.keep_only(nearby);

        let ahead = self.load_first_thumbnails(upcoming, nearby);

        Task::batch([rewind, details, images, self.load_versions(), ahead])
    }

    /// Takes the rows of a Game left behind back to their start.
    fn rewind_rows(&mut self) -> Task<Message> {
        if !std::mem::take(&mut self.rewind_rows) {
            return Task::none();
        }
        Task::batch(
            self.row_ids
                .each_ref()
                .map(|id| operation::snap_to(id.clone(), RelativeOffset::START)),
        )
    }

    pub fn load_headers(&mut self, ids: &[AppId]) -> Task<Message> {
        let urls: Vec<String> = ids.iter().map(|&id| self.header_url(id)).collect();
        self.images.keep_only(&urls);
        let started = self.images.want(urls);

        self.download(started)
    }

    pub fn popup<'a>(&'a self, name: &'a str) -> Option<Element<'a, Message>> {
        let popup = self.popups.open?;
        let (bar, body) = match popup {
            Popup::About => (None, self.about(self.shown?)),
            Popup::Tags => (None, self.tags_body()),
            Popup::Features => {
                let id = self.shown?;
                (None, feature_chips(id, self.pages.details(id)?))
            }
            Popup::Reviews => (
                Some(self.review_filters(self.shown?)),
                self.reviews_body(self.shown?),
            ),
        };

        Some(sheet(
            popup.label(),
            name,
            self.popups.backdrop.as_ref(),
            bar,
            body,
            Message::ClosePopup,
        ))
    }

    /// The year, the developers and the tags, small, as a few lines under the name. The tags are
    /// a button, with its key after the last one.
    pub fn facts<'a>(&'a self, id: AppId, tags: &[String]) -> Option<Element<'a, Message>> {
        let band = self.gamepalate.playtime_band(id);
        let in_sheet =
            self.shown == Some(id) && self.tags.as_ref().is_some_and(|view| !view.tags.is_empty());
        self.pages
            .details(id)
            .map(|details| facts(details, band, tags, in_sheet))
    }

    /// The page of this game is here, so its sheets have something to show.
    pub fn has_details(&self, id: AppId) -> bool {
        self.pages.details(id).is_some()
    }

    /// The reviews of this game can open.
    pub fn has_reviews(&self, id: AppId) -> bool {
        self.has_reviews && self.shown == Some(id)
    }

    /// The year and the developers in one small line, with Early Access when it is.
    pub fn byline(&self, id: AppId) -> Option<Element<'_, Message>> {
        let band = self.gamepalate.playtime_band(id);
        self.pages.details(id).map(|details| byline(details, band))
    }

    /// The keys of the sheets under the thumbnails, as text after their keys, Features last.
    pub fn strip(&self, id: AppId) -> Option<Element<'_, Message>> {
        self.pages
            .details(id)
            .map(|_| strip_keys(self.has_reviews(id)))
    }

    /// How high the thumbnails under the gallery are.
    pub fn thumbnails(&self) -> Thumbnails {
        self.thumbnails_size
    }

    fn load_details(&mut self, upcoming: &[AppId], nearby: &[AppId]) -> Task<Message> {
        let ahead = if self.current_is_loaded() {
            DETAILS_AHEAD
        } else {
            1
        };
        let wanted = &upcoming[..upcoming.len().min(ahead + 1)];

        self.pages.keep_only(nearby);
        let started = self.pages.want(wanted);

        Task::batch(started.into_iter().map(|id| {
            let gamepalate = Arc::clone(&self.gamepalate);
            Task::perform(
                async move {
                    gamepalate
                        .details(id)
                        .await
                        .map(|details| details.map(Arc::new))
                        .map_err(|error| error.to_string())
                },
                move |result| Message::DetailsLoaded(id, result),
            )
        }))
    }

    pub fn is_open(&self) -> bool {
        self.zoomed || self.popups.is_shown_or_coming()
    }

    pub fn is_popup_open(&self) -> bool {
        self.popups.is_shown_or_coming()
    }
}

/// The pieces of the line under the name: the year and the developers, then the playtime. With a
/// playtime the pieces break between one another, so the clock never ends a line alone.
fn pieces<'a, M: Clone + 'a>(
    line: Option<String>,
    band: Option<PlaytimeBand>,
    dot_after: bool,
) -> Vec<Element<'a, M>> {
    let line = line.map(|line| {
        let line = if band.is_some() {
            before_band(&line)
        } else {
            line
        };
        text(line).size(font::NOTE_SIZE).style(style::muted).into()
    });
    let band = band.map(|band| {
        let band = tooltip(
            row![
                text(font::SCHEDULE)
                    .font(font::ICONS)
                    .size(font::NOTE_SIZE)
                    .style(style::muted),
                text(format::playtime_band(band))
                    .size(font::NOTE_SIZE)
                    .style(style::muted),
            ]
            .spacing(BAND_ICON_GAP)
            .align_y(Center),
            container(text("Typical playtime of players who recommend it").size(font::NOTE_SIZE))
                .padding([6, 10])
                .style(style::popup),
            tooltip::Position::Bottom,
        );

        if dot_after {
            row![band, text("·").size(font::NOTE_SIZE).style(style::muted)]
                .spacing(TAG_SPACING)
                .into()
        } else {
            band.into()
        }
    });

    line.into_iter().chain(band).collect()
}

/// A space that does not break, so the dot never goes down alone.
fn before_band(line: &str) -> String {
    format!("{line}\u{a0}·")
}

fn byline(details: &GameDetails, band: Option<PlaytimeBand>) -> Element<'_, Message> {
    let store = &details.store;
    let line = format::byline(
        format::year(store.release_date),
        format::developers(&store.developers),
    );
    let early_access = store.is_early_access.then(|| {
        text(if line.is_some() && band.is_none() {
            " · Early Access"
        } else {
            "Early Access"
        })
        .size(font::NOTE_SIZE)
        .style(style::accent)
    });
    let (spacing, line_spacing) = if band.is_some() {
        (TAG_SPACING, LINE_SPACING)
    } else {
        (0.0, 0.0)
    };

    row(pieces(line, band, early_access.is_some()))
        .push(early_access)
        .spacing(spacing)
        .wrap()
        .vertical_spacing(line_spacing)
        .into()
}

fn facts<'a>(
    details: &'a GameDetails,
    band: Option<PlaytimeBand>,
    tags: &[String],
    in_sheet: bool,
) -> Element<'a, Message> {
    let store = &details.store;
    let line = format::byline(
        format::year(store.release_date),
        format::developers(&store.developers),
    );
    let spacing = if band.is_some() { TAG_SPACING } else { 0.0 };
    let byline = (line.is_some() || band.is_some()).then(|| {
        row(pieces(line, band, false))
            .spacing(spacing)
            .wrap()
            .vertical_spacing(LINE_SPACING)
    });
    let early_access = store.is_early_access.then(|| {
        text("Early Access")
            .size(font::NOTE_SIZE)
            .style(style::accent)
    });
    // One piece per tag, so a long line breaks between two tags and never inside one.
    let tags = match tags.split_last() {
        Some((last, others)) => {
            let others = others
                .iter()
                .map(|tag| text!("{tag} ·").size(font::NOTE_SIZE).into());
            // The key stays with the last tag on any line
            let last = row![
                text(last.clone()).size(font::NOTE_SIZE),
                game::tipped_key("T", "Tags")
            ]
            .spacing(game::KEY_SPACING)
            .align_y(Center);
            let line = row(others)
                .push(last)
                .spacing(TAG_SPACING)
                .align_y(Center)
                .wrap()
                .vertical_spacing(LINE_SPACING);

            Some(
                button(line)
                    .padding(0)
                    .style(style::key_action)
                    .on_press(Message::ToggleTags)
                    .into(),
            )
        }
        // None is specific enough for the line, but the sheet has some
        None => in_sheet
            .then(|| game::key_button("T", "Tags", font::NOTE_SIZE, Some(Message::ToggleTags))),
    };

    column![]
        .push(byline)
        .push(early_access)
        .push(tags)
        .spacing(LINE_SPACING)
        .into()
}

/// The Steam Deck first, then the modes and the controller.
fn feature_chips(id: AppId, details: &GameDetails) -> Element<'_, Message> {
    let features = format::features(&details.modes, details.store.controller)
        .into_iter()
        .map(|feature| chip(feature, style::tag));

    row(std::iter::once(deck::chip_of(id, details)).chain(features))
        .spacing(6)
        .wrap()
        .vertical_spacing(6)
        .into()
}

/// One chip of Features.
pub(crate) fn chip<'a>(
    label: &'a str,
    style: impl Fn(&iced::Theme) -> container::Style + 'a,
) -> Element<'a, Message> {
    container(text(label).size(font::NOTE_SIZE))
        .padding([2, 8])
        .style(style)
        .into()
}

// The keys of the sheets for the row under the thumbnails.
fn strip_keys<'a>(reviews: bool) -> Element<'a, Message> {
    row(sheet_keys(reviews)
        .into_iter()
        .map(|(key, label, message)| game::key_button(key, label, font::NOTE_SIZE, Some(message))))
    .spacing(game::ACTION_SPACING)
    .align_y(Center)
    .wrap()
    .vertical_spacing(LINE_SPACING)
    .into()
}

fn sheet_keys(reviews: bool) -> Vec<(&'static str, &'static str, Message)> {
    [
        Some(("D", "Description", Message::ToggleAbout)),
        reviews.then_some(("R", "Reviews", Message::ToggleReviews)),
        Some(("T", "Tags", Message::ToggleTags)),
        Some(("F", "Features", Message::ToggleFeatureSheet)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn scroll_sheet<M: 'static>(y: f32) -> Task<M> {
    operation::scroll_by(SHEET, AbsoluteOffset { x: 0.0, y })
}

/// `backdrop` is the blurred page under the sheet, when there is one. A sheet with a `bar` takes
/// all the height there is: the list under the bar changes with it, and the sheet keeps its size.
pub(super) fn sheet<'a, M: Clone + 'a>(
    label: &'a str,
    name: &'a str,
    backdrop: Option<&'a image::Handle>,
    bar: Option<Element<'a, M>>,
    body: Element<'a, M>,
    close: M,
) -> Element<'a, M> {
    let close_button = tooltip(
        button(
            text(CLOSE)
                .font(font::ICONS)
                .size(font::icon(11.0))
                .width(Fill)
                .height(Fill)
                .center(),
        )
        .width(CLOSE_SIZE)
        .height(CLOSE_SIZE)
        .padding(0)
        .style(style::sheet_close)
        .on_press(close.clone()),
        container(text("Close (Esc)").size(font::NOTE_SIZE))
            .padding([6, 10])
            .style(style::popup),
        tooltip::Position::Left,
    );
    let header = row![
        text(label).size(TITLE_SIZE).font(font::SEMIBOLD),
        text(name)
            .size(font::BAR_SIZE)
            .style(style::muted)
            .width(Fill),
        close_button,
    ]
    .spacing(10)
    .align_y(Center);
    let height = if bar.is_some() { Fill } else { Shrink };
    let sheet = column![
        container(header).padding(padding::top(10).bottom(10).left(SHEET_INSET).right(12)),
        style::separator(),
    ]
    .push(bar.map(|bar| {
        column![
            container(bar).padding(padding::top(10).bottom(10).left(SHEET_INSET).right(20)),
            style::separator(),
        ]
    }))
    .push(
        scrollable(
            container(body).padding(
                padding::top(20)
                    .bottom(SHEET_INSET)
                    .left(SHEET_INSET)
                    .right(SHEET_INSET),
            ),
        )
        .height(height)
        .id(SHEET),
    )
    .height(height);

    let picture = backdrop.map(|handle| {
        image(handle.clone())
            .width(Fill)
            .height(Fill)
            .content_fit(ContentFit::Fill)
    });
    let veil = if backdrop.is_some() {
        style::frosted_veil
    } else {
        style::veil
    };

    stack![]
        .push(picture)
        .push(opaque(
            mouse_area(container(space()).width(Fill).height(Fill).style(veil)).on_press(close),
        ))
        .push(
            container(opaque(
                container(sheet)
                    .max_width(MEASURE + 2.0 * SHEET_INSET)
                    .height(height)
                    .style(style::popup),
            ))
            .center(Fill)
            .padding(SHEET_MARGIN),
        )
        .into()
}

fn note<'a>(label: &'static str) -> Element<'a, Message> {
    text(label)
        .size(font::NOTE_SIZE)
        .style(style::muted)
        .center()
        .into()
}

fn sheet_note<'a, M: 'a>(label: &'static str) -> Element<'a, M> {
    text(label).size(BODY_SIZE).style(style::muted).into()
}

#[cfg(test)]
pub(crate) mod testing {
    use std::{collections::BTreeMap, fs, path::Path};

    use gamepalate_app::{Currency, Price, Region, Reviews, Timestamp};
    use gamepalate_core::{
        catalog::{Catalog, Freshness},
        game::Game,
    };
    use gamepalate_store::catalog::write_catalog;

    use super::*;

    pub const GAME: AppId = AppId(753640);

    /// A data folder with one game and without `playtime.bin`.
    pub fn data_folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let game = Game {
            id: GAME,
            name: "Outer Wilds".to_string(),
            price: Price {
                original_cents: 2299,
                discount: None,
            },
            reviews: Reviews {
                total: 1000,
                positive: 950,
            },
            is_early_access: false,
            tags: Vec::new(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        };
        let catalog = Catalog::new(
            vec![game],
            BTreeMap::new(),
            BTreeMap::new(),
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
            r#"{"readAt":0,"library":[],"recent":[],"wishlist":[],"followed":[]}"#,
        )
        .unwrap();
        dir
    }

    pub fn open(dir: &Path) -> Arc<Gamepalate> {
        Arc::new(Gamepalate::open(Some(dir.to_path_buf())).unwrap())
    }

    /// What the update at startup does: the file comes in and the folder opens again.
    pub fn open_with_playtime(dir: &Path) -> Arc<Gamepalate> {
        open_with_median(dir, 1785)
    }

    pub fn open_with_median(dir: &Path, median: u32) -> Arc<Gamepalate> {
        let mut file = b"GPPLAYTM".to_vec();
        for word in [1u32, 20261218, 1, GAME.0, 1, median, median] {
            file.extend(word.to_le_bytes());
        }
        fs::write(dir.join("playtime.bin"), file).unwrap();
        open(dir)
    }

    impl Showcase {
        pub fn facade(&self) -> Arc<Gamepalate> {
            Arc::clone(&self.gamepalate)
        }

        pub fn is_covered(&self) -> bool {
            self.loops.is_covered()
        }

        pub fn band(&self, id: AppId) -> Option<PlaytimeBand> {
            self.gamepalate.playtime_band(id)
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn picture() -> image::Handle {
        image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255])
    }

    /// Opens `popup` the way the app does: the picture of the page comes, then the sheet.
    fn open(popups: &mut Popups, popup: Popup) {
        popups.toggle(popup, true);
        popups.pictured(Some(picture()));
    }

    #[test]
    fn the_line_has_a_piece_only_for_what_is_there() {
        let line = || Some("2019 · Mobius Digital".to_string());
        let band = Some(PlaytimeBand::From20To50);

        assert_eq!(pieces::<Message>(line(), None, false).len(), 1);
        assert_eq!(pieces::<Message>(None, None, true).len(), 0);
        assert_eq!(pieces::<Message>(line(), band, false).len(), 2);
        assert_eq!(pieces::<Message>(None, band, true).len(), 1);
    }

    fn load_fonts() {
        let mut fonts = iced::advanced::graphics::text::font_system()
            .write()
            .unwrap();
        for bytes in [font::REGULAR_BYTES, font::ICONS_BYTES] {
            fonts.load_font(bytes.into());
        }
    }

    /// The renderer of the app without a window, with its fonts.
    async fn renderer() -> iced::Renderer {
        load_fonts();

        <iced::Renderer as iced::advanced::renderer::Headless>::new(
            font::REGULAR,
            iced::Pixels(14.0),
            Some("tiny-skia"),
        )
        .await
        .unwrap()
    }

    fn laid_out(
        mut element: Element<'_, Message>,
        renderer: &iced::Renderer,
        width: f32,
    ) -> iced::advanced::layout::Node {
        let mut tree = iced::advanced::widget::Tree::new(&element);
        let limits = iced::advanced::layout::Limits::new(
            iced::Size::ZERO,
            iced::Size::new(width, f32::INFINITY),
        );
        element.as_widget_mut().layout(&mut tree, renderer, &limits)
    }

    const LONG: &str = "2019 · QLOC, Shiver, NetherRealm Studios";

    fn long_details(is_early_access: bool) -> GameDetails {
        GameDetails {
            store: gamepalate_app::ItemDetails {
                short_description: None,
                developers: ["QLOC", "Shiver", "NetherRealm Studios"]
                    .map(str::to_string)
                    .to_vec(),
                release_date: Some(gamepalate_app::Timestamp(1_555_977_600_000)),
                header_url: None,
                screenshot_urls: Vec::new(),
                trailers: Vec::new(),
                player_categories: Vec::new(),
                controller: None,
                italian: None,
                steam_deck: None,
                is_early_access,
            },
            modes: Vec::new(),
            deck: Vec::new(),
            protondb: None,
        }
    }

    #[tokio::test]
    async fn the_clock_and_the_band_stay_together_at_any_width() {
        let renderer = renderer().await;
        let details = long_details(false);
        let band = || Some(PlaytimeBand::From20To50);
        let one_line = laid_out(
            text("20–50 h").size(font::NOTE_SIZE).into(),
            &renderer,
            999.0,
        )
        .size()
        .height;
        let mut wrapped = 0;
        let mut beside = 0;

        for width in 80..420 {
            let width = width as f32;
            let facts = laid_out(facts(&details, band(), &[], false), &renderer, width);
            for line in [
                laid_out(byline(&details, band()), &renderer, width),
                facts.children()[0].clone(),
            ] {
                let [names, band] = line.children() else {
                    panic!("{width}: {line:?}");
                };
                let [icon, hours] = band.children() else {
                    panic!("{width}: {band:?}");
                };

                assert!(icon.bounds().x < hours.bounds().x, "{width}");
                assert_eq!(hours.bounds().height, one_line, "{width}");
                assert_eq!(band.bounds().height, one_line, "{width}");
                assert!(band.bounds().x + band.bounds().width <= width, "{width}");
                if band.bounds().x == 0.0 {
                    let below = names.bounds().y + names.bounds().height + LINE_SPACING;
                    assert_eq!(band.bounds().y, below, "{width}");
                    wrapped += 1;
                } else {
                    assert_eq!(band.bounds().y, 0.0, "{width}");
                    beside += 1;
                }
            }
        }
        assert!(wrapped > 0 && beside > 0);
    }

    #[test]
    fn the_dot_before_the_band_never_takes_a_line_for_itself() {
        use iced::advanced::{
            graphics::text::Paragraph,
            text::{self, Paragraph as _},
        };

        load_fonts();
        let line = before_band(LONG);

        for width in 80..420 {
            let paragraph = Paragraph::with_text(text::Text {
                content: line.as_str(),
                bounds: iced::Size::new(width as f32, f32::INFINITY),
                size: font::NOTE_SIZE.into(),
                line_height: text::LineHeight::default(),
                font: font::REGULAR,
                align_x: text::Alignment::Default,
                align_y: iced::alignment::Vertical::Top,
                shaping: text::Shaping::default(),
                wrapping: text::Wrapping::default(),
            });
            let last = paragraph.buffer().layout_runs().last().unwrap();
            let start = last.glyphs.first().unwrap().start;

            assert!(last.text[start..].chars().count() > 2, "{width}");
        }
    }

    #[tokio::test]
    async fn without_a_band_the_line_is_the_one_of_before() {
        let renderer = renderer().await;
        let details = long_details(true);
        let old = |width| {
            let line: Element<'_, Message> = row![
                text(LONG).size(font::NOTE_SIZE),
                text(" · Early Access").size(font::NOTE_SIZE),
            ]
            .wrap()
            .into();
            laid_out(line, &renderer, width)
        };
        let names = |width| laid_out(text(LONG).size(font::NOTE_SIZE).into(), &renderer, width);

        for width in 80..420 {
            let width = width as f32;
            let line = laid_out(byline(&details, None), &renderer, width);
            assert_eq!(format!("{line:?}"), format!("{:?}", old(width)), "{width}");

            let facts = laid_out(facts(&details, None, &[], false), &renderer, width);
            assert_eq!(facts.children()[0].size(), names(width).size(), "{width}");
            assert_eq!(
                facts.children()[1].bounds().y,
                names(width).size().height + LINE_SPACING,
                "{width}"
            );
        }
    }

    #[test]
    fn the_sheet_keys_skip_reviews_without_any() {
        let labels = |reviews| {
            sheet_keys(reviews)
                .into_iter()
                .map(|(key, label, _)| format!("{key} {label}"))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            labels(true),
            ["D Description", "R Reviews", "T Tags", "F Features"]
        );
        assert_eq!(labels(false), ["D Description", "T Tags", "F Features"]);
    }

    #[tokio::test]
    async fn the_row_under_the_thumbnails_wraps_between_its_keys_and_cuts_none() {
        let renderer = renderer().await;
        let strip = |width: f32, more: bool| {
            let sheets = strip_keys(true);
            let links =
                game::link_buttons(&game::Link::ALL, font::NOTE_SIZE, |_| Some(Message::Close));
            let more = more.then_some(Message::Close);
            let row = game::strip(width, Some(sheets), more, Some(links));
            laid_out(row, &renderer, width)
        };
        for more in [false, true] {
            let whole = buttons(&strip(2000.0, more));
            // The arrow of the links is from a font of the system, so their width changes with it
            for width in 150..1000 {
                let width = width as f32;
                let here = buttons(&strip(width, more));
                assert_eq!(here.len(), whole.len());
                for (here, whole) in here.iter().zip(&whole) {
                    assert_eq!(here.size(), whole.size(), "{width}");
                    assert!(here.x + here.width <= width + 0.5, "{width}");
                }
                for (at, one) in here.iter().enumerate() {
                    let clear = here[at + 1..].iter().all(|other| !one.intersects(other));
                    assert!(clear, "{width}");
                }
            }
        }
    }

    #[tokio::test]
    async fn the_keys_of_discover_sit_beside_what_they_open_and_none_is_cut() {
        type Page = crate::screen::discover::Message;

        let renderer = renderer().await;
        let details = long_details(true);
        let reviews = gamepalate_app::Reviews {
            total: 1_234_567,
            positive: 1_234_567,
        };
        let short = ["Action", "Indie"];
        let long = [
            "Massively Multiplayer",
            "Choose Your Own Adventure",
            "Traditional Roguelike",
            "Asynchronous Multiplayer",
        ];
        let one = ["Choose Your Own Adventure"];

        for width in 246..=1000 {
            let width = width as f32;

            for open in [false, true] {
                let figure = game::reviews(&reviews, open.then_some(Message::ToggleReviews));
                let figure = laid_out(figure, &renderer, width);
                let keys = keycaps(&figure);
                assert_eq!(keys.len(), usize::from(open));
                assert!(keys.iter().all(|key| key.x + key.width <= width), "{width}");
                if open {
                    // On the middle of the percentage, 8 px after it
                    let percent = figure.children()[0].children()[0].children()[0].bounds();
                    assert_eq!(keys[0].center_y(), percent.center_y());
                    assert_eq!(keys[0].x, percent.x + percent.width + 8.0);
                }
            }

            for tags in [&short[..], &long[..], &one[..]] {
                let tags: Vec<_> = tags.iter().map(|tag| tag.to_string()).collect();
                let facts = laid_out(facts(&details, None, &tags, true), &renderer, width);
                let line = facts.children().last().unwrap();
                let keys = keycaps(line);
                assert_eq!(keys.len(), 1);
                assert!(keys.iter().all(|key| key.x + key.width <= width), "{width}");

                let pieces = line.children()[0].children();
                assert_eq!(pieces.len(), tags.len());
                let bounds: Vec<_> = pieces.iter().map(|piece| piece.bounds()).collect();
                assert_apart(&bounds, width);
                let [last, key] = pieces.last().unwrap().children() else {
                    panic!("{width}");
                };
                assert_eq!(key.bounds().x, last.bounds().width + 6.0, "{width}");
                // On one line: a cut tag would take two
                let one_line = laid_out(text("A").size(font::NOTE_SIZE).into(), &renderer, 99.0);
                assert_eq!(last.size().height, one_line.size().height, "{width}");
            }

            for more in [false, true] {
                let line = |width| {
                    let line: Element<'_, Page> = crate::screen::discover::key_line(more);
                    buttons(&laid_out(line.map(|_| Message::Close), &renderer, width))
                };
                let (here, whole) = (line(width), line(2000.0));
                assert_eq!(here.len(), 2 + usize::from(more));
                for (key, alone) in here.iter().zip(&whole) {
                    assert_eq!(key.size(), alone.size(), "{width}");
                    assert!(key.x + key.width <= width, "{width}");
                }
                assert_apart(&here, width);
            }
        }
    }

    #[tokio::test]
    async fn without_specific_tags_the_key_shows_only_when_the_sheet_has_some() {
        let renderer = renderer().await;
        let details = long_details(false);
        let keys = |in_sheet| {
            let facts = laid_out(facts(&details, None, &[], in_sheet), &renderer, 360.0);
            keycaps(&facts).len()
        };

        assert_eq!(keys(true), 1);
        assert_eq!(keys(false), 0);
    }

    fn assert_apart(pieces: &[iced::Rectangle], width: f32) {
        for (at, one) in pieces.iter().enumerate() {
            let clear = pieces[at + 1..].iter().all(|other| !one.intersects(other));
            assert!(clear, "{at} at {width}");
        }
    }

    /// The whole keycaps of a laid out piece, where they are. A cut one is not among them.
    fn keycaps(node: &iced::advanced::layout::Node) -> Vec<iced::Rectangle> {
        fn collect(
            node: &iced::advanced::layout::Node,
            offset: iced::Vector,
            found: &mut Vec<iced::Rectangle>,
        ) {
            let bounds = node.bounds() + offset;
            if let [letter] = node.children()
                && letter.children().is_empty()
                && bounds.size() == iced::Size::new(18.0, 18.0)
            {
                found.push(bounds);
            }
            let offset = iced::Vector::new(bounds.x, bounds.y);
            for child in node.children() {
                collect(child, offset, found);
            }
        }
        let mut found = Vec::new();
        collect(node, iced::Vector::ZERO, &mut found);
        found
    }

    /// The buttons of a laid out row, where they are: the nodes as high as a key.
    fn buttons(node: &iced::advanced::layout::Node) -> Vec<iced::Rectangle> {
        fn collect(
            node: &iced::advanced::layout::Node,
            offset: iced::Vector,
            found: &mut Vec<iced::Rectangle>,
        ) {
            let bounds = node.bounds() + offset;
            // A button holds the row of its key and its label
            if let [content] = node.children()
                && content.children().len() == 2
                && content.children()[1].children().is_empty()
            {
                found.push(bounds);
                return;
            }
            let offset = iced::Vector::new(bounds.x, bounds.y);
            for child in node.children() {
                collect(child, offset, found);
            }
        }
        let mut found = Vec::new();
        collect(node, iced::Vector::ZERO, &mut found);
        found
    }

    #[test]
    fn about_keeps_its_header_in_the_shared_sheet() {
        assert_eq!(Popup::About.label(), "Description");
        assert_eq!(Popup::Tags.label(), "Tags");
        assert_eq!(Popup::Reviews.label(), "Reviews");
    }

    #[test]
    fn r_opens_and_closes_the_reviews_only_when_there_are_some() {
        let mut popups = Popups::default();

        assert!(!popups.toggle(Popup::Reviews, false));
        assert!(!popups.is_shown_or_coming());

        open(&mut popups, Popup::Reviews);
        assert_eq!(popups.open, Some(Popup::Reviews));
        assert!(!popups.toggle(Popup::Reviews, true));
        assert_eq!(popups.open, None);
    }

    #[test]
    fn t_opens_and_closes_the_tags() {
        let mut popups = Popups::default();

        open(&mut popups, Popup::Tags);
        assert_eq!(popups.open, Some(Popup::Tags));

        popups.toggle(Popup::Tags, true);
        assert_eq!(popups.open, None);
    }

    #[test]
    fn a_sheet_waits_for_the_blurred_page_behind_it() {
        let mut popups = Popups::default();

        assert!(popups.toggle(Popup::About, true));
        assert_eq!(popups.open, None);
        assert!(popups.is_shown_or_coming());

        popups.pictured(Some(picture()));
        assert_eq!(popups.open, Some(Popup::About));
        assert!(popups.backdrop.is_some());
    }

    #[test]
    fn without_a_picture_the_sheet_opens_over_the_veil_alone() {
        let mut popups = Popups::default();

        popups.toggle(Popup::Tags, true);
        popups.pictured(None);

        assert_eq!(popups.open, Some(Popup::Tags));
        assert!(popups.backdrop.is_none());
    }

    #[test]
    fn a_second_key_while_waiting_asks_no_other_picture() {
        let mut popups = Popups::default();
        popups.toggle(Popup::Tags, true);

        assert!(!popups.toggle(Popup::About, true));
        popups.pictured(None);
        assert_eq!(popups.open, Some(Popup::About));
    }

    #[test]
    fn the_same_key_while_waiting_gives_up_the_sheet() {
        let mut popups = Popups::default();
        popups.toggle(Popup::Reviews, true);

        popups.toggle(Popup::Reviews, true);
        popups.pictured(Some(picture()));

        assert!(!popups.is_shown_or_coming());
        assert!(popups.backdrop.is_none());
    }

    #[test]
    fn opening_one_popup_closes_the_other_and_keeps_the_picture() {
        let mut popups = Popups::default();
        open(&mut popups, Popup::Tags);

        assert!(!popups.toggle(Popup::About, true));
        assert_eq!(popups.open, Some(Popup::About));
        assert!(!popups.is(Popup::Tags));
        assert!(popups.backdrop.is_some());

        popups.toggle(Popup::Tags, true);
        assert_eq!(popups.open, Some(Popup::Tags));
    }

    #[test]
    fn no_popup_opens_over_the_zoomed_screenshot() {
        let mut popups = Popups::default();

        popups.toggle(Popup::Tags, false);
        popups.toggle(Popup::About, false);

        assert!(!popups.is_shown_or_coming());
    }

    #[test]
    fn a_late_picture_after_closing_opens_nothing() {
        let mut popups = Popups::default();
        popups.toggle(Popup::About, true);

        popups.close();
        popups.pictured(Some(picture()));

        assert_eq!(popups.open, None);
    }

    #[test]
    fn changing_game_closes_the_popup_and_keeps_all_the_tags_shown() {
        let mut popups = Popups {
            all_tags: true,
            ..Popups::default()
        };
        open(&mut popups, Popup::Tags);

        popups.close();

        assert_eq!(popups.open, None);
        assert!(popups.backdrop.is_none());
        assert!(popups.all_tags);
    }
}
