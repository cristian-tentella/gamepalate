pub mod account;
pub mod app;
pub mod audience_file;
mod avif;
mod capsules;
pub mod catalog_file;
mod catalog_search;
pub mod cost;
mod data_dir;
pub mod deck_rating;
mod details;
pub mod discover;
mod discover_place;
mod discover_queue;
mod download;
pub mod families;
mod images;
pub mod install;
pub mod library;
pub mod links;
mod lock;
pub mod log;
pub mod names;
pub mod new_version;
pub mod profile;
pub mod ready;
pub mod refresh;
pub mod region;
pub mod review_rules;
pub mod settings;
pub mod setup;
pub mod signals;
mod starter;
mod steam_account;
pub mod steam_client;
pub mod tags;
pub mod update;
pub use app::{
    BetsSummary, BrowseRow, Gamepalate, ListError, MAX_NOTE_CHARS, MoreLike, MoreLikeOrder,
    MoreLikeRow, NoteError, OpenError, RecommendError, RefineGame, RefineList, RefineLists,
    SaveChange, SaveError, SectionOf, VoteError, VotedGame, VotesCounts, VotesEmpty, VotesList,
    VotesSection, note_text,
};
pub use capsules::{CAPSULE_HEIGHT, CAPSULE_WIDTH, Capsule};
pub use catalog_search::{MAX_MATCHES, MIN_SEARCH_CHARS};
pub use cost::{Cost, EndsIn, cost, ends_in};
pub use deck_rating::{DeckRating, MIN_PROTONDB_REPORTS, deck_order, deck_rating};
pub use details::GameDetails;
pub use discover_place::{DiscoverPlace, LeftOut};
pub use discover_queue::Queue;
pub use families::{
    AutomaticFamilies, CreatedFamilies, FamiliesChanged, FamiliesRemade, FamiliesUndo,
    FamilyChange, FamilyChangeError, FamilyGame, MAX_FAMILIES, Remade, RemadeFamilies,
    RemakeChanges, RemakePreview,
};
pub use gamepalate_core::playtime::{PlaytimeBand, playtime_band};
pub use gamepalate_core::{
    browse::{BrowseOptions, BrowseOrder, Choice},
    config::{Config, SignalsConfig},
    corrections::Ban,
    currency::{Currency, parse_price},
    effective_hours::HoursSource,
    explanation::{KnownFrom, NamedTag},
    filters::{Blame, FilterOptions, Loosening, LooseningKind, RefineMode},
    game::{Discount, Price, ReleasePrecision, Reviews, UpcomingGame},
    ids::{AppId, SteamId, TagId},
    lists::{ListId, Lists},
    more_like::{MORE_LIKE_GAMES, MoreLikeMode, MoreLikeOptions},
    opinion::Labels,
    region::Region,
    search::{
        Continuation, NEW_DAYS, NEW_MIN_REVIEWS, Recommendation, RecommendedGame, SearchError,
        SearchOptions, SortBy,
    },
    timestamp::Timestamp,
    upcoming::{RecommendedUpcoming, UpcomingList, UpcomingOptions, UpcomingSort},
    votes::{LATER_DAYS, OUT_NOW_DAYS, Vote, VoteKind},
};
pub use gamepalate_steam::details::{
    Controller, Italian, ItemDetails, SteamDeck, Trailer, original_screenshot, thumbnail_screenshot,
};
pub use gamepalate_steam::{
    archive::PendingUpdate,
    deck::{CheckResult, DeckCheck, ProtonDb, ProtonTier},
    description::{Block, Span},
    transport::SteamError,
};
pub use links::{eneba_url, hltb_url, library_url, play_url, protondb_url, store_client_url};
#[cfg(feature = "studio")]
pub mod studio {
    pub use crate::{
        account::studio::use_key,
        catalog_file::studio::pictures_folder,
        data_dir::studio::{PREFIX, root, use_data_dir, use_root},
    };
    pub use gamepalate_steam::client::studio::use_steam_client;
    pub use gamepalate_steam::transport::studio::{Network, network, set_network};
}
pub mod trailer {
    pub use gamepalate_steam::trailer::{
        AudioRendition, Manifest, Segments, TrailerDownloader, TrailerError, VideoRendition,
    };
}
pub mod reviews {
    pub use gamepalate_steam::reviews::{
        Block, Language, Languages, Order, Review, ReviewPage, ReviewQuery, Span, Verdict,
    };
}
pub use gamepalate_store::config::{ConfigError, ConfigValue};
pub use gamepalate_store::families_edit::NEW_FILE as NEW_FAMILIES_FILE;
pub use gamepalate_store::gui::{
    BuyOrder, BuySettings, GuiSettings, PlayOrder, PlaySettings, RefineSettings, RefineShow,
    SavedWindow, ThemeChoice, TrailerPlace, VotesOrder, VotesSettings, VotesShow,
};
pub use images::{DecodedImage, ImageKind, LoadImageError};
pub use library::{
    FoundGame, GameCorrection, GameCorrectionError, GameStanding, GameView, LibraryGameView,
    LibraryView, PlayedElsewhereError, Weight,
};
pub use profile::{
    CorrectedGameView, CorrectionsView, FamilyView, HoursGame, ProfileView, SourceView, TagView,
    TasteView, VotesView,
};
pub use review_rules::{FEW_REVIEWS_GAP, FewReviews, few_reviews};
pub use steam_account::SteamAccount;
pub use tags::{GameTagsView, TagOfGame, UsedTag};
