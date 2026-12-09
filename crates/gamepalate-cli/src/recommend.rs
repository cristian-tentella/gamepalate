use std::path::Path;

use anyhow::bail;
use clap::{Args, ValueEnum};
use comfy_table::{CellAlignment, ContentArrangement, Table, presets::UTF8_FULL_CONDENSED};
use gamepalate_core::{
    catalog::Freshness,
    currency::parse_price,
    explanation::KnownFrom,
    filters::FilterOptions,
    game::Reviews,
    game_vector::game_vectors,
    region::Region,
    search::{RecommendedGame, SearchError, SearchOptions, SortBy, recommend},
    timestamp::Timestamp,
};
use gamepalate_store::data_files::DataFiles;

use crate::{
    format::{date, date_time, decimal, integer, multiplier},
    names::{check_families, family_label, tag_name_error_text},
};

const NAME_WIDTH: usize = 60;

#[derive(Args)]
pub struct RecommendArgs {
    /// Use signals.json and the tags cache as they are, without asking Steam
    #[arg(long)]
    pub offline: bool,

    /// Only games with at least this many reviews
    #[arg(long)]
    min_reviews: Option<u32>,

    /// Only games with at most this many reviews
    #[arg(long)]
    max_reviews: Option<u32>,

    /// Only games with at least this percentage of positive reviews
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    min_positive: Option<u8>,

    /// Minimum price in the store's currency, such as 9.99 or 9,99
    #[arg(long, value_parser = parse_price)]
    min_price: Option<u32>,

    /// Maximum price in the store's currency, such as 9.99 or 9,99
    #[arg(long, value_parser = parse_price)]
    max_price: Option<u32>,

    /// Only discounted games
    #[arg(long)]
    only_discounted: bool,

    /// Only games discounted by at least this percentage
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    min_discount: Option<u8>,

    /// Include early access games, overriding config.toml
    #[arg(long, conflicts_with = "no_early_access")]
    early_access: bool,

    /// Exclude early access games, overriding config.toml
    #[arg(long)]
    no_early_access: bool,

    /// Only games with this tag; repeat it for more tags
    #[arg(long = "tag", value_name = "TAG")]
    tags: Vec<String>,

    /// Exclude games with this tag; repeat it for more tags
    #[arg(long = "without", value_name = "TAG")]
    without_tags: Vec<String>,

    /// Order of the list
    #[arg(long, value_enum, default_value_t = Sort::Relevance)]
    sort: Sort,

    /// Maximum number of games
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    limit: Option<u32>,

    /// Exclude the games you have voted
    #[arg(long)]
    without_voted: bool,

    /// Only bets
    #[arg(long)]
    only_bets: bool,

    /// Recommend only from this family
    #[arg(long)]
    family: Option<String>,

