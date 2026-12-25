mod account;
mod config;

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use gamepalate_app::{
    ConfigValue, Gamepalate, Region, ThemeChoice, Timestamp, TrailerPlace,
    catalog_file::{export_catalog, export_folder},
    settings::{self, ConfigKey, change_config},
    setup::error_chain,
    steam_client::answer_steam_client,
};
use iced::{
    Center, Element, Fill, Subscription, Task,
    keyboard::{self, Key, key::Named},
    padding, time,
    widget::{button, column, container, radio, row, scrollable, stack, text, tooltip},
};

use crate::{
    app::Page,
    font, format,
    new_version::{NewVersions, Offer},
    screen::{
        Toasts, open, path_text,
        setup::{
            Country, PRIVACY_PAGE,
            accounts::{self, Accounts},
        },
    },
    style,
};
use account::{Account, RegionMenu, listed_accounts, saved_text, steam_id_text};
use config::{CONFIG_NOTE, CORRECTIONS, DISCOVER, TASTE, Value, parse_value, value_input};

const BACK: char = '\u{E5CB}';
const COLUMN_WIDTH: f32 = 760.0;
const LABEL_WIDTH: f32 = 120.0;
const MEGABYTE: u64 = 1024 * 1024;
const TICK: Duration = Duration::from_millis(250);

pub struct Settings {
    gamepalate: Arc<Gamepalate>,
    settings: settings::Settings,
    back: Page,
    cache_bytes: Option<u64>,
    fields: Fields,
    pub(crate) confirming: Option<Region>,
    steam_client: Answer,
    steam_accounts: Answer,
    pub(crate) export: Export,
    toasts: Toasts,
    error: Option<String>,
    trailers: TrailerPlace,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) enum Export {
    #[default]
    Idle,
    Running(bool),
    Failed(bool, String),
}

#[derive(Debug, Default)]
struct Fields {
    values: Vec<(ConfigKey, Value)>,
    steam_id: Account,
    accounts: Accounts,
    key: Account,
    region: RegionMenu,
}

#[derive(Debug, Default)]
struct Answer {
    saving: bool,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Field {
    SteamId,
    Key,
}

#[derive(Clone, Debug)]
pub enum Message {
    Input(Field, String),
    Save(Field),
    Saved(Field, Result<(), String>),
    Accounts(accounts::Message),
    RegionChosen(Country),
    ConfirmRegion,
    CancelRegion,
    OpenPrivacy,
    RegionSaved(Result<(), String>),
    Theme(ThemeChoice),
    Trailers(TrailerPlace),
    OpenFolder,
    OpenConfig,
    ClearCache,
    CacheMeasured(u64),
    SteamClient(bool),
    SteamClientSaved(Result<(), String>),
    SteamAccounts(bool),
    SteamAccountsSaved(Result<(), String>),
    ConfigInput(ConfigKey, String),
    SaveConfig(ConfigKey),
    ResetConfig(ConfigKey),
    SetConfig(ConfigKey, ConfigValue),
    ConfigSaved(ConfigKey, Result<(), String>),
    Flushed(bool),
    Tick(Instant),
    Install,
    CheckNow,
    CheckAtStartup(bool),
    OpenRelease(String),
    ExportCatalog { with_archive: bool },
    CatalogExported(bool, Result<(PathBuf, u64), String>),
    HideToast(u64),
    Back,
    Escape,
}

impl Message {
    pub fn changed_data(&self) -> bool {
        matches!(
            self,
            Message::Saved(_, Ok(()))
                | Message::RegionSaved(Ok(()))
                | Message::SteamClientSaved(Ok(()))
                | Message::SteamAccountsSaved(Ok(()))
                | Message::ConfigSaved(_, Ok(()))
                | Message::Flushed(true)
        )
    }
}

pub enum Action {
    None,
    Run(Task<Message>),
    Theme(ThemeChoice),
    Trailers(TrailerPlace),
    Reopen,
    RegionChanged,
    Close(Page, Task<Message>),
    CheckNewVersion,
    InstallNewVersion,
    CheckAtStartup(bool),
}

impl Settings {
    pub fn new(gamepalate: &Arc<Gamepalate>, back: Page) -> (Settings, Task<Message>) {
        let settings = gamepalate.settings();
        let settings = Settings {
            gamepalate: Arc::clone(gamepalate),
            fields: Fields::of(&settings),
            settings,
            back,
            cache_bytes: None,
            confirming: None,
            steam_client: Answer::default(),
            steam_accounts: Answer::default(),
            export: Export::default(),
            toasts: Toasts::default(),
            error: None,
            trailers: gamepalate.gui_settings().trailers,
        };
        let task = settings.measure_cache();

        (settings, task)
    }

