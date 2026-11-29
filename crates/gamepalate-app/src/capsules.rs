use std::{
    collections::{HashMap, HashSet},
    fmt,
};

use futures::lock::Mutex;
use gamepalate_core::{ids::AppId, region::Region};
use gamepalate_steam::{
    details::{ArtUrls, get_art_urls},
    images::{ImageError, capsule_url, header_url, small_capsule_url},
    transport::{Fetch, Get, SteamError, Transport},
};
use image::{codecs::jpeg::JpegEncoder, imageops::FilterType};
use reqwest::StatusCode;

use crate::images::{ImageCache, ImageKind, LoadImageError};

const LANGUAGE: &str = "english";
pub const CAPSULE_WIDTH: u32 = 150;
pub const CAPSULE_HEIGHT: u32 = 225;
pub const BANNER_WIDTH: u32 = 164;
pub const BANNER_HEIGHT: u32 = 78;
pub const SMALL_CAPSULE_WIDTH: u32 = 240;
pub const SMALL_CAPSULE_HEIGHT: u32 = 90;
const CAPSULE_QUALITY: u8 = 90;

#[derive(Clone, PartialEq, Eq)]
pub struct Capsule {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl fmt::Debug for Capsule {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Capsule")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// The pictures of a game that the lists show, each reduced to its tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Art {
    /// The portrait capsule, for the tiles of the Library.
    Capsule,
    /// The header of the store, for the rows of Refine.
    Banner,
    /// The small capsule of the store, for the rows of the search and Browse.
    Small,
}

impl Art {
    fn plain_url(self, id: AppId) -> String {
        match self {
            Art::Capsule => capsule_url(id),
            Art::Banner => header_url(id),
            Art::Small => small_capsule_url(id),
        }
    }

    fn of(self, urls: &ArtUrls) -> Option<&String> {
        match self {
            Art::Capsule => urls.capsule.as_ref(),
            Art::Banner => urls.header.as_ref(),
            Art::Small => urls.small.as_ref(),
        }
    }

    fn size(self) -> (u32, u32) {
        match self {
            Art::Capsule => (CAPSULE_WIDTH, CAPSULE_HEIGHT),
            Art::Banner => (BANNER_WIDTH, BANNER_HEIGHT),
            Art::Small => (SMALL_CAPSULE_WIDTH, SMALL_CAPSULE_HEIGHT),
        }
    }
}

/// Finds through Steam the pictures that the old addresses miss: the games of the profile all
/// at once the first time, any other game alone, each once.
pub(crate) struct CapsuleFinder<S = Transport> {
    transport: S,
    region: Region,
    ids: Vec<AppId>,
    found: Mutex<Found>,
}

#[derive(Default)]
struct Found {
    urls: HashMap<AppId, ArtUrls>,
    asked: HashSet<AppId>,
}

impl<S> fmt::Debug for CapsuleFinder<S> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CapsuleFinder")
            .finish_non_exhaustive()
    }
}

impl<S: Get + Sync> CapsuleFinder<S> {
    pub(crate) fn new(transport: S, region: Region, ids: Vec<AppId>) -> CapsuleFinder<S> {
        CapsuleFinder {
            transport,
            region,
            ids,
            found: Mutex::new(Found::default()),
        }
    }

    async fn known(&self, id: AppId, art: Art) -> Option<String> {
        art.of(self.found.lock().await.urls.get(&id)?).cloned()
    }

    async fn find(&self, id: AppId, art: Art) -> Result<Option<String>, SteamError> {
        let mut found = self.found.lock().await;
        if found.asked.is_empty() && !self.ids.is_empty() {
            self.ask(&mut found, &self.ids).await?;
        }
        if !found.asked.contains(&id) {
            self.ask(&mut found, &[id]).await?;
        }
        Ok(found.urls.get(&id).and_then(|urls| art.of(urls)).cloned())
    }