    /// Open the Store page of every game found in the browser
    #[arg(long)]
    open: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum Sort {
    Relevance,
    Discount,
    Price,
}

impl From<Sort> for SortBy {
    fn from(sort: Sort) -> Self {
        match sort {
            Sort::Relevance => SortBy::Relevance,
            Sort::Discount => SortBy::Discount,
            Sort::Price => SortBy::Price,
        }
    }
}

impl RecommendArgs {
    fn search_options(&self) -> SearchOptions {
        let without_early_access = if self.early_access {
            Some(false)
        } else if self.no_early_access {
            Some(true)
        } else {
            None
        };
        SearchOptions {
            filters: FilterOptions {
                min_reviews: self.min_reviews,
                max_reviews: self.max_reviews,
                min_positive_percent: self.min_positive,
                min_price_cents: self.min_price,
                max_price_cents: self.max_price,
                only_discounted: self.only_discounted,
                min_discount_percent: self.min_discount,
                without_early_access,
                without_voted: self.without_voted,
                tags: self.tags.clone(),
                without_tags: self.without_tags.clone(),
                ..FilterOptions::default()
            },
            only_bets: self.only_bets,
            family: self.family.clone(),
            sort: self.sort.into(),
            limit: self.limit.map(|limit| limit as usize),
            ..SearchOptions::default()
        }
    }
}

pub fn run(args: &RecommendArgs, files: &DataFiles, data_dir: &Path) -> anyhow::Result<()> {
    let vectors = game_vectors(&files.catalog);
    let inputs = files.search_inputs(&vectors);

    check_families(files, &inputs, data_dir)?;

    let now = Timestamp(jiff::Timestamp::now().as_millisecond());
    let recommendation = match recommend(&inputs, &args.search_options(), now) {
        Ok(recommendation) => recommendation,
        Err(error) => bail!(search_error_text(&error)),
    };

    if recommendation.stale_prices {
        eprintln!(
            "{}",
            stale_prices_text(&recommendation.freshness, files.config.region)
        );
    }
    let no_bets = "No bets: they need at least 10 would_try votes and 10 not_for_me votes.";
    if args.only_bets && recommendation.without_vote_model {
        println!("{no_bets}");
        return Ok(());
    }
    if recommendation.without_vote_model {
        eprintln!("{no_bets}");
    }

    if recommendation.games.is_empty() {
        match &recommendation.empty_because {
            Some(blame) => println!(
                "No game passes the filters. The strictest is \"{}\", which discarded {} candidates.",
                blame.filter,
                integer(blame.discarded as u64)
            ),
            None => println!("No games to recommend."),
        }
        return Ok(());
    }

    let one_family = recommendation.family.is_some();
    let (header, right_aligned) = header(one_family);

    let mut table = Table::new();
    table
        .load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(header);
    for game in &recommendation.games {
        table.add_row(row(game, one_family, files));
    }
    for column in right_aligned {
        if let Some(column) = table.column_mut(column) {
            column.set_cell_alignment(CellAlignment::Right);
        }
    }
    println!("{table}");
    if one_family {
        println!("Affinity: 1 = average catalog game.");
    }

    if args.open {
        for game in &recommendation.games {
            if let Err(error) = open::that(&game.store_url) {
                eprintln!("Could not open {}: {error}", game.store_url);
            }
        }
    }

    Ok(())
}

// The column names, and which columns hold numbers.
fn header(one_family: bool) -> (Vec<&'static str>, Vec<usize>) {
    let mut header = vec!["#", "Game", "Price", "Discount", "Discount ends", "Reviews"];
    let mut right_aligned = vec![0, 2, 3, 5];
    if one_family {
        header.extend(["Affinity", "Relevance"]);
        right_aligned.extend([6, 7]);
    } else {
        header.push("From");
    }
    header.extend(["Tags", "Similar to"]);
    (header, right_aligned)
}

fn stale_prices_text(freshness: &Freshness, region: Region) -> String {
    if freshness.region != region {
        return format!(
            "The catalog has prices for {}, the config says {region}: run update.",
            freshness.region
        );
    }
    format!(
        "Prices last updated on {}: they may be out of date.",
        date_time(freshness.prices_updated_at)
    )
}

fn row(game: &RecommendedGame, one_family: bool, files: &DataFiles) -> Vec<String> {
    let currency = &files.catalog.currency;
    let discount = game.price.discount;
    let mut cells = vec![
        game.position.to_string(),
        game_cell(game),
        currency.format(game.price.final_cents()),
        discount.map_or("-".to_string(), |discount| {
            format!("-{}%", discount.percent)
        }),
        discount
            .and_then(|discount| discount.end)
            .map_or("-".to_string(), date),
        reviews_cell(game.reviews),
    ];
    if one_family {
        cells.extend([decimal(game.affinity), decimal(game.relevance)]);
    } else {
        cells.push(
            game.from_family
                .as_deref()
                .map_or("Signals".to_string(), |family| {
                    family_label(family, &files.families)
                }),
        );
    }
    cells.extend([
        game.tags.join(", "),
        similar_cell(
            game.similar_to.as_deref(),
            game.similar_to_known_from.as_ref(),
            game.similar_to_multiplier,
        ),
    ]);
    cells
}

fn game_cell(game: &RecommendedGame) -> String {
    let mut cell = if game.name.chars().count() > NAME_WIDTH {
        let short: String = game.name.chars().take(NAME_WIDTH - 1).collect();
        format!("{short}…")
    } else {
        game.name.clone()
    };
    if game.in_wishlist {
        cell.push_str(" [wishlist]");
    }
    if game.bet {
        cell.push_str(" [bet]");
    }
    cell
}

fn reviews_cell(reviews: Reviews) -> String {
    let Some(percent) = reviews.positive_percent() else {
        return "-".to_string();
    };
    format!("{percent}% ({})", integer(u64::from(reviews.total)))
}

fn similar_cell(name: Option<&str>, known: Option<&KnownFrom>, value: Option<f64>) -> String {
    let Some(name) = name else {
        return "-".to_string();
    };
    let mut cell = name.to_string();
    if let Some(place) = known.and_then(known_from) {
        cell.push_str(&format!(" ({place})"));
    }
    if let Some(value) = value {
        cell.push_str(&format!(" {}", multiplier(value)));
    }
    cell
}

// Where the similar game comes from, short; nothing for a game played on Steam.
fn known_from(known: &KnownFrom) -> Option<String> {
    match known {
        KnownFrom::Steam => None,
        KnownFrom::PlayedElsewhere => Some("played elsewhere".to_string()),
        KnownFrom::Library => Some("in library".to_string()),
        KnownFrom::WouldTry => Some("would try".to_string()),
        KnownFrom::Wishlist => Some("wishlist".to_string()),
        KnownFrom::Followed => Some("followed".to_string()),
        KnownFrom::Family(name) => Some(format!("family {name}")),
    }
}

fn search_error_text(error: &SearchError) -> String {
    match error {
        SearchError::FamilyNotFound { name, families } => {
            format!(
                "no family named \"{name}\": the families are {}",
                families.join(", ")
            )
        }
        SearchError::TagName(error) => tag_name_error_text(error),
        SearchError::EmptySignalsProfile => {
            "the signals give an empty profile: no game above the hours threshold has tags"
                .to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UPDATED_AT: Timestamp = Timestamp(1_793_638_800_000);

    fn italian_freshness() -> Freshness {
        Freshness {
            prices_updated_at: UPDATED_AT,
            tags_updated_at: UPDATED_AT,
            region: Region::ITALY,
        }
    }

    #[test]
    fn the_reviews_cell_shows_a_rounded_percent_or_a_dash() {
        let cell = |total, positive| reviews_cell(Reviews { total, positive });
        assert_eq!(cell(0, 0), "-");
        assert_eq!(cell(200, 153), "77% (200)");
        assert_eq!(cell(4, 3), "75% (4)");
    }

    #[test]
    fn a_catalog_of_another_region_says_to_run_update() {
        assert_eq!(
            stale_prices_text(&italian_freshness(), Region::new("US").unwrap()),
            "The catalog has prices for IT, the config says US: run update."
        );
    }

    #[test]
    fn the_tags_column_is_called_tags() {
        for one_family in [true, false] {
            let (header, _) = header(one_family);
            assert_eq!(header[header.len() - 2..], ["Tags", "Similar to"]);
        }
    }

    #[test]
    fn similar_to_says_where_the_game_comes_from() {
        let cases = [
            (KnownFrom::Steam, "Hollow Knight"),
            (
                KnownFrom::PlayedElsewhere,
                "Hollow Knight (played elsewhere)",
            ),
            (KnownFrom::Library, "Hollow Knight (in library)"),
            (KnownFrom::WouldTry, "Hollow Knight (would try)"),
            (KnownFrom::Wishlist, "Hollow Knight (wishlist)"),
            (KnownFrom::Followed, "Hollow Knight (followed)"),
            (
                KnownFrom::Family("Mario".to_string()),
                "Hollow Knight (family Mario)",
            ),
        ];
        for (known, without) in cases {
            assert_eq!(
                similar_cell(Some("Hollow Knight"), Some(&known), None),
                without
            );
            assert_eq!(
                similar_cell(Some("Hollow Knight"), Some(&known), Some(0.5)),
                format!("{without} ×0.5")
            );
        }
    }

    #[test]
    fn similar_to_without_a_place_or_a_game() {
        assert_eq!(similar_cell(Some("Celeste"), None, Some(2.0)), "Celeste ×2");
        assert_eq!(similar_cell(None, None, None), "-");
    }

    #[test]
    fn old_prices_of_the_same_region_say_when_they_were_updated() {
        assert!(
            stale_prices_text(&italian_freshness(), Region::ITALY)
                .starts_with("Prices last updated on ")
        );
    }
}