    pub fn back(&self) -> Page {
        self.back
    }

    pub fn failed(&mut self, error: String) {
        self.error = Some(error);
    }

    pub fn reopened(&mut self, gamepalate: &Arc<Gamepalate>) {
        self.gamepalate = Arc::clone(gamepalate);
        let before = (self.settings.steam_id, self.settings.steam_client_accounts);
        self.settings = gamepalate.settings();
        if before != (self.settings.steam_id, self.settings.steam_client_accounts) {
            self.fields.accounts = listed_accounts(&self.settings);
            self.fields.steam_id =
                Account::showing(steam_id_text(&self.fields.accounts, &self.settings));
        }
        self.fields.refresh(&self.settings);
        self.error = None;
    }

    pub fn subscription(&self, keys: bool) -> Subscription<Message> {
        let keys = keys.then(|| keyboard::listen().filter_map(key_message));
        let tick = self
            .fields
            .waiting()
            .then(|| time::every(TICK).map(Message::Tick));

        Subscription::batch(keys.into_iter().chain(tick))
    }

    pub fn leave(&mut self) -> Task<Message> {
        let pending = self.fields.pending(&self.settings.config);
        if pending.is_empty() {
            return Task::none();
        }
        let dir = self.settings.data_dir.clone();

        Task::perform(
            async move {
                pending
                    .into_iter()
                    .filter(|&(key, value)| change_config(&dir, key, value).is_ok())
                    .count()
                    > 0
            },
            Message::Flushed,
        )
    }

