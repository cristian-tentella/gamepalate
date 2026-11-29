use std::collections::HashMap;

use gamepalate_core::{ids::AppId, timestamp::Timestamp};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    images::ASSETS_BASE_URL,
    items::BATCH_SIZE,
    transport::{Get, SteamError, parse},
};

const ITEMS_ENDPOINT: &str = "IStoreBrowseService/GetItems/v1";
const CATEGORIES_ENDPOINT: &str = "IStoreBrowseService/GetStoreCategories/v1";
const SUCCESS: u32 = 1;
const ITALIAN: i32 = 3;
const FULL_CONTROLLER: u32 = 28;
const PARTIAL_CONTROLLER: u32 = 18;
const SCREENSHOT_SIZE: &str = ".1920x1080";
const THUMBNAIL_SIZE: &str = ".116x65";
const TRAILERS_BASE_URL: &str = "https://video.akamai.steamstatic.com/store_trailers/";
const DASH_AV1: &str = "dash_av1";

#[derive(Debug, Clone, PartialEq)]
pub struct ItemDetails {
    pub short_description: Option<String>,
    pub developers: Vec<String>,
    pub release_date: Option<Timestamp>,
    pub header_url: Option<String>,
    pub screenshot_urls: Vec<String>,
    pub trailers: Vec<Trailer>,
    pub player_categories: Vec<u32>,
    pub controller: Option<Controller>,
    pub italian: Option<Italian>,
    pub steam_deck: Option<SteamDeck>,
    pub is_early_access: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trailer {
    pub name: String,
    pub poster_url: Option<String>,
    pub thumbnail_url: Option<String>,
    pub manifest_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Controller {
    Full,
    Partial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Italian {
    pub subtitles: bool,
    pub audio: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamDeck {
    Unsupported,
    Playable,
    Verified,
}

#[derive(Deserialize)]
struct DetailsEnvelope {
    response: DetailsResponse,
}

#[derive(Deserialize)]
struct DetailsResponse {
    #[serde(default)]
    store_items: Vec<SteamDetails>,
}

#[derive(Deserialize)]
struct SteamDetails {
    success: u32,
    basic_info: Option<BasicInfo>,
    release: Option<Release>,
    assets: Option<Assets>,
    screenshots: Option<Screenshots>,
    trailers: Option<Trailers>,
    #[serde(default)]
    categories: Categories,
    #[serde(default)]
    supported_languages: Vec<Language>,
    platforms: Option<Platforms>,
    #[serde(default)]
    is_early_access: bool,
}

#[derive(Deserialize)]
struct BasicInfo {
    short_description: Option<String>,
    #[serde(default)]
    developers: Vec<Named>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Release {
    steam_release_date: Option<i64>,
}

#[derive(Deserialize)]
struct Assets {
    asset_url_format: Option<String>,
    header: Option<String>,
    library_capsule: Option<String>,
    small_capsule: Option<String>,
}

/// Where one game's pictures are, read from GetItems: a game made or changed lately keeps them
/// under a hash, where the old addresses of `images.rs` don't reach.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtUrls {
    /// The portrait capsule of the library, 600×900.
    pub capsule: Option<String>,
    /// The header of the store page, 460×215.
    pub header: Option<String>,
    /// The small capsule of the store lists, 231×87.
    pub small: Option<String>,
}

#[derive(Deserialize)]
struct CapsulesEnvelope {
    response: CapsulesResponse,
}

#[derive(Deserialize)]
struct CapsulesResponse {
    #[serde(default)]
    store_items: Vec<CapsuleItem>,
}

#[derive(Deserialize)]
struct CapsuleItem {
    id: u32,
    success: u32,
    assets: Option<Assets>,
}

#[derive(Deserialize)]
struct Screenshots {
    #[serde(default)]
    all_ages_screenshots: Vec<ScreenshotFile>,
    #[serde(default)]
    mature_content_screenshots: Vec<ScreenshotFile>,
}

#[derive(Deserialize)]
struct ScreenshotFile {
    filename: String,
    #[serde(default)]
    ordinal: u32,
}

#[derive(Deserialize)]
struct Trailers {
    #[serde(default)]
    highlights: Vec<SteamTrailer>,
}

#[derive(Deserialize)]
struct SteamTrailer {
    trailer_name: String,
    trailer_url_format: Option<String>,
    screenshot_full: Option<String>,
    screenshot_medium: Option<String>,
    #[serde(default)]
    adaptive_trailers: Vec<AdaptiveTrailer>,
}

#[derive(Deserialize)]
struct AdaptiveTrailer {
    cdn_path: String,
    encoding: String,
}

#[derive(Default, Deserialize)]
struct Categories {
    #[serde(default)]
    supported_player_categoryids: Vec<u32>,
    #[serde(default)]
    controller_categoryids: Vec<u32>,
}

#[derive(Deserialize)]
struct Language {
    elanguage: i32,
    #[serde(default)]
    supported: bool,
    #[serde(default)]
    subtitles: bool,
    #[serde(default)]
    full_audio: bool,
}

#[derive(Deserialize)]
struct Platforms {
    steam_deck_compat_category: Option<u32>,
}

#[derive(Deserialize)]
struct CategoriesEnvelope {
    response: CategoriesResponse,
}

#[derive(Deserialize)]
struct CategoriesResponse {
    #[serde(default)]
    categories: Vec<StoreCategory>,
}

#[derive(Deserialize)]
struct StoreCategory {
    categoryid: u32,
    display_name: String,
}

pub async fn get_item_details<S: Get>(
    transport: &S,
    id: AppId,
    language: &str,
    country_code: &str,
) -> Result<Option<ItemDetails>, SteamError> {
    let input = json!({
        "ids": [{ "appid": id.0 }],
        "context": { "language": language, "country_code": country_code },
        "data_request": {
            "include_assets": true,
            "include_basic_info": true,
            "include_release": true,
            "include_screenshots": true,
            "include_trailers": true,
            "include_platforms": true,
            "include_supported_languages": true,
        },
    })
    .to_string();

    let value = transport
        .get(ITEMS_ENDPOINT, &[("input_json", &input)], false)
        .await?;
    parse_details(value)
}

pub async fn get_art_urls<S: Get>(
    transport: &S,
    ids: &[AppId],
    language: &str,
    country_code: &str,
) -> Result<HashMap<AppId, ArtUrls>, SteamError> {
    let mut urls = HashMap::new();
    for batch in ids.chunks(BATCH_SIZE) {
        let input = json!({
            "ids": batch.iter().map(|id| json!({ "appid": id.0 })).collect::<Vec<_>>(),
            "context": { "language": language, "country_code": country_code },
            "data_request": { "include_assets": true },
        })
        .to_string();

        let value = transport
            .get(ITEMS_ENDPOINT, &[("input_json", &input)], false)
            .await?;
        urls.extend(parse_art(value)?);
    }
    Ok(urls)
}

pub async fn get_store_categories<S: Get>(
    transport: &S,
    language: &str,
) -> Result<HashMap<u32, String>, SteamError> {
    let value = transport
        .get(CATEGORIES_ENDPOINT, &[("language", language)], false)
        .await?;
    parse_categories(value)
}

fn parse_details(value: Value) -> Result<Option<ItemDetails>, SteamError> {
    let envelope: DetailsEnvelope = parse(ITEMS_ENDPOINT, value)?;

    Ok(envelope
        .response
        .store_items
        .into_iter()
        .next()
        .filter(|item| item.success == SUCCESS)
        .map(to_details))
}

fn parse_art(value: Value) -> Result<Vec<(AppId, ArtUrls)>, SteamError> {
    let envelope: CapsulesEnvelope = parse(ITEMS_ENDPOINT, value)?;

    Ok(envelope
        .response
        .store_items
        .into_iter()
        .filter(|item| item.success == SUCCESS)
        .filter_map(|item| {
            let assets = item.assets?;
            let format = assets.asset_url_format?;
            let url = |file: Option<String>| file.map(|file| asset_url(format.clone(), &file));
            let art = ArtUrls {
                capsule: url(assets.library_capsule),
                header: url(assets.header),
                small: url(assets.small_capsule),
            };
            (art != ArtUrls::default()).then_some((AppId(item.id), art))
        })
        .collect())
}

fn parse_categories(value: Value) -> Result<HashMap<u32, String>, SteamError> {
    let envelope: CategoriesEnvelope = parse(CATEGORIES_ENDPOINT, value)?;

    Ok(envelope
        .response
        .categories
        .into_iter()
        .map(|category| (category.categoryid, category.display_name))
        .collect())
}

fn to_details(item: SteamDetails) -> ItemDetails {
    let (short_description, developers) = match item.basic_info {
        Some(info) => (
            info.short_description
                .filter(|description| !description.is_empty()),
            info.developers
                .into_iter()
                .map(|named| named.name)
                .collect(),
        ),
        None => (None, Vec::new()),
    };
    let controllers = &item.categories.controller_categoryids;
    let controller = if controllers.contains(&FULL_CONTROLLER) {
        Some(Controller::Full)
    } else if controllers.contains(&PARTIAL_CONTROLLER) {
        Some(Controller::Partial)
    } else {
        None
    };

    ItemDetails {
        short_description,
        developers,
        release_date: item
            .release
            .and_then(|release| release.steam_release_date)
            .map(|seconds| Timestamp(seconds * 1000)),
        header_url: item.assets.and_then(header_url),
        screenshot_urls: item
            .screenshots
            .map(|screenshots| {
                let mut files = screenshots.all_ages_screenshots;
                files.extend(screenshots.mature_content_screenshots);
                files.sort_by_key(|file| file.ordinal);
                files
                    .into_iter()
                    .map(|file| screenshot_url(&file.filename))
                    .collect()
            })
            .unwrap_or_default(),
        trailers: item
            .trailers
            .map(|trailers| {
                trailers
                    .highlights
                    .into_iter()
                    .filter_map(trailer)
                    .collect()
            })
            .unwrap_or_default(),
        controller,
        player_categories: item.categories.supported_player_categoryids,
        italian: item
            .supported_languages
            .iter()
            .find(|language| language.elanguage == ITALIAN && language.supported)
            .map(|language| Italian {
                subtitles: language.subtitles,
                audio: language.full_audio,
            }),
        steam_deck: match item
            .platforms
            .and_then(|platforms| platforms.steam_deck_compat_category)
        {
            Some(1) => Some(SteamDeck::Unsupported),
            Some(2) => Some(SteamDeck::Playable),
            Some(3) => Some(SteamDeck::Verified),
            _ => None,
        },
        is_early_access: item.is_early_access,
    }
}

pub fn original_screenshot(url: &str) -> Option<String> {
    resized_screenshot(url, "")
}

pub fn thumbnail_screenshot(url: &str) -> Option<String> {
    resized_screenshot(url, THUMBNAIL_SIZE)
}

fn resized_screenshot(url: &str, size: &str) -> Option<String> {
    let (path, query) = url
        .split_once('?')
        .map_or((url, None), |(path, query)| (path, Some(query)));
    let name = path.strip_suffix(&format!("{SCREENSHOT_SIZE}.jpg"))?;

    Some(match query {
        Some(query) => format!("{name}{size}.jpg?{query}"),
        None => format!("{name}{size}.jpg"),
    })
}

fn screenshot_url(filename: &str) -> String {
    let (path, query) = filename
        .split_once('?')
        .map_or((filename, None), |(path, query)| (path, Some(query)));
    let mut url = format!("{ASSETS_BASE_URL}{path}");
    if let Some(name) = path.strip_suffix(".jpg") {
        url = format!("{ASSETS_BASE_URL}{name}{SCREENSHOT_SIZE}.jpg");
    }
    if let Some(query) = query {
        url.push('?');
        url.push_str(query);
    }
    url
}

fn trailer(trailer: SteamTrailer) -> Option<Trailer> {
    let manifest = trailer
        .adaptive_trailers
        .into_iter()
        .find(|adaptive| adaptive.encoding == DASH_AV1)?;
    let format = trailer.trailer_url_format;
    let url = |file: Option<String>| {
        format
            .clone()
            .zip(file)
            .map(|(format, file)| asset_url(format, &file))
    };
    let poster_url = url(trailer
        .screenshot_full
        .or(trailer.screenshot_medium.clone()));
    let thumbnail_url = url(trailer.screenshot_medium).or_else(|| poster_url.clone());

    Some(Trailer {
        name: trailer.trailer_name,
        poster_url,
        thumbnail_url,
        manifest_url: format!("{TRAILERS_BASE_URL}{}", manifest.cdn_path),
    })
}

fn header_url(assets: Assets) -> Option<String> {
    Some(asset_url(assets.asset_url_format?, &assets.header?))
}

fn asset_url(format: String, file: &str) -> String {
    format!("{ASSETS_BASE_URL}{}", format.replace("${FILENAME}", file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(item: Value) -> Option<ItemDetails> {
        parse_details(json!({ "response": { "store_items": [item] } })).unwrap()
    }

    #[test]
    fn reads_a_complete_item() {
        let details = one(json!({
            "id": 1_369_630,
            "success": 1,
            "basic_info": {
                "short_description": "A gothic action RPG.",
                "developers": [{ "name": "Live Wire" }, { "name": "Adglobe" }],
                "publishers": [{ "name": "Binary Haze" }],
            },
            "release": { "steam_release_date": 1_624_233_600 },
            "assets": {
                "asset_url_format": "steam/apps/1369630/abc123/${FILENAME}?t=1",
                "header": "header.jpg",
            },
            "screenshots": { "all_ages_screenshots": [
                { "filename": "steam/apps/1369630/ss_1.jpg", "ordinal": 0 },
                { "filename": "steam/apps/1369630/ss_2.jpg", "ordinal": 1 },
            ] },
            "categories": {
                "supported_player_categoryids": [2],
                "controller_categoryids": [18, 28],
            },
            "supported_languages": [
                { "elanguage": 0, "supported": true, "full_audio": true },
                { "elanguage": 3, "supported": true, "subtitles": true },
            ],
            "platforms": { "steam_deck_compat_category": 3 },
        }));

        assert_eq!(
            details,
            Some(ItemDetails {
                short_description: Some("A gothic action RPG.".to_string()),
                developers: vec!["Live Wire".to_string(), "Adglobe".to_string()],
                release_date: Some(Timestamp(1_624_233_600_000)),
                header_url: Some(format!(
                    "{ASSETS_BASE_URL}steam/apps/1369630/abc123/header.jpg?t=1"
                )),
                screenshot_urls: vec![
                    format!("{ASSETS_BASE_URL}steam/apps/1369630/ss_1.1920x1080.jpg"),
                    format!("{ASSETS_BASE_URL}steam/apps/1369630/ss_2.1920x1080.jpg"),
                ],
                trailers: Vec::new(),
                player_categories: vec![2],
                controller: Some(Controller::Full),
                italian: Some(Italian {
                    subtitles: true,
                    audio: false,
                }),
                steam_deck: Some(SteamDeck::Verified),
                is_early_access: false,
            })
        );
    }

    #[test]
    fn reads_the_early_access_flag() {
        let details = one(json!({
            "id": 1_086_940,
            "success": 1,
            "is_early_access": true,
        }));

        assert!(details.unwrap().is_early_access);
    }

    #[test]
    fn mature_screenshots_are_read_too_in_their_order() {
        let details = one(json!({
            "id": 2_166_060,
            "success": 1,
            "screenshots": {
                "all_ages_screenshots": [{ "filename": "steam/apps/2166060/ss_2.jpg", "ordinal": 2 }],
                "mature_content_screenshots": [
                    { "filename": "steam/apps/2166060/ss_1.jpg", "ordinal": 1 },
                    { "filename": "steam/apps/2166060/ss_3.jpg", "ordinal": 3 },
                ],
            },
        }))
        .unwrap();

        assert_eq!(
            details.screenshot_urls,
            [1, 2, 3].map(|n| format!("{ASSETS_BASE_URL}steam/apps/2166060/ss_{n}.1920x1080.jpg"))
        );
    }

    #[test]
    fn missing_fields_are_empty() {
        let details = one(json!({ "id": 620, "success": 1 }));

        assert_eq!(
            details,
            Some(ItemDetails {
                short_description: None,
                developers: Vec::new(),
                release_date: None,
                header_url: None,
                screenshot_urls: Vec::new(),
                trailers: Vec::new(),
                player_categories: Vec::new(),
                controller: None,
                italian: None,
                steam_deck: None,
                is_early_access: false,
            })
        );
    }

    #[test]
    fn an_empty_description_is_none() {
        let details = one(json!({
            "success": 1,
            "basic_info": { "short_description": "" },
        }));

        assert_eq!(details.unwrap().short_description, None);
    }

    #[test]
    fn partial_controller_and_playable_deck() {
        let details = one(json!({
            "success": 1,
            "categories": { "controller_categoryids": [18] },
            "platforms": { "steam_deck_compat_category": 2 },
        }))
        .unwrap();

        assert_eq!(details.controller, Some(Controller::Partial));
        assert_eq!(details.steam_deck, Some(SteamDeck::Playable));
    }

    #[test]
    fn italian_listed_but_not_supported_is_none() {
        let details = one(json!({
            "success": 1,
            "supported_languages": [{ "elanguage": 3, "supported": false, "subtitles": true }],
            "platforms": { "steam_deck_compat_category": 0 },
        }))
        .unwrap();

        assert_eq!(details.italian, None);
        assert_eq!(details.steam_deck, None);
    }

    #[test]
    fn an_additional_language_does_not_break_the_page() {
        let details = one(json!({
            "success": 1,
            "supported_languages": [
                { "elanguage": 3, "eadditionallanguage": -1, "supported": true, "subtitles": true },
                { "elanguage": -1, "eadditionallanguage": 22, "supported": true },
            ],
        }))
        .unwrap();

        assert_eq!(
            details.italian,
            Some(Italian {
                subtitles: true,
                audio: false,
            })
        );
    }

    #[test]
    fn the_original_screenshot_drops_the_size() {
        assert_eq!(
            original_screenshot(&format!(
                "{ASSETS_BASE_URL}steam/apps/692850/ss_63cc.1920x1080.jpg?t=1793353694"
            ))
            .unwrap(),
            format!("{ASSETS_BASE_URL}steam/apps/692850/ss_63cc.jpg?t=1793353694")
        );
        assert_eq!(
            original_screenshot("https://example.com/ss_1.1920x1080.jpg").unwrap(),
            "https://example.com/ss_1.jpg"
        );
        assert_eq!(original_screenshot("https://example.com/header.jpg"), None);
    }

    #[test]
    fn the_thumbnail_screenshot_is_the_small_size() {
        assert_eq!(
            thumbnail_screenshot("https://example.com/ss_1.1920x1080.jpg?t=1").unwrap(),
            "https://example.com/ss_1.116x65.jpg?t=1"
        );
        assert_eq!(thumbnail_screenshot("https://example.com/header.jpg"), None);
    }

    #[test]
    fn an_item_without_a_store_page_is_none() {
        assert_eq!(one(json!({ "id": 3, "success": 15 })), None);
        assert_eq!(parse_details(json!({ "response": {} })).unwrap(), None);
    }

    #[test]
    fn a_wrong_shape_is_an_error() {
        let result =
            parse_details(json!({ "response": { "store_items": [{ "success": "yes" }] } }));

        assert!(matches!(result, Err(SteamError::Shape { .. })));
    }

    #[test]
    fn reads_the_category_names() {
        let names = parse_categories(json!({ "response": { "categories": [
            { "categoryid": 2, "type": 0, "display_name": "Single-player" },
            { "categoryid": 38, "type": 0, "display_name": "Online Co-op" },
        ] } }))
        .unwrap();

        assert_eq!(names.len(), 2);
        assert_eq!(names[&2], "Single-player");
        assert_eq!(names[&38], "Online Co-op");
    }

    #[test]
    fn a_screenshot_asks_for_at_most_full_hd_and_keeps_the_query() {
        assert_eq!(
            screenshot_url("steam/apps/692850/ss_63cc.jpg?t=1793353694"),
            format!("{ASSETS_BASE_URL}steam/apps/692850/ss_63cc.1920x1080.jpg?t=1793353694")
        );
    }

    #[test]
    fn reads_the_pictures_with_a_hash_or_the_old_portrait() {
        let capsules = parse_art(json!({ "response": { "store_items": [
            { "id": 2_379_780, "success": 1, "assets": {
                "asset_url_format": "steam/apps/2379780/${FILENAME}?t=1",
                "library_capsule": "7a0f/library_capsule.jpg",
                "header": "d479/header.jpg",
                "small_capsule": "f952/capsule_231x87.jpg",
            } },
            { "id": 72_850, "success": 1, "assets": {
                "asset_url_format": "steam/apps/72850/${FILENAME}?t=2",
                "library_capsule": "portrait.png",
            } },
            { "id": 3, "success": 1, "assets": { "asset_url_format": "steam/apps/3/${FILENAME}" } },
            { "id": 4, "success": 1 },
            { "id": 5, "success": 2 },
        ] } }))
        .unwrap();

        assert_eq!(
            capsules,
            [
                (
                    AppId(2_379_780),
                    ArtUrls {
                        capsule: Some(format!(
                            "{ASSETS_BASE_URL}steam/apps/2379780/7a0f/library_capsule.jpg?t=1"
                        )),
                        header: Some(format!(
                            "{ASSETS_BASE_URL}steam/apps/2379780/d479/header.jpg?t=1"
                        )),
                        small: Some(format!(
                            "{ASSETS_BASE_URL}steam/apps/2379780/f952/capsule_231x87.jpg?t=1"
                        )),
                    }
                ),
                (
                    AppId(72_850),
                    ArtUrls {
                        capsule: Some(format!(
                            "{ASSETS_BASE_URL}steam/apps/72850/portrait.png?t=2"
                        )),
                        ..ArtUrls::default()
                    }
                ),
            ]
        );
    }

    struct FakeSteam {
        asked: std::sync::Mutex<Vec<usize>>,
    }

    impl Get for FakeSteam {
        fn get(
            &self,
            _endpoint: &str,
            params: &[(&str, &str)],
            _needs_key: bool,
        ) -> impl Future<Output = Result<Value, SteamError>> + Send {
            let input: Value = serde_json::from_str(params[0].1).unwrap();
            let ids = input["ids"].as_array().unwrap();
            self.asked.lock().unwrap().push(ids.len());
            let items: Vec<Value> = ids
                .iter()
                .map(|id| {
                    json!({ "id": id["appid"], "success": 1, "assets": {
                    "asset_url_format": "${FILENAME}",
                    "library_capsule": "portrait.png",
                } })
                })
                .collect();
            async move { Ok(json!({ "response": { "store_items": items } })) }
        }
    }

    #[tokio::test]
    async fn the_capsules_are_asked_in_batches() {
        let steam = FakeSteam {
            asked: std::sync::Mutex::new(Vec::new()),
        };
        let ids: Vec<AppId> = (1..=300).map(AppId).collect();

        let urls = get_art_urls(&steam, &ids, "english", "IT").await.unwrap();

        assert_eq!(*steam.asked.lock().unwrap(), [260, 40]);
        assert_eq!(urls.len(), 300);
        assert_eq!(
            urls[&AppId(1)].capsule,
            Some(format!("{ASSETS_BASE_URL}portrait.png"))
        );
    }

    #[test]
    fn a_screenshot_that_is_not_a_jpeg_stays_as_it_is() {
        assert_eq!(
            screenshot_url("steam/apps/1/ss_1.png?t=1"),
            format!("{ASSETS_BASE_URL}steam/apps/1/ss_1.png?t=1")
        );
    }

    fn trailers(trailers: Value) -> Vec<Trailer> {
        one(json!({ "id": 1, "success": 1, "trailers": trailers }))
            .unwrap()
            .trailers
    }

    fn hades() -> Value {
        json!({ "highlights": [
            {
                "trailer_name": "Hades - v1.0 Launch Trailer",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1600353465",
                "screenshot_full": "256801252/movie_full.jpg",
                "screenshot_medium": "256801252/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1145360/312686/b0312c49135823cc34946e98148abfb8da71f0fb/1750627549/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1145360/312686/b0312c49135823cc34946e98148abfb8da71f0fb/1750627549/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1145360/312686/b0312c49135823cc34946e98148abfb8da71f0fb/1750627549/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            },
            {
                "trailer_name": "Hades - v1.0 Gameplay Showcase",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1600353474",
                "screenshot_full": "256801288/movie_full.jpg",
                "screenshot_medium": "256801288/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1145360/312747/37b96035b5c9c7b12455eadc7bbc7d2b3afbd2fd/1750627553/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1145360/312747/37b96035b5c9c7b12455eadc7bbc7d2b3afbd2fd/1750627553/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1145360/312747/37b96035b5c9c7b12455eadc7bbc7d2b3afbd2fd/1750627553/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            },
            {
                "trailer_name": "Hades - Early Access Trailer",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1593023745",
                "screenshot_full": "256759357/movie_full.jpg",
                "screenshot_medium": "256759357/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1145360/238757/421575a200646e7cc71ed0cde4553b92cb1b5261/1750627523/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1145360/238757/421575a200646e7cc71ed0cde4553b92cb1b5261/1750627523/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1145360/238757/421575a200646e7cc71ed0cde4553b92cb1b5261/1750627523/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            }
        ] })
    }

    #[test]
    fn reads_the_highlighted_trailers_of_hades() {
        let trailers = trailers(hades());

        assert_eq!(trailers.len(), 3);
        assert_eq!(
            trailers[0],
            Trailer {
                name: "Hades - v1.0 Launch Trailer".to_string(),
                poster_url: Some(format!(
                    "{ASSETS_BASE_URL}steam/apps/256801252/movie_full.jpg?t=1600353465"
                )),
                thumbnail_url: Some(format!(
                    "{ASSETS_BASE_URL}steam/apps/256801252/movie.293x165.jpg?t=1600353465"
                )),
                manifest_url: "https://video.akamai.steamstatic.com/store_trailers/1145360/312686/b0312c49135823cc34946e98148abfb8da71f0fb/1750627549/dash_av1.mpd".to_string(),
            }
        );
    }

    #[test]
    fn keeps_the_order_of_the_six_trailers_of_baldurs_gate_3() {
        let trailers = trailers(json!({ "highlights": [
            {
                "trailer_name": "Baldur's Gate 3 - Accolades Trailer",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1702007645",
                "screenshot_full": "256987424/movie_full.jpg",
                "screenshot_medium": "256987424/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1086940/637951/59ca25b847b0e471638d1e2474acf71b068d57f0/1750615003/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1086940/637951/59ca25b847b0e471638d1e2474acf71b068d57f0/1750615003/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1086940/637951/59ca25b847b0e471638d1e2474acf71b068d57f0/1750615003/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            },
            {
                "trailer_name": "Baldur's Gate 3 - Launch Trailer",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1695393579",
                "screenshot_full": "256961600/movie_full.jpg",
                "screenshot_medium": "256961600/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1086940/593544/008e33be9c000c5fdb38e630f13b1d5917d4561d/1750615002/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1086940/593544/008e33be9c000c5fdb38e630f13b1d5917d4561d/1750615002/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1086940/593544/008e33be9c000c5fdb38e630f13b1d5917d4561d/1750615002/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            },
            {
                "trailer_name": "Baldur's Gate 3 - Release Teaser",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1692294107",
                "screenshot_full": "256957679/movie_full.jpg",
                "screenshot_medium": "256957679/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1086940/586640/b3d5692dc27af2874f96d23ff281523f26bd5476/1750614981/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1086940/586640/b3d5692dc27af2874f96d23ff281523f26bd5476/1750614981/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1086940/586640/b3d5692dc27af2874f96d23ff281523f26bd5476/1750614981/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            },
            {
                "trailer_name": "Baldur's Gate 3 - First Look at the City",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1692294111",
                "screenshot_full": "256952190/movie_full.jpg",
                "screenshot_medium": "256952190/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1086940/577019/052954500a03f7bfb69c9abf7c2969e00833b569/1750614972/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1086940/577019/052954500a03f7bfb69c9abf7c2969e00833b569/1750614972/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1086940/577019/052954500a03f7bfb69c9abf7c2969e00833b569/1750614972/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            },
            {
                "trailer_name": "Baldur's Gate 3 - Release Date Reveal Trailer",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1692294115",
                "screenshot_full": "256932354/movie_full.jpg",
                "screenshot_medium": "256932354/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1086940/542118/27157a92e289b26416759be7b45bdfcf159dfd49/1750614949/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1086940/542118/27157a92e289b26416759be7b45bdfcf159dfd49/1750614949/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1086940/542118/27157a92e289b26416759be7b45bdfcf159dfd49/1750614949/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            },
            {
                "trailer_name": "Baldur's Gate 3 - The Game Awards Trailer",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1692294120",
                "screenshot_full": "256920587/movie_full.jpg",
                "screenshot_medium": "256920587/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1086940/521182/53c2be911d121fc8ebda8bc9183e0fb55dbd53b7/1750614929/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1086940/521182/53c2be911d121fc8ebda8bc9183e0fb55dbd53b7/1750614929/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1086940/521182/53c2be911d121fc8ebda8bc9183e0fb55dbd53b7/1750614929/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            }
        ] }));

        let names: Vec<_> = trailers
            .iter()
            .map(|trailer| trailer.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "Baldur's Gate 3 - Accolades Trailer",
                "Baldur's Gate 3 - Launch Trailer",
                "Baldur's Gate 3 - Release Teaser",
                "Baldur's Gate 3 - First Look at the City",
                "Baldur's Gate 3 - Release Date Reveal Trailer",
                "Baldur's Gate 3 - The Game Awards Trailer",
            ]
        );
    }

    #[test]
    fn falls_back_to_the_medium_poster_and_ignores_the_other_trailers_of_portal_2() {
        let trailers = trailers(json!({
            "highlights": [
                {
                    "trailer_name": "Portal 2 E3 Demo (Excursion Funnels)",
                    "trailer_url_format": "steam/apps/${FILENAME}?t=1682715616",
                    "screenshot_medium": "5787/movie.293x165.jpg",
                    "adaptive_trailers": [
                        {
                            "cdn_path": "620/3746/0f4bee66d490b637707ac4fca3e850f2cc2d3b2a/1750108721/dash_av1.mpd",
                            "encoding": "dash_av1"
                        },
                        {
                            "cdn_path": "620/3746/0f4bee66d490b637707ac4fca3e850f2cc2d3b2a/1750108721/dash_h264.mpd",
                            "encoding": "dash_h264"
                        },
                        {
                            "cdn_path": "620/3746/0f4bee66d490b637707ac4fca3e850f2cc2d3b2a/1750108721/hls_264_master.m3u8",
                            "encoding": "hls_h264"
                        }
                    ]
                }
            ],
            "other_trailers": [
                {
                    "trailer_name": "Portal 2 Remix Trailer",
                    "trailer_url_format": "steam/apps/${FILENAME}?t=1683129612",
                    "screenshot_medium": "80822/movie.293x165.jpg",
                    "adaptive_trailers": [
                        {
                            "cdn_path": "620/5096/2bbd128dd4e1d90aa6f688fb91e6665a301f48c5/1750108756/dash_av1.mpd",
                            "encoding": "dash_av1"
                        },
                        {
                            "cdn_path": "620/5096/2bbd128dd4e1d90aa6f688fb91e6665a301f48c5/1750108756/dash_h264.mpd",
                            "encoding": "dash_h264"
                        },
                        {
                            "cdn_path": "620/5096/2bbd128dd4e1d90aa6f688fb91e6665a301f48c5/1750108756/hls_264_master.m3u8",
                            "encoding": "hls_h264"
                        }
                    ]
                }
            ]
        }));

        assert_eq!(trailers.len(), 1);
        assert_eq!(
            trailers[0].poster_url,
            Some(format!(
                "{ASSETS_BASE_URL}steam/apps/5787/movie.293x165.jpg?t=1682715616"
            ))
        );
        assert_eq!(trailers[0].thumbnail_url, trailers[0].poster_url);
    }

    fn one_trailer(screenshots: Value) -> Trailer {
        let mut trailer = json!({
            "trailer_name": "Trailer",
            "trailer_url_format": "steam/apps/${FILENAME}?t=1",
            "adaptive_trailers": [{ "cdn_path": "1/dash_av1.mpd", "encoding": "dash_av1" }]
        });
        for (key, value) in screenshots.as_object().unwrap() {
            trailer[key] = value.clone();
        }
        trailers(json!({ "highlights": [trailer] })).remove(0)
    }

    #[test]
    fn the_thumbnail_of_a_trailer_is_the_medium_screenshot() {
        let trailer = one_trailer(json!({
            "screenshot_full": "9/movie_full.jpg",
            "screenshot_medium": "9/movie.293x165.jpg"
        }));

        assert_eq!(
            trailer.thumbnail_url,
            Some(format!(
                "{ASSETS_BASE_URL}steam/apps/9/movie.293x165.jpg?t=1"
            ))
        );
    }

    #[test]
    fn without_the_medium_screenshot_the_thumbnail_is_the_poster() {
        let trailer = one_trailer(json!({ "screenshot_full": "9/movie_full.jpg" }));

        assert_eq!(
            trailer.thumbnail_url,
            Some(format!("{ASSETS_BASE_URL}steam/apps/9/movie_full.jpg?t=1"))
        );
        assert_eq!(trailer.thumbnail_url, trailer.poster_url);
    }

    #[test]
    fn without_screenshots_a_trailer_has_no_thumbnail() {
        let trailer = one_trailer(json!({}));

        assert_eq!(trailer.thumbnail_url, None);
        assert_eq!(trailer.poster_url, None);
    }

    #[test]
    fn skips_a_trailer_without_av1() {
        let trailers = trailers(json!({ "highlights": [
            {
                "trailer_name": "Hades - v1.0 Launch Trailer",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1600353465",
                "screenshot_full": "256801252/movie_full.jpg",
                "screenshot_medium": "256801252/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1145360/312686/b0312c49135823cc34946e98148abfb8da71f0fb/1750627549/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1145360/312686/b0312c49135823cc34946e98148abfb8da71f0fb/1750627549/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1145360/312686/b0312c49135823cc34946e98148abfb8da71f0fb/1750627549/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            },
            {
                "trailer_name": "Hades - v1.0 Gameplay Showcase",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1600353474",
                "screenshot_full": "256801288/movie_full.jpg",
                "screenshot_medium": "256801288/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1145360/312747/37b96035b5c9c7b12455eadc7bbc7d2b3afbd2fd/1750627553/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1145360/312747/37b96035b5c9c7b12455eadc7bbc7d2b3afbd2fd/1750627553/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            },
            {
                "trailer_name": "Hades - Early Access Trailer",
                "trailer_url_format": "steam/apps/${FILENAME}?t=1593023745",
                "screenshot_full": "256759357/movie_full.jpg",
                "screenshot_medium": "256759357/movie.293x165.jpg",
                "adaptive_trailers": [
                    {
                        "cdn_path": "1145360/238757/421575a200646e7cc71ed0cde4553b92cb1b5261/1750627523/dash_av1.mpd",
                        "encoding": "dash_av1"
                    },
                    {
                        "cdn_path": "1145360/238757/421575a200646e7cc71ed0cde4553b92cb1b5261/1750627523/dash_h264.mpd",
                        "encoding": "dash_h264"
                    },
                    {
                        "cdn_path": "1145360/238757/421575a200646e7cc71ed0cde4553b92cb1b5261/1750627523/hls_264_master.m3u8",
                        "encoding": "hls_h264"
                    }
                ]
            }
        ] }));

        let names: Vec<_> = trailers
            .iter()
            .map(|trailer| trailer.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "Hades - v1.0 Launch Trailer",
                "Hades - Early Access Trailer"
            ]
        );
    }

    #[test]
    fn without_trailers_the_list_is_empty() {
        let details = one(json!({ "id": 1, "success": 1 })).unwrap();

        assert!(details.trailers.is_empty());
    }
}