    async fn ask(&self, found: &mut Found, ids: &[AppId]) -> Result<(), SteamError> {
        let urls = get_art_urls(&self.transport, ids, LANGUAGE, self.region.as_str()).await?;
        found.urls.extend(urls);
        found.asked.extend(ids.iter().copied());
        Ok(())
    }
}

pub(crate) async fn capsule<F: Fetch, S: Get + Sync>(
    id: AppId,
    art: Art,
    images: &ImageCache<F>,
    finder: &CapsuleFinder<S>,
) -> Result<Capsule, LoadImageError> {
    let bytes = match finder.known(id, art).await {
        Some(url) => shrunk(images, &url, art).await?,
        None => match shrunk(images, &art.plain_url(id), art).await {
            Err(error) if is_not_found(&error) => match finder.find(id, art).await? {
                Some(url) => shrunk(images, &url, art).await?,
                None => return Err(error),
            },
            result => result?,
        },
    };
    Ok(decode(&bytes)?)
}

pub(crate) async fn classic_capsule<F: Fetch>(
    id: AppId,
    images: &ImageCache<F>,
) -> Result<Capsule, LoadImageError> {
    Ok(decode(
        &shrunk(images, &capsule_url(id), Art::Capsule).await?,
    )?)
}

async fn shrunk<F: Fetch>(
    images: &ImageCache<F>,
    url: &str,
    art: Art,
) -> Result<Vec<u8>, LoadImageError> {
    let (width, height) = art.size();
    images
        .prepared(url, ImageKind::Capsule, |bytes| {
            shrink(bytes, width, height)
        })
        .await
}

fn is_not_found(error: &LoadImageError) -> bool {
    matches!(
        error,
        LoadImageError::Download(ImageError::Status {
            status: StatusCode::NOT_FOUND,
            ..
        })
    )
}

fn shrink(bytes: Vec<u8>, width: u32, height: u32) -> Result<Vec<u8>, LoadImageError> {
    let image = image::load_from_memory(&bytes)?.to_rgb8();
    let small = image::imageops::resize(&image, width, height, FilterType::Lanczos3);
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, CAPSULE_QUALITY).encode_image(&small)?;
    Ok(jpeg)
}