    pub fn update(&mut self, message: Message) -> Action {
        match message {
            Message::Input(..)
            | Message::Save(_)
            | Message::Saved(..)
            | Message::Accounts(_)
            | Message::RegionChosen(_)
            | Message::SteamAccounts(_)
            | Message::SteamAccountsSaved(_)
            | Message::ConfirmRegion
            | Message::CancelRegion
            | Message::RegionSaved(_) => self.update_account(message),
            Message::Theme(choice) => Action::Theme(choice),
            Message::Trailers(place) => {
                self.trailers = place;
                Action::Trailers(place)
            }
            Message::OpenFolder => {
                open(&self.settings.data_dir);
                Action::None
            }
            Message::OpenPrivacy => {
                open(PRIVACY_PAGE);
                Action::None
            }
            Message::OpenConfig => {
                open(self.settings.data_dir.join("config.toml"));
                Action::None
            }
            Message::ClearCache => {
                let gamepalate = Arc::clone(&self.gamepalate);
                self.cache_bytes = None;
                Action::Run(Task::perform(
                    async move {
                        gamepalate.clear_image_cache();
                        gamepalate.image_cache_bytes()
                    },
                    Message::CacheMeasured,
                ))
            }
            Message::CacheMeasured(bytes) => {
                self.cache_bytes = Some(bytes);
                Action::None
            }
            Message::SteamClient(read) => {
                if self.steam_client.saving || self.settings.steam_client_hours == Some(read) {
                    return Action::None;
                }
                self.steam_client = Answer {
                    saving: true,
                    error: None,
                };
                let dir = self.settings.data_dir.clone();
                Action::Run(Task::perform(
                    async move { answer_steam_client(&dir, read).map_err(|error| error_chain(&error)) },
                    Message::SteamClientSaved,
                ))
            }
            Message::SteamClientSaved(Ok(())) => {
                self.steam_client.saving = false;
                Action::Reopen
            }
            Message::SteamClientSaved(Err(error)) => {
                self.steam_client = Answer {
                    saving: false,
                    error: Some(error),
                };
                Action::None
            }
            Message::ConfigInput(..)
            | Message::SaveConfig(_)
            | Message::ResetConfig(_)
            | Message::SetConfig(..)
            | Message::ConfigSaved(..)
            | Message::Flushed(_)
            | Message::Tick(_) => self.update_config(message),
            Message::Install => Action::InstallNewVersion,
            Message::CheckNow => Action::CheckNewVersion,
            Message::CheckAtStartup(check) => Action::CheckAtStartup(check),
            Message::OpenRelease(page) => {
                open(page);
                Action::None
            }
            Message::ExportCatalog { with_archive } => {
                if matches!(self.export, Export::Running(_)) {
                    return Action::None;
                }
                self.export = Export::Running(with_archive);
                let dir = self.settings.data_dir.clone();
                Action::Run(Task::perform(
                    async move {
                        let file = export_catalog(&dir, &export_folder(&dir), with_archive)
                            .await
                            .map_err(|error| error_chain(&error))?;
                        let bytes = std::fs::metadata(&file).map_or(0, |meta| meta.len());
                        Ok((file, bytes))
                    },
                    move |result| Message::CatalogExported(with_archive, result),
                ))
            }
            Message::CatalogExported(with_archive, Ok((file, bytes))) => {
                self.export = Export::Idle;
                if let Some(folder) = file.parent() {
                    open(folder);
                }
                Action::Run(self.toasts.show(
                    exported_text(with_archive, bytes),
                    false,
                    Message::HideToast,
                ))
            }
            Message::CatalogExported(with_archive, Err(error)) => {
                self.export = Export::Failed(with_archive, error);
                Action::None
            }
            Message::HideToast(id) => {
                self.toasts.hide(id);
                Action::None
            }
            Message::Back => self.close(),
            Message::Escape => {
                if self.confirming.is_some() {
                    return self.update(Message::CancelRegion);
                }
                self.close()
            }
        }
    }

    fn close(&mut self) -> Action {
        Action::Close(self.back, self.leave())
    }

    fn measure_cache(&self) -> Task<Message> {
        let gamepalate = Arc::clone(&self.gamepalate);
        Task::perform(
            async move { gamepalate.image_cache_bytes() },
            Message::CacheMeasured,
        )
    }

    pub fn view<'a>(
        &'a self,
        theme: ThemeChoice,
        new_versions: &'a NewVersions,
        updating: bool,
    ) -> Element<'a, Message> {
        let account = group(
            "Account",
            column![
                self.account_line(Field::SteamId),
                self.account_line(Field::Key),
            ]
            .spacing(12),
        );
        let region = group("Store region", self.region_line());
        let trailers = |label, place| {
            radio(label, place, Some(self.trailers), Message::Trailers)
                .size(16)
                .text_size(font::BAR_SIZE)
        };
        let appearance = group(
            "Appearance",
            column![
                setting(
                    "Theme",
                    row![
                        radio("Light", ThemeChoice::Light, Some(theme), Message::Theme)
                            .size(16)
                            .text_size(font::BAR_SIZE),
                        radio("Dark", ThemeChoice::Dark, Some(theme), Message::Theme)
                            .size(16)
                            .text_size(font::BAR_SIZE),
                    ]
                    .spacing(24)
                    .into(),
                    None,
                ),
                setting(
                    "Trailers",
                    row![
                        trailers("First", TrailerPlace::First),
                        trailers("Among screenshots", TrailerPlace::Spread),
                        trailers("Last", TrailerPlace::Last),
                    ]
                    .spacing(24)
                    .wrap()
                    .vertical_spacing(12)
                    .into(),
                    None,
                ),
            ]
            .spacing(12),
        );
        let taste = group("Taste", self.config_lines(&TASTE));
        let discover = group("Discover", self.config_lines(&DISCOVER));
        let corrections = group("Corrections", self.config_lines(&CORRECTIONS));
        let data = group(
            "Data",
            column![
                setting(
                    "Folder",
                    value(path_text(&self.settings.data_dir)),
                    Some(link("Open folder", Message::OpenFolder)),
                ),
                setting(
                    "Image cache",
                    value(cache_text(
                        self.cache_bytes,
                        self.settings.image_cache_max_bytes
                    )),
                    self.cache_bytes
                        .is_some_and(|bytes| bytes > 0)
                        .then(|| link("Clear", Message::ClearCache)),
                ),
                self.steam_client_line(),
                column![].push(self.steam_accounts_line()),
                setting(
                    "Catalog",
                    value(catalog_text(
                        self.settings.catalog_games,
                        &format::when(
                            self.settings.tags_updated_at,
                            Timestamp(jiff::Timestamp::now().as_millisecond()),
                        ),
                    )),
                    export_links(&self.export, updating),
                ),
                setting(
                    "Advanced",
                    column![
                        link("Open config.toml", Message::OpenConfig),
                        text(CONFIG_NOTE).size(font::NOTE_SIZE).style(style::muted),
                    ]
                    .spacing(4)
                    .into(),
                    None,
                ),
            ]
            .spacing(12),
        );
        let error = self.error.as_ref().map(|error| {
            container(text(error.clone()).size(font::BAR_SIZE).style(text::danger))
                .padding(padding::bottom(32))
        });

        let page = scrollable(
            container(
                column![
                    column![].push(error),
                    column![
                        about(new_versions),
                        account,
                        region,
                        appearance,
                        taste,
                        discover,
                        corrections,
                        data,
                    ]
                    .spacing(32),
                ]
                .width(Fill)
                .max_width(COLUMN_WIDTH),
            )
            .padding(24)
            .center_x(Fill),
        )
        .height(Fill);
        #[cfg(feature = "studio")]
        let page = page.id("settings-page");

        let toast = self.toasts.view(Message::Back);

        column![title_bar(), style::separator(), stack![page].push(toast)].into()
    }

    fn steam_client_line(&self) -> Element<'_, Message> {
        let Some(file) = &self.settings.steam_client_file else {
            return setting("Steam app", value("Not found on this PC".to_string()), None);
        };
        let choice = |label, read| {
            radio(
                label,
                read,
                self.settings.steam_client_hours,
                Message::SteamClient,
            )
            .size(16)
            .text_size(font::BAR_SIZE)
        };
        let error = self.steam_client.error.as_ref().map(|error| {
            text(error.clone())
                .size(font::NOTE_SIZE)
                .style(text::danger)
        });

        setting(
            "Steam app",
            column![
                row![choice("Read", true), choice("Don't read", false)].spacing(24),
                text(steam_client_note(&path_text(file)))
                    .size(font::NOTE_SIZE)
                    .style(style::muted),
            ]
            .push(error)
            .spacing(4)
            .into(),
            None,
        )
    }
}

impl Fields {
    fn of(settings: &settings::Settings) -> Fields {
        let values = TASTE
            .iter()
            .chain(&DISCOVER)
            .chain(&CORRECTIONS)
            .filter_map(|&key| match key.value(&settings.config) {
                ConfigValue::Flag(_) => None,
                current => Some((
                    key,
                    Value {
                        text: value_input(current),
                        ..Value::default()
                    },
                )),
            })
            .collect();

        let accounts = listed_accounts(settings);

        Fields {
            values,
            steam_id: Account::showing(steam_id_text(&accounts, settings)),
            accounts,
            key: Account::default(),
            region: RegionMenu::default(),
        }
    }

    fn refresh(&mut self, settings: &settings::Settings) {
        for (key, value) in &mut self.values {
            let current = key.value(&settings.config);
            if value.changed_at.is_none()
                && !value.saving
                && value.error.is_none()
                && parse_value(*key, &value.text) != Some(current)
            {
                value.text = value_input(current);
            }
        }
        for field in [Field::SteamId, Field::Key] {
            let account = self.account_mut(field);
            if account.saving {
                *account = Account::showing(saved_text(field, settings));
            }
        }
        self.region.saving = false;
    }
}