fn decode(bytes: &[u8]) -> Result<Capsule, image::ImageError> {
    let image = image::load_from_memory(bytes)?.to_rgba8();
    Ok(Capsule {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use std::{fs, io::Cursor, sync::Arc, sync::Mutex as StdMutex};

    use gamepalate_steam::images::ImageDownloader;
    use reqwest::{Request, Response};
    use serde_json::{Value, json};

    use super::*;

    struct FakeCdn {
        files: HashMap<String, Vec<u8>>,
        asked: Arc<StdMutex<Vec<String>>>,
    }

    impl Fetch for FakeCdn {
        fn fetch(
            &self,
            request: Request,
        ) -> impl Future<Output = reqwest::Result<Response>> + Send {
            let url = request.url().to_string();
            self.asked.lock().unwrap().push(url.clone());
            let response = match self.files.get(&url) {
                Some(body) => http::Response::builder()
                    .status(200)
                    .header("content-type", "image/png")
                    .body(body.clone()),
                None => http::Response::builder()
                    .status(404)
                    .header("content-type", "text/html")
                    .body(Vec::new()),
            }
            .unwrap();

            async move { Ok(response.into()) }
        }
    }

    /// Steam knows the portrait file of each game given, and a header and a small capsule under
    /// a hash; it answers only for the games asked.
    struct FakeSteam {
        capsules: Vec<(u32, &'static str)>,
        calls: StdMutex<u32>,
    }

    impl Get for FakeSteam {
        fn get(
            &self,
            _endpoint: &str,
            params: &[(&str, &str)],
            _needs_key: bool,
        ) -> impl Future<Output = Result<Value, SteamError>> + Send {
            *self.calls.lock().unwrap() += 1;
            let input: Value = serde_json::from_str(params[0].1).unwrap();
            let asked: Vec<u64> = input["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| id["appid"].as_u64().unwrap())
                .collect();
            let items: Vec<Value> = self
                .capsules
                .iter()
                .filter(|(id, _)| asked.contains(&u64::from(*id)))
                .map(|&(id, file)| {
                    json!({ "id": id, "success": 1, "assets": {
                    "asset_url_format": format!("steam/apps/{id}/${{FILENAME}}"),
                    "library_capsule": file,
                    "header": format!("h{id}/header.jpg"),
                    "small_capsule": format!("s{id}/capsule_231x87.jpg"),
                } })
                })
                .collect();
            async move { Ok(json!({ "response": { "store_items": items } })) }
        }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255]));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    fn asset(path: &str) -> String {
        format!("https://shared.fastly.steamstatic.com/store_item_assets/{path}")
    }

    struct Setup {
        dir: tempfile::TempDir,
        images: ImageCache<FakeCdn>,
        finder: CapsuleFinder<FakeSteam>,
        cdn_asked: Arc<StdMutex<Vec<String>>>,
    }

    fn setup(files: Vec<(String, Vec<u8>)>, capsules: Vec<(u32, &'static str)>) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let cdn_asked = Arc::new(StdMutex::new(Vec::new()));
        let images = ImageCache::new(
            Some(dir.path().join("images")),
            ImageDownloader::with_fetch(FakeCdn {
                files: files.into_iter().collect(),
                asked: Arc::clone(&cdn_asked),
            }),
        );
        let finder = CapsuleFinder::new(
            FakeSteam {
                capsules,
                calls: StdMutex::new(0),
            },
            Region::ITALY,
            vec![AppId(1), AppId(2), AppId(3)],
        );
        Setup {
            dir,
            images,
            finder,
            cdn_asked,
        }
    }

    impl Setup {
        async fn capsule(&self, id: u32) -> Result<Capsule, LoadImageError> {
            self.art(id, Art::Capsule).await
        }

        async fn art(&self, id: u32, art: Art) -> Result<Capsule, LoadImageError> {
            capsule(AppId(id), art, &self.images, &self.finder).await
        }

        fn steam_calls(&self) -> u32 {
            *self.finder.transport.calls.lock().unwrap()
        }

        fn cdn_calls(&self) -> usize {
            self.cdn_asked.lock().unwrap().len()
        }
    }

    #[tokio::test]
    async fn the_plain_capsule_is_reduced_to_the_tile() {
        let setup = setup(
            vec![(asset("steam/apps/1/library_600x900.jpg"), png(600, 900))],
            Vec::new(),
        );

        let capsule = setup.capsule(1).await.unwrap();

        assert_eq!((capsule.width, capsule.height), (150, 225));
        assert_eq!(capsule.rgba.len(), 150 * 225 * 4);
        assert!(
            capsule.rgba[..3]
                .iter()
                .zip([200, 30, 30])
                .all(|(&got, wanted)| got.abs_diff(wanted) <= 2)
        );
        assert_eq!(capsule.rgba[3], 255);
        assert_eq!(setup.steam_calls(), 0);
    }

    #[tokio::test]
    async fn only_the_reduced_capsule_is_kept_on_disk() {
        let setup = setup(
            vec![(asset("steam/apps/1/library_600x900.jpg"), png(600, 900))],
            Vec::new(),
        );

        setup.capsule(1).await.unwrap();
        let saved: Vec<_> = fs::read_dir(setup.dir.path().join("images").join("capsules"))
            .unwrap()
            .map(|entry| image::open(entry.unwrap().path()).unwrap())
            .collect();
        setup.capsule(1).await.unwrap();

        assert_eq!(saved.len(), 1);
        assert_eq!((saved[0].width(), saved[0].height()), (150, 225));
        assert_eq!(setup.cdn_calls(), 1);
    }

    #[tokio::test]
    async fn a_missing_capsule_is_found_once_through_steam() {
        let setup = setup(
            vec![
                (
                    asset("steam/apps/2/7a0f/library_capsule.jpg"),
                    png(600, 900),
                ),
                (asset("steam/apps/3/portrait.png"), png(600, 900)),
            ],
            vec![(2, "7a0f/library_capsule.jpg"), (3, "portrait.png")],
        );

        assert_eq!(setup.capsule(2).await.unwrap().width, 150);
        assert_eq!(setup.capsule(3).await.unwrap().width, 150);
        assert_eq!(setup.capsule(2).await.unwrap().width, 150);

        assert_eq!(setup.steam_calls(), 1);
        assert_eq!(setup.cdn_calls(), 3);
    }

    #[tokio::test]
    async fn without_any_capsule_the_first_error_stays() {
        let setup = setup(Vec::new(), Vec::new());

        let error = setup.capsule(1).await.unwrap_err();

        assert!(is_not_found(&error));
        assert_eq!(setup.steam_calls(), 1);
    }

    #[tokio::test]
    async fn the_classic_capsule_never_asks_steam() {
        let setup = setup(
            vec![(asset("steam/apps/1/library_600x900.jpg"), png(600, 900))],
            vec![(2, "7a0f/library_capsule.jpg")],
        );

        assert_eq!(
            classic_capsule(AppId(1), &setup.images)
                .await
                .unwrap()
                .width,
            150
        );
        assert!(is_not_found(
            &classic_capsule(AppId(2), &setup.images).await.unwrap_err()
        ));
        assert_eq!(setup.steam_calls(), 0);
    }

    #[tokio::test]
    async fn the_banner_and_the_small_capsule_are_reduced_to_their_rows() {
        let setup = setup(
            vec![
                (asset("steam/apps/1/header.jpg"), png(460, 215)),
                (asset("steam/apps/1/capsule_231x87.jpg"), png(231, 87)),
                (asset("steam/apps/1/library_600x900.jpg"), png(600, 900)),
            ],
            Vec::new(),
        );

        let banner = setup.art(1, Art::Banner).await.unwrap();
        let small = setup.art(1, Art::Small).await.unwrap();
        setup.capsule(1).await.unwrap();

        assert_eq!((banner.width, banner.height), (164, 78));
        assert_eq!((small.width, small.height), (240, 90));
        assert_eq!(setup.steam_calls(), 0);
        assert_eq!(
            fs::read_dir(setup.dir.path().join("images").join("capsules"))
                .unwrap()
                .count(),
            3
        );
    }

    #[tokio::test]
    async fn a_missing_banner_is_found_under_its_hash() {
        let setup = setup(
            vec![
                (asset("steam/apps/2/h2/header.jpg"), png(460, 215)),
                (asset("steam/apps/2/s2/capsule_231x87.jpg"), png(231, 87)),
            ],
            vec![(2, "portrait.png")],
        );

        assert_eq!(setup.art(2, Art::Banner).await.unwrap().width, 164);
        assert_eq!(setup.art(2, Art::Small).await.unwrap().width, 240);

        assert_eq!(setup.steam_calls(), 1);
        assert_eq!(setup.cdn_calls(), 3);
    }

    #[tokio::test]
    async fn a_game_outside_the_profile_is_asked_alone_once() {
        let setup = setup(
            vec![(asset("steam/apps/9/h9/header.jpg"), png(460, 215))],
            vec![(9, "portrait.png")],
        );

        assert_eq!(setup.art(9, Art::Banner).await.unwrap().width, 164);
        assert_eq!(setup.art(9, Art::Banner).await.unwrap().width, 164);
        assert!(is_not_found(&setup.art(9, Art::Small).await.unwrap_err()));

        assert_eq!(setup.steam_calls(), 2);
    }

    #[tokio::test]
    async fn what_is_not_an_image_cannot_be_read() {
        let setup = setup(
            vec![(asset("steam/apps/1/library_600x900.jpg"), vec![1, 2, 3])],
            Vec::new(),
        );

        assert!(matches!(
            setup.capsule(1).await,
            Err(LoadImageError::Decode(_))
        ));
    }
}