fn key_message(event: keyboard::Event) -> Option<Message> {
    match event {
        keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            ..
        } => Some(Message::Escape),
        _ => None,
    }
}

fn steam_client_note(file: &str) -> String {
    format!("The hours of games you don't own, from {file}")
}

fn cache_text(bytes: Option<u64>, max: u64) -> String {
    match bytes {
        None => "Measuring…".to_string(),
        Some(bytes) => format!("{} MB of {} MB", bytes.div_ceil(MEGABYTE), max / MEGABYTE),
    }
}

fn title_bar<'a>() -> Element<'a, Message> {
    let back = tip(
        button(
            container(
                text(BACK)
                    .font(font::ICONS)
                    .size(font::icon(14.0))
                    .width(Fill)
                    .height(Fill)
                    .center(),
            )
            .width(40)
            .height(40),
        )
        .padding(0)
        .style(style::window_button)
        .on_press(Message::Back)
        .into(),
        "Back (Esc)".to_string(),
    );

    container(
        row![
            back,
            text("Settings").font(font::SEMIBOLD).size(font::INFO_SIZE)
        ]
        .spacing(12)
        .align_y(Center),
    )
    .padding([8, 12])
    .width(Fill)
    .into()
}

fn tip<'a>(content: Element<'a, Message>, label: String) -> Element<'a, Message> {
    tooltip(
        content,
        container(text(label).size(font::NOTE_SIZE))
            .padding([6, 10])
            .style(style::popup),
        tooltip::Position::Bottom,
    )
    .into()
}

fn group<'a>(title: &'a str, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    column![
        text(title).size(font::PRICE_SIZE).font(font::SEMIBOLD),
        content.into(),
    ]
    .spacing(14)
    .into()
}

fn setting<'a>(
    label: &'a str,
    content: Element<'a, Message>,
    action: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    row![
        container(text(label).size(font::BAR_SIZE).style(style::muted)).width(LABEL_WIDTH),
        container(content).width(Fill),
    ]
    .push(action)
    .spacing(16)
    .align_y(Center)
    .into()
}

fn about(new_versions: &NewVersions) -> Element<'_, Message> {
    let offer =
        new_versions
            .offer()
            .zip(new_versions.available())
            .map(|((offer, enabled), new)| {
                let page = Message::OpenRelease(new.release_page.clone());
                let (label, message) = match offer {
                    Offer::Install => ("Install", Message::Install),
                    Offer::OpenReleasePage => ("Open release page", page.clone()),
                };
                row![
                    button(text(label).size(font::BAR_SIZE))
                        .style(style::primary)
                        .padding([8, 20])
                        .on_press_maybe(enabled.then_some(message)),
                ]
                .push((offer == Offer::Install).then(|| link("What's new", page)))
                .spacing(16)
                .align_y(Center)
            });
    let problem = new_versions
        .problem_text()
        .map(|problem| text(problem).size(font::NOTE_SIZE).style(text::danger));
    let check = Some(new_versions.check_at_startup());
    let choice = |label, flag| {
        radio(label, flag, check, Message::CheckAtStartup)
            .size(16)
            .text_size(font::BAR_SIZE)
    };

    group(
        "About",
        column![
            setting(
                "Version",
                column![value(new_versions.version_text())]
                    .push(offer)
                    .push(problem)
                    .spacing(8)
                    .into(),
                None,
            ),
            setting(
                "New versions",
                row![
                    choice("Check at startup", true),
                    choice("Don't check", false)
                ]
                .spacing(24)
                .into(),
                Some(link("Check now", Message::CheckNow)),
            ),
        ]
        .spacing(12),
    )
}

fn catalog_text(games: usize, tags_updated: &str) -> String {
    format!(
        "{} games · tags {tags_updated}",
        format::count(games as u32)
    )
}

fn exported_text(with_archive: bool, bytes: u64) -> String {
    if with_archive {
        format!(
            "Catalog and archive exported · {} MB",
            bytes.div_ceil(MEGABYTE)
        )
    } else {
        "Catalog exported".to_string()
    }
}

fn export_links(export: &Export, updating: bool) -> Option<Element<'_, Message>> {
    if updating {
        return None;
    }
    let slot = |with_archive: bool, label: &'static str| -> Element<'_, Message> {
        let message = Message::ExportCatalog { with_archive };
        match export {
            Export::Running(running) if *running == with_archive => text("Exporting…")
                .size(font::BAR_SIZE)
                .style(style::muted)
                .into(),
            Export::Failed(failed, error) if *failed == with_archive => button(
                text(error.as_str())
                    .size(font::BAR_SIZE)
                    .style(text::danger),
            )
            .padding(0)
            .style(style::link)
            .on_press(message)
            .into(),
            _ => link(label, message),
        }
    };
    Some(
        row![slot(false, "Export"), slot(true, "Export with archive")]
            .spacing(16)
            .align_y(Center)
            .into(),
    )
}

fn value<'a>(shown: String) -> Element<'a, Message> {
    text(shown).size(font::BAR_SIZE).into()
}

fn link(label: &str, message: Message) -> Element<'_, Message> {
    button(text(label).size(font::BAR_SIZE))
        .padding(0)
        .style(style::link)
        .on_press(message)
        .into()
}

#[cfg(test)]
impl Settings {
    pub fn seen(&self) -> super::Seen {
        super::Seen {
            facade: Arc::clone(&self.gamepalate),
            showcase: None,
            playtime_rows: Vec::new(),
            games: Vec::new(),
            selected: None,
        }
    }
}

#[cfg(test)]
mod fixtures {
    use gamepalate_app::SteamId;

    pub(super) const ID: SteamId = SteamId(76_561_198_000_000_000);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_says_how_many_games_and_when_its_tags_were_read() {
        assert_eq!(
            catalog_text(115_668, "28 Oct"),
            "115,668 games · tags 28 Oct"
        );
    }

    #[test]
    fn export_is_offered_at_rest_and_not_during_an_update() {
        let failed = |with_archive| Export::Failed(with_archive, "Disk full".to_string());
        for export in [
            Export::Idle,
            Export::Running(false),
            Export::Running(true),
            failed(false),
            failed(true),
        ] {
            assert!(export_links(&export, false).is_some());
            assert!(export_links(&export, true).is_none());
        }
    }

    #[test]
    fn the_toast_has_the_weight_only_with_the_archive() {
        assert_eq!(exported_text(false, 27 * MEGABYTE), "Catalog exported");
        assert_eq!(
            exported_text(true, 169 * MEGABYTE + 1),
            "Catalog and archive exported · 170 MB"
        );
    }

    #[test]
    fn the_cache_is_in_megabytes_of_the_maximum() {
        assert_eq!(cache_text(None, 300 * MEGABYTE), "Measuring…");
        assert_eq!(cache_text(Some(0), 300 * MEGABYTE), "0 MB of 300 MB");
        assert_eq!(
            cache_text(Some(212 * MEGABYTE - 10), 300 * MEGABYTE),
            "212 MB of 300 MB"
        );
    }

    #[test]
    fn only_saves_ask_the_others_to_reopen() {
        assert!(Message::ConfigSaved(ConfigKey::Count, Ok(())).changed_data());
        assert!(Message::Flushed(true).changed_data());
        assert!(Message::Saved(Field::SteamId, Ok(())).changed_data());
        assert!(!Message::Flushed(false).changed_data());
        assert!(!Message::ConfigSaved(ConfigKey::Count, Err(String::new())).changed_data());
        assert!(!Message::Back.changed_data());
    }

    #[test]
    fn escape_is_the_only_key() {
        let pressed = |key: Key| keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        };

        assert!(matches!(
            key_message(pressed(Key::Named(Named::Escape))),
            Some(Message::Escape)
        ));
        assert!(key_message(pressed(Key::Character("1".into()))).is_none());
    }
}
