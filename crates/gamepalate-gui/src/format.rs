use gamepalate_app::{
    Blame, Controller, Cost, Currency, DiscoverPlace, EndsIn, FewReviews, KnownFrom, LeftOut,
    LooseningKind, PlaytimeBand, Price, ProtonDb, ProtonTier, ReleasePrecision, Reviews,
    SearchOptions, SteamDeck, Timestamp, VoteKind, ends_in, reviews::Review, settings::KeySource,
};
use jiff::{civil::Date, tz::TimeZone};

use crate::screen::game::Pick;

/// Where the API key comes from, as Settings and the account popup say it.
pub fn key_text(key: KeySource) -> &'static str {
    match key {
        KeySource::Saved if cfg!(windows) => "Saved in Credential Manager",
        KeySource::Saved => "Saved in the system keyring",
        KeySource::Environment => "From STEAM_API_KEY",
        KeySource::Missing => "Missing",
    }
}

pub fn when(at: Timestamp, now: Timestamp) -> String {
    when_in(at, now, &TimeZone::system())
}

pub fn day(at: Timestamp, now: Timestamp) -> String {
    day_in(at, now, &TimeZone::system())
}

fn when_in(at: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    match zoned(at, now, zone) {
        Some((at, now)) if at.date() == now.date() => at.strftime("today %H:%M").to_string(),
        _ => day_in(at, now, zone),
    }
}

fn day_in(at: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    match zoned(at, now, zone) {
        Some((at, now)) if at.year() == now.year() => at.strftime("%-d %b").to_string(),
        Some((at, _)) => at.strftime("%-d %b %Y").to_string(),
        None => "unknown".to_string(),
    }
}

fn zoned(at: Timestamp, now: Timestamp, zone: &TimeZone) -> Option<(jiff::Zoned, jiff::Zoned)> {
    let at = jiff::Timestamp::from_millisecond(at.0).ok()?;
    let now = jiff::Timestamp::from_millisecond(now.0).ok()?;
    Some((at.to_zoned(zone.clone()), now.to_zoned(zone.clone())))
}

// Whole filters while they fit, then …; None when the summary fits as it is.
pub fn short_filters(summary: &str, most: usize) -> Option<String> {
    if summary.chars().count() <= most {
        return None;
    }
    let mut kept: Vec<&str> = Vec::new();
    let mut length = 0;
    for part in summary.split(" · ") {
        let added = part.chars().count() + if kept.is_empty() { 0 } else { 3 };
        if length + added > most {
            break;
        }
        length += added;
        kept.push(part);
    }

    Some(if kept.is_empty() {
        let cut: String = summary.chars().take(most).collect();
        format!("{}…", cut.trim_end())
    } else {
        format!("{} · …", kept.join(" · "))
    })
}

pub fn filters(options: &SearchOptions, currency: &Currency, playtimes: bool) -> Option<String> {
    let filters = &options.filters;
    let mut parts = Vec::new();

    if options.only_bets {
        parts.push("Bets only".to_string());
    }
    if filters.only_discounted {
        parts.push("On sale".to_string());
    }
    if let Some(percent) = filters.min_discount_percent {
        parts.push(format!("≥ {percent}% off"));
    }
    match (filters.min_price_cents, filters.max_price_cents) {
        (Some(min), Some(max)) => {
            parts.push(format!("{}–{}", currency.format(min), currency.format(max)))
        }
        (Some(min), None) => parts.push(format!("≥ {}", currency.format(min))),
        (None, Some(max)) => parts.push(format!("≤ {}", currency.format(max))),
        (None, None) => {}
    }
    match (filters.min_reviews, filters.max_reviews) {
        (Some(min), Some(max)) => parts.push(format!("{}–{} reviews", count(min), count(max))),
        (Some(min), None) => parts.push(format!("≥ {} reviews", count(min))),
        (None, Some(max)) => parts.push(format!("≤ {} reviews", count(max))),
        (None, None) => {}
    }
    if let Some(percent) = filters.min_positive_percent {
        parts.push(format!("≥ {percent}% positive"));
    }
    if playtimes && !filters.playtime.is_empty() {
        parts.push(playtime_bands(&filters.playtime));
    }
    match (filters.release_from_year, filters.release_to_year) {
        (Some(first), Some(last)) if first == last => parts.push(format!("Released in {first}")),
        (Some(first), Some(last)) => parts.push(format!("Released {first}–{last}")),
        (Some(first), None) => parts.push(format!("Released ≥ {first}")),
        (None, Some(last)) => parts.push(format!("Released ≤ {last}")),
        (None, None) => {}
    }
    if let Some(days) = filters.released_within_days {
        parts.push(format!("Released in the {}", window(days)));
    }
    match filters.without_early_access {
        Some(true) => parts.push("No early access".to_string()),
        Some(false) => parts.push("Early access included".to_string()),
        None => {}
    }
    if !filters.tags.is_empty() {
        parts.push(format!("Tags: {}", filters.tags.join(", ")));
    }
    if !filters.without_tags.is_empty() {
        parts.push(format!("Without: {}", filters.without_tags.join(", ")));
    }
    if let Some(limit) = options.limit {
        parts.push(format!("Top {limit}"));
    }

    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub fn empty_because(blame: Option<&Blame>) -> String {
    let Some(blame) = blame else {
        return "No game passes your filters".to_string();
    };
    let games = match blame.discarded {
        1 => "1 game".to_string(),
        discarded => format!("{} games", count(discarded as u32)),
    };

    format!(
        "No game passes your filters. Try loosening {}, which removed {games}.",
        blame.filter
    )
}

/// The windows of the menu of Released, in days.
pub const WINDOWS: [u32; 6] = [1, 7, 30, 90, 180, 365];

/// A window of days in words, as the summary and the reason say it: «last week», «last 45 days».
pub fn window(days: u32) -> String {
    match days {
        1 => "last day".to_string(),
        7 => "last week".to_string(),
        30 => "last month".to_string(),
        90 => "last 3 months".to_string(),
        180 => "last 6 months".to_string(),
        365 => "last year".to_string(),
        days => format!("last {days} days"),
    }
}

/// A window of the menu: the same words, with a capital.
pub fn window_choice(days: Option<u32>) -> String {
    match days {
        None => "Any time".to_string(),
        Some(days) => {
            let words = window(days);
            let mut chars = words.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or(words)
        }
    }
}

/// The title of the page that takes the place of the game when Released runs low.
pub fn end_title(left: usize) -> &'static str {
    match left {
        0 => "No game passes your filters",
        _ => "You've seen most of what passes your filters",
    }
}

pub fn end_note(left: usize) -> String {
    match left {
        0 => "Each choice below brings games back".to_string(),
        1 => "Only 1 game is left. Each choice below brings more.".to_string(),
        left => format!(
            "Only {} games are left. Each choice below brings more.",
            grouped(left)
        ),
    }
}

pub fn new_releases_line(days: u32, min_reviews: u32) -> String {
    format!(
        "Out in the last {days} days, at least {} reviews",
        count(min_reviews)
    )
}

/// What a step that widens the filters does.
pub fn loosening(kind: LooseningKind) -> String {
    match kind {
        LooseningKind::MinReviews(min) => format!("Lower the minimum reviews to {}", count(min)),
        LooseningKind::MinPositivePercent(percent) => format!("Accept {percent}% positive"),
        LooseningKind::AnyReleaseDate => "Show every release date".to_string(),
        LooseningKind::AnyPlaytime => "Show every playtime".to_string(),
        LooseningKind::NewReleases => "New releases".to_string(),
    }
}

/// The games a step brings back.
pub fn gain(games: usize) -> String {
    format!("+{}", grouped(games))
}

pub fn keep_going(left: usize) -> String {
    match left {
        1 => "Keep going with the 1 game left".to_string(),
        left => format!("Keep going with the {} games left", grouped(left)),
    }
}

/// A number of games, with the separator of the thousands.
pub fn grouped(number: usize) -> String {
    count(u32::try_from(number).unwrap_or(u32::MAX))
}

pub fn votes_this_session(session: usize) -> String {
    match session {
        1 => "1 vote this session".to_string(),
        votes => format!("{votes} votes this session"),
    }
}

pub fn votes_last_day(last_day: usize) -> String {
    format!("{last_day} in the last 24 hours")
}

pub fn count(number: u32) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (position, digit) in digits.chars().enumerate() {
        if position > 0 && (digits.len() - position).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

pub fn short_count(number: u32) -> String {
    if number < 1_000 {
        return number.to_string();
    }
    let (value, unit) = if number < 999_500 {
        (f64::from(number) / 1e3, "k")
    } else {
        (f64::from(number) / 1e6, "M")
    };

    if value < 9.95 {
        let short = format!("{value:.1}");
        format!("{}{unit}", short.trim_end_matches(".0"))
    } else {
        format!("{}{unit}", value.round())
    }
}

pub fn currency_symbol(currency: &Currency) -> String {
    format!("{}{}", currency.prefix.trim(), currency.suffix.trim())
}

pub fn price(cost: Cost, currency: &Currency) -> String {
    match cost {
        Cost::Free => "Free".to_string(),
        Cost::Cents(cents) => currency.format(cents),
    }
}

pub fn discount(percent: u8) -> String {
    format!("−{percent}%")
}

pub fn day_time(at: Timestamp) -> String {
    day_time_in(at, &TimeZone::system())
}

fn day_time_in(at: Timestamp, zone: &TimeZone) -> String {
    match jiff::Timestamp::from_millisecond(at.0) {
        Ok(at) => at
            .to_zoned(zone.clone())
            .strftime("%-d %b %H:%M")
            .to_string(),
        Err(_) => "unknown".to_string(),
    }
}

pub fn time_left(left: std::time::Duration) -> String {
    match (left.as_secs() + 30) / 60 {
        0 => "Less than a minute left".to_string(),
        1 => "About 1 minute left".to_string(),
        minutes => format!("About {minutes} minutes left"),
    }
}

pub fn original_price(price: &Price, currency: &Currency) -> String {
    currency.format(price.original_cents)
}

pub fn ends(end: Timestamp) -> Option<String> {
    ends_in(end, &TimeZone::system(), jiff::Zoned::now().date()).map(ends_text)
}

fn ends_text(ends: EndsIn) -> String {
    match ends {
        EndsIn::Today => "Ends today".to_string(),
        EndsIn::Tomorrow => "Ends tomorrow".to_string(),
        EndsIn::Days(days) => format!("Ends in {days} days"),
        EndsIn::On(date) => date.strftime("Ends %-d %b").to_string(),
    }
}

/// When a discount ends, for a column headed «Ends». `zone` and `today` come once for a whole
/// list, not once for each row.
pub fn short_ends(end: Timestamp, zone: &TimeZone, today: Date) -> Option<String> {
    ends_in(end, zone, today).map(short_ends_text)
}

fn short_ends_text(ends: EndsIn) -> String {
    match ends {
        EndsIn::Today => "Today".to_string(),
        EndsIn::Tomorrow => "Tomorrow".to_string(),
        EndsIn::Days(days) => format!("In {days} days"),
        EndsIn::On(date) => date.strftime("%-d %b").to_string(),
    }
}

pub fn reviews(reviews: &Reviews) -> (String, String) {
    let Some(percent) = reviews.positive_percent() else {
        return (String::new(), "No reviews yet".to_string());
    };
    let noun = if reviews.total == 1 {
        "review"
    } else {
        "reviews"
    };

    (
        format!("{percent}%"),
        format!("positive of {} {noun}", short_count(reviews.total)),
    )
}

pub fn verdict(recommended: bool) -> &'static str {
    if recommended {
        "Recommended"
    } else {
        "Not recommended"
    }
}

pub fn review_facts(review: &Review, now: Timestamp) -> String {
    review_facts_in(review, now, &TimeZone::system())
}

fn review_facts_in(review: &Review, now: Timestamp, zone: &TimeZone) -> String {
    let mut parts = vec![
        format!(
            "{} at review, {} now",
            hours(review.hours_at_review),
            hours(review.hours_now)
        ),
        day_in(review.written, now, zone),
    ];
    parts.extend(found_helpful(review.helpful));
    parts.join(" · ")
}

fn hours(hours: f64) -> String {
    if hours >= 99.95 {
        return format!("{} h", count(hours.round() as u32));
    }
    let short = format!("{hours:.1}");
    format!("{} h", short.trim_end_matches(".0"))
}

fn found_helpful(people: u32) -> Option<String> {
    (people > 0).then(|| format!("{} found it helpful", count(people)))
}

pub fn affinity(affinity: f64) -> String {
    let times = format!("{affinity:.1}");
    format!("{}×", times.trim_end_matches(".0"))
}

pub fn few_reviews(few: FewReviews) -> String {
    let (noun, verb) = if few.total == 1 {
        ("review", "it counts")
    } else {
        ("reviews", "they count")
    };

    format!(
        "Only {} {noun}, so {verb} as {}%",
        count(few.total),
        few.counted_percent
    )
}

pub fn bet(every: usize) -> String {
    format!("A game your votes would rank low. 1 in {every} is a Bet.")
}

/// Valve's verdict, as the first line of the Steam Deck tooltip.
pub fn steam_deck_line(deck: Option<SteamDeck>) -> &'static str {
    match deck {
        Some(SteamDeck::Verified) => "Steam Deck: Verified",
        Some(SteamDeck::Playable) => "Steam Deck: Playable",
        Some(SteamDeck::Unsupported) => "Steam Deck: Unsupported",
        None => "Steam Deck: Unknown",
    }
}

pub fn features(modes: &[String], controller: Option<Controller>) -> Vec<&str> {
    let controller = controller.map(|controller| match controller {
        Controller::Full => "Full controller",
        Controller::Partial => "Partial controller",
    });

    modes.iter().map(String::as_str).chain(controller).collect()
}

pub fn proton_tier(tier: ProtonTier) -> &'static str {
    match tier {
        ProtonTier::Platinum => "Platinum",
        ProtonTier::Gold => "Gold",
        ProtonTier::Silver => "Silver",
        ProtonTier::Bronze => "Bronze",
        ProtonTier::Borked => "Borked",
        ProtonTier::Native => "Native",
        ProtonTier::Pending => "Pending",
    }
}

pub fn protondb_line(protondb: Option<ProtonDb>) -> String {
    match protondb {
        Some(ProtonDb { tier, reports }) if reports > 0 => {
            let noun = if reports == 1 { "report" } else { "reports" };

            format!("ProtonDB: {}, {} {noun}", proton_tier(tier), count(reports))
        }
        _ => "ProtonDB: no reports".to_string(),
    }
}

pub fn developers(developers: &[String]) -> Option<String> {
    (!developers.is_empty()).then(|| developers.join(", "))
}

pub fn byline(year: Option<String>, developers: Option<String>) -> Option<String> {
    match (year, developers) {
        (Some(year), Some(developers)) => Some(format!("{year} · {developers}")),
        (year, developers) => year.or(developers),
    }
}

/// The bands that are on, the neighbouring ones as one range: «5–20 h», «Under 10 h», «Over 20 h»,
/// and the others after a comma.
fn playtime_bands(bands: &[PlaytimeBand]) -> String {
    // The upper end of each band, in hours; the last has none.
    const LIMITS: [u32; 4] = [5, 10, 20, 50];
    let mut on = [false; 5];
    for band in bands {
        if let Some(index) = PlaytimeBand::ALL.iter().position(|each| each == band) {
            on[index] = true;
        }
    }
    if on.iter().all(|on| *on) {
        return "Any known playtime".to_string();
    }

    let mut runs = Vec::new();
    let mut first = 0;
    while first < on.len() {
        if !on[first] {
            first += 1;
            continue;
        }
        let mut last = first;
        while last + 1 < on.len() && on[last + 1] {
            last += 1;
        }
        runs.push(match (first, last) {
            (0, last) => format!("Under {} h", LIMITS[last]),
            (first, 4) => format!("Over {} h", LIMITS[first - 1]),
            (first, last) => format!("{}–{} h", LIMITS[first - 1], LIMITS[last]),
        });
        first = last + 1;
    }

    runs.join(", ")
}

pub fn playtime_band(band: PlaytimeBand) -> &'static str {
    match band {
        PlaytimeBand::Under5 => "Under 5 h",
        PlaytimeBand::From5To10 => "5–10 h",
        PlaytimeBand::From10To20 => "10–20 h",
        PlaytimeBand::From20To50 => "20–50 h",
        PlaytimeBand::Over50 => "Over 50 h",
    }
}

pub fn year(release: Option<Timestamp>) -> Option<String> {
    let release = jiff::Timestamp::from_millisecond(release?.0).ok()?;
    Some(release.to_zoned(TimeZone::UTC).year().to_string())
}

/// When an upcoming game comes out, as much of it as Steam tells.
pub fn coming(release: Option<Timestamp>, precision: ReleasePrecision) -> String {
    let release = release
        .and_then(|release| jiff::Timestamp::from_millisecond(release.0).ok())
        .map(|release| release.to_zoned(TimeZone::UTC));
    match (release, precision) {
        (Some(release), ReleasePrecision::Day) => release.strftime("Coming %-d %b %Y").to_string(),
        (Some(release), ReleasePrecision::Month) => release.strftime("Coming %b %Y").to_string(),
        (Some(release), ReleasePrecision::Quarter) => {
            let quarter = (release.month() - 1) / 3 + 1;
            format!("Coming Q{quarter} {}", release.year())
        }
        (Some(release), ReleasePrecision::Year) => format!("Coming {}", release.year()),
        (None, _) | (Some(_), ReleasePrecision::None) => "Coming soon".to_string(),
    }
}

pub fn known_from(known: &KnownFrom) -> Option<String> {
    match known {
        KnownFrom::Steam => None,
        KnownFrom::PlayedElsewhere => Some("Played elsewhere".to_string()),
        KnownFrom::Library => Some("It's in your library".to_string()),
        KnownFrom::WouldTry => Some("You voted Would try".to_string()),
        KnownFrom::Wishlist => Some("It's on your wishlist".to_string()),
        KnownFrom::Followed => Some("You follow it".to_string()),
        KnownFrom::Family(name) => Some(format!("It's in your family {name}")),
    }
}

pub fn vote(kind: VoteKind) -> &'static str {
    match kind {
        VoteKind::WouldTry => "Would try",
        VoteKind::Later => "Later",
        VoteKind::NotForMe => "Not for me",
    }
}

pub fn pick(pick: Pick) -> &'static str {
    match pick {
        Pick::Vote(kind) => vote(kind),
        Pick::Played => "Played, liked it",
    }
}

pub fn would_try_tip(hours: f64) -> String {
    format!("Counts as {hours} h of play in your taste. Stays in Votes for when it's on sale.")
}

pub const NOT_FOR_ME_TIP: &str = "Not your kind of game, or not this one. It won't come back.";

pub fn later_tip(days: i64) -> String {
    format!("Back in Discover in {days} days")
}

pub const PLAY_TIP: &str = "Starts the game in Steam, or installs it";
pub const SHOW_IN_LIBRARY_TIP: &str = "Opens the game in your Steam library";
pub const HIDE_TIP: &str = "Takes the game out of Play";
pub const OPEN_IN_STEAM_TIP: &str = "Opens the store page in the Steam client";

pub fn played_tip(hours: f64) -> String {
    format!("Counts as {hours} h of play, like a game in your Library")
}

pub fn hidden_text(name: &str) -> String {
    format!("{name} is hidden")
}

pub fn elsewhere_text(name: &str, played: bool) -> String {
    if played {
        format!("Added {name} as played elsewhere")
    } else {
        format!("Removed {name}")
    }
}

pub fn voted(name: &str, voted: Pick) -> String {
    format!("{name}: voted {}", pick(voted))
}

pub fn vote_removed(name: &str) -> String {
    format!("{name}: vote removed")
}

pub fn save_tip(saved: bool) -> &'static str {
    if saved { "Saved · S" } else { "Save · S" }
}

pub const ADD_NOTE_TIP: &str = "Add a note · N";
pub const NOTE_WAITS: &str = "Saved with your vote";
pub const NOTE_HINT: &str = "Enter saves, Esc closes";

/// The toast of a note changed on a game with a vote: written, or taken off.
pub fn note_toast(written: bool) -> &'static str {
    if written {
        "Note saved"
    } else {
        "Note removed"
    }
}

/// The toast of a game put in a list or taken out of it.
pub fn list_toast(list: &str, added: bool) -> String {
    if added {
        format!("Added to {list}")
    } else {
        format!("Removed from {list}")
    }
}

pub fn save_toast(name: &str, saved: bool) -> String {
    if saved {
        format!("{name}: saved")
    } else {
        format!("{name}: no longer saved")
    }
}

/// Where a game stands in Discover. A game played elsewhere is left out as owned, but it is not
/// yours.
pub fn discover_place(place: &DiscoverPlace, played_elsewhere: bool) -> String {
    let left_out = match place {
        DiscoverPlace::Shown { position } => {
            return format!("#{} in Discover", count(*position as u32));
        }
        DiscoverPlace::InPlay { position } => {
            return format!("#{} in Refine, Play", count(*position as u32));
        }
        DiscoverPlace::NoMatch => "no match with your tastes".to_string(),
        DiscoverPlace::LeftOut(LeftOut::Owned) if played_elsewhere => {
            "you played it elsewhere".to_string()
        }
        DiscoverPlace::LeftOut(left_out) => match left_out {
            LeftOut::Owned => "you own it".to_string(),
            LeftOut::Played(played) => format!("you've played it for {}", hours(*played)),
            LeftOut::Wishlist => "it's on your wishlist".to_string(),
            LeftOut::Followed => "you follow it".to_string(),
            LeftOut::FamilyGame => "it's in a family".to_string(),
            LeftOut::Hidden => "you hid it".to_string(),
            LeftOut::Voted => "you voted it".to_string(),
            LeftOut::BannedTag(tag) => format!("banned tag {tag}"),
            LeftOut::FewReviews(min) => format!("fewer than {} reviews", count(*min)),
            LeftOut::ManyReviews(max) => format!("more than {} reviews", count(*max)),
            LeftOut::LowPositive(min) => format!("under {min}% positive"),
            LeftOut::EarlyAccess => "early access".to_string(),
            LeftOut::ReleasedBefore(year) => format!("it came out before {year}"),
            LeftOut::ReleasedAfter(year) => format!("it came out after {year}"),
            LeftOut::NoReleaseDate => "it has no release date".to_string(),
            LeftOut::NotNew(days) => format!("it didn't come out in the {}", window(*days)),
            LeftOut::Playtime(band) => {
                format!("its typical playtime is {}", playtime_band(*band))
            }
            LeftOut::NoPlaytime => "its typical playtime isn't known".to_string(),
            LeftOut::Price => "outside your price range".to_string(),
            LeftOut::Discount => "not discounted enough".to_string(),
            LeftOut::MissingTag(tag) => format!("no tag {tag}"),
            LeftOut::ExcludedTag(tag) => format!("tag {tag}"),
        },
    };
    format!("Not in Discover: {left_out}")
}

pub fn added_to_family(family: &str) -> String {
    format!("Added to {}", family.trim())
}

pub fn voted_day(date: &str, today: Date) -> String {
    let Ok(day) = date.parse::<Date>() else {
        return date.to_string();
    };

    if day == today {
        "today".to_string()
    } else if day.year() == today.year() {
        day.strftime("%-d %b").to_string()
    } else {
        day.strftime("%-d %b %Y").to_string()
    }
}

pub fn families_made(count: usize) -> String {
    let families = if count == 1 { "family" } else { "families" };
    format!(
        "Made {count} {families} from the games you play. You can rename, change or remove them in Profile"
    )
}

pub fn automatic_note(date: &str, today: Date) -> String {
    let made = match date.parse::<Date>() {
        Ok(_) => match voted_day(date, today).as_str() {
            "today" => "Made today".to_string(),
            day => format!("Made on {day}"),
        },
        Err(_) => "Made".to_string(),
    };

    format!("{made} from your games. Edit it to keep it")
}

pub fn bets_summary(would_try: usize, bets: usize, others: Option<f64>) -> String {
    let share = would_try as f64 / bets as f64;
    let mut summary = format!("Bets: {would_try} of {bets} Would try ({})", percent(share));
    if let Some(others) = others {
        summary.push_str(&format!(
            ", other votes since the first Bet: {}",
            percent(others)
        ));
    }
    summary
}

fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

#[cfg(test)]
mod tests {
    use gamepalate_app::{Discount, SortBy, cost};

    use super::*;

    #[cfg(windows)]
    #[test]
    fn the_saved_key_is_in_credential_manager() {
        assert_eq!(key_text(KeySource::Saved), "Saved in Credential Manager");
    }

    #[cfg(not(windows))]
    #[test]
    fn the_saved_key_is_in_the_system_keyring() {
        assert_eq!(key_text(KeySource::Saved), "Saved in the system keyring");
    }

    #[test]
    fn the_release_shows_as_much_as_steam_tells() {
        // 12 March 2027, at noon UTC
        let release = Some(Timestamp(1_804_852_800_000));

        assert_eq!(coming(release, ReleasePrecision::Day), "Coming 12 Mar 2027");
        assert_eq!(coming(release, ReleasePrecision::Month), "Coming Mar 2027");
        assert_eq!(coming(release, ReleasePrecision::Quarter), "Coming Q1 2027");
        assert_eq!(coming(release, ReleasePrecision::Year), "Coming 2027");
        assert_eq!(coming(release, ReleasePrecision::None), "Coming soon");
        assert_eq!(coming(None, ReleasePrecision::Day), "Coming soon");
    }

    #[test]
    fn the_quarter_follows_the_month() {
        // 1 October 2027, at noon UTC
        let october = Some(Timestamp(1_822_392_000_000));

        assert_eq!(coming(october, ReleasePrecision::Quarter), "Coming Q4 2027");
    }

    #[test]
    fn the_save_says_whether_the_game_has_it() {
        assert_eq!(save_tip(false), "Save · S");
        assert_eq!(save_tip(true), "Saved · S");
        assert_eq!(save_toast("Hades", true), "Hades: saved");
        assert_eq!(save_toast("Hades", false), "Hades: no longer saved");
        assert_eq!(list_toast("Co-op", true), "Added to Co-op");
        assert_eq!(list_toast("Co-op", false), "Removed from Co-op");
    }

    #[test]
    fn each_key_source_has_its_text() {
        assert_eq!(key_text(KeySource::Environment), "From STEAM_API_KEY");
        assert_eq!(key_text(KeySource::Missing), "Missing");
    }

    #[test]
    fn the_line_under_similar_to_says_how_you_know_the_game() {
        assert_eq!(known_from(&KnownFrom::Steam), None);
        let line = |known| known_from(&known).unwrap();
        assert_eq!(line(KnownFrom::PlayedElsewhere), "Played elsewhere");
        assert_eq!(line(KnownFrom::Library), "It's in your library");
        assert_eq!(line(KnownFrom::WouldTry), "You voted Would try");
        assert_eq!(line(KnownFrom::Wishlist), "It's on your wishlist");
        assert_eq!(line(KnownFrom::Followed), "You follow it");
        assert_eq!(
            line(KnownFrom::Family("Puzzle · Mystery".to_string())),
            "It's in your family Puzzle · Mystery"
        );
    }

    #[test]
    fn the_place_in_discover_says_the_position_or_what_leaves_the_game_out() {
        assert_eq!(
            discover_place(&DiscoverPlace::Shown { position: 1214 }, false),
            "#1,214 in Discover"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::InPlay { position: 12 }, false),
            "#12 in Refine, Play"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::Owned), false),
            "Not in Discover: you own it"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::Owned), true),
            "Not in Discover: you played it elsewhere"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::Played(5.0)), false),
            "Not in Discover: you've played it for 5 h"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::Wishlist), false),
            "Not in Discover: it's on your wishlist"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::Followed), false),
            "Not in Discover: you follow it"
        );
        assert_eq!(
            discover_place(
                &DiscoverPlace::LeftOut(LeftOut::BannedTag("Horror".to_string())),
                false
            ),
            "Not in Discover: banned tag Horror"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::ManyReviews(5000)), false),
            "Not in Discover: more than 5,000 reviews"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::LowPositive(70)), false),
            "Not in Discover: under 70% positive"
        );
        assert_eq!(
            discover_place(
                &DiscoverPlace::LeftOut(LeftOut::ReleasedBefore(2024)),
                false
            ),
            "Not in Discover: it came out before 2024"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::ReleasedAfter(2019)), false),
            "Not in Discover: it came out after 2019"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::NoReleaseDate), false),
            "Not in Discover: it has no release date"
        );
        assert_eq!(
            discover_place(&DiscoverPlace::NoMatch, false),
            "Not in Discover: no match with your tastes"
        );
    }

    #[test]
    fn a_deadline_has_day_month_and_time() {
        assert_eq!(
            day_time_in(Timestamp(1_793_369_460_000), &TimeZone::UTC),
            "30 Oct 14:11"
        );
    }

    #[test]
    fn the_time_left_is_rounded_to_the_minute() {
        use std::time::Duration;

        assert_eq!(
            time_left(Duration::from_secs(20)),
            "Less than a minute left"
        );
        assert_eq!(time_left(Duration::from_secs(80)), "About 1 minute left");
        assert_eq!(
            time_left(Duration::from_secs(12 * 60 + 10)),
            "About 12 minutes left"
        );
    }

    const NOW: Timestamp = Timestamp(1_793_638_800_000);
    const HOUR: i64 = 3_600_000;

    #[test]
    fn the_vote_day_drops_the_year_of_today() {
        let today = Date::constant(2026, 10, 30);

        assert_eq!(voted_day("2026-10-30", today), "today");
        assert_eq!(voted_day("2026-10-12", today), "12 Oct");
        assert_eq!(voted_day("2025-03-01", today), "1 Mar 2025");
        assert_eq!(voted_day("someday", today), "someday");
    }

    #[test]
    fn a_long_filter_summary_keeps_the_whole_filters_that_fit() {
        let summary = "≥ 1,350 reviews · ≥ 78% positive · No early access · Without: Anime, Dating Sim, Noir, Visual Novel";

        assert_eq!(
            short_filters(summary, 60).as_deref(),
            Some("≥ 1,350 reviews · ≥ 78% positive · No early access · …")
        );
        assert_eq!(short_filters("On sale · Bets only", 60), None);
        assert_eq!(
            short_filters("Without: Anime, Dating Sim, Noir", 10).as_deref(),
            Some("Without: A…")
        );
    }

    #[test]
    fn the_families_notice_counts_them() {
        assert_eq!(
            families_made(4),
            "Made 4 families from the games you play. You can rename, change or remove them in Profile"
        );
        assert!(families_made(1).starts_with("Made 1 family from"));
    }

    #[test]
    fn the_automatic_note_says_the_day() {
        let today = Date::constant(2026, 11, 12);

        assert_eq!(
            automatic_note("2026-11-10", today),
            "Made on 10 Nov from your games. Edit it to keep it"
        );
        assert_eq!(
            automatic_note("2026-11-12", today),
            "Made today from your games. Edit it to keep it"
        );
        assert_eq!(
            automatic_note("2025-03-01", today),
            "Made on 1 Mar 2025 from your games. Edit it to keep it"
        );
        assert_eq!(
            automatic_note("someday", today),
            "Made from your games. Edit it to keep it"
        );
    }

    #[test]
    fn the_bets_summary_compares_with_the_other_votes() {
        assert_eq!(
            bets_summary(9, 51, Some(0.31)),
            "Bets: 9 of 51 Would try (18%), other votes since the first Bet: 31%"
        );
        assert_eq!(bets_summary(1, 2, None), "Bets: 1 of 2 Would try (50%)");
    }

    fn when_utc(at: Timestamp) -> String {
        when_in(at, NOW, &TimeZone::UTC)
    }

    fn dollars() -> Currency {
        Currency {
            prefix: "$".to_string(),
            suffix: String::new(),
            decimal_separator: Some('.'),
            group_separator: Some(','),
        }
    }

    #[test]
    fn shows_the_time_for_today() {
        assert_eq!(when_utc(Timestamp(NOW.0 - 3 * HOUR)), "today 14:00");
    }

    #[test]
    fn shows_day_and_month_for_an_earlier_day_this_year() {
        assert_eq!(when_utc(Timestamp(NOW.0 - 48 * HOUR)), "31 Oct");
    }

    #[test]
    fn review_hours_keep_a_decimal_under_a_hundred() {
        assert_eq!(hours(34.5), "34.5 h");
        assert_eq!(hours(2.0), "2 h");
        assert_eq!(hours(0.0), "0 h");
        assert_eq!(hours(0.04), "0 h");
        assert_eq!(hours(99.94), "99.9 h");
        assert_eq!(hours(99.96), "100 h");
        assert_eq!(hours(120.4), "120 h");
        assert_eq!(hours(1234.6), "1,235 h");
    }

    #[test]
    fn a_review_says_the_hours_the_day_and_who_found_it_helpful() {
        let mut review = Review {
            id: "1".to_string(),
            recommended: true,
            text: Vec::new(),
            hours_at_review: 34.5,
            hours_now: 120.0,
            written: Timestamp(NOW.0 - 48 * HOUR),
            helpful: 1234,
            language: "english".to_string(),
        };

        assert_eq!(
            review_facts_in(&review, NOW, &TimeZone::UTC),
            "34.5 h at review, 120 h now · 31 Oct · 1,234 found it helpful"
        );
        review.helpful = 1;
        assert!(review_facts_in(&review, NOW, &TimeZone::UTC).ends_with("· 1 found it helpful"));
        review.helpful = 0;
        assert_eq!(
            review_facts_in(&review, NOW, &TimeZone::UTC),
            "34.5 h at review, 120 h now · 31 Oct"
        );
    }

    #[test]
    fn a_review_is_recommended_or_not() {
        assert_eq!(verdict(true), "Recommended");
        assert_eq!(verdict(false), "Not recommended");
    }

    #[test]
    fn a_day_has_no_time_even_today() {
        assert_eq!(
            day_in(Timestamp(NOW.0 - 3 * HOUR), NOW, &TimeZone::UTC),
            "2 Nov"
        );
        assert_eq!(
            day_in(Timestamp(NOW.0 - 365 * 24 * HOUR), NOW, &TimeZone::UTC),
            "2 Nov 2025"
        );
    }

    #[test]
    fn adds_the_year_for_an_earlier_year() {
        assert_eq!(when_utc(Timestamp(NOW.0 - 365 * 24 * HOUR)), "2 Nov 2025");
    }

    #[test]
    fn says_nothing_without_filters_and_leaves_out_the_source_and_the_order() {
        let mut options = SearchOptions {
            signals_only: true,
            sort: SortBy::Price,
            ..SearchOptions::default()
        };
        options.filters.without_voted = true;

        assert_eq!(filters(&options, &Currency::italian(), true), None);
    }

    #[test]
    fn names_the_strictest_filter_when_nothing_passes() {
        let blame = |discarded| Blame {
            filter: "max price",
            discarded,
        };

        assert_eq!(
            empty_because(Some(&blame(1234))),
            "No game passes your filters. Try loosening max price, which removed 1,234 games."
        );
        assert_eq!(
            empty_because(Some(&blame(1))),
            "No game passes your filters. Try loosening max price, which removed 1 game."
        );
        assert_eq!(empty_because(None), "No game passes your filters");
    }

    #[test]
    fn lists_the_active_filters_in_order() {
        let mut options = SearchOptions::default();
        options.filters.only_discounted = true;
        options.filters.max_price_cents = Some(1500);

        assert_eq!(
            filters(&options, &Currency::italian(), true),
            Some("On sale · ≤ 15,00€".to_string())
        );
        assert_eq!(
            filters(&options, &dollars(), true),
            Some("On sale · ≤ $15.00".to_string())
        );
    }

    #[test]
    fn names_the_ranges_and_tags() {
        let mut options = SearchOptions::default();
        options.filters.min_price_cents = Some(499);
        options.filters.max_price_cents = Some(2000);
        options.filters.min_reviews = Some(1000);
        options.filters.tags = vec!["Metroidvania".to_string(), "Souls-like".to_string()];

        assert_eq!(
            filters(&options, &Currency::italian(), true),
            Some("4,99€–20,00€ · ≥ 1,000 reviews · Tags: Metroidvania, Souls-like".to_string())
        );
    }

    #[test]
    fn names_the_release_years_after_the_positive_reviews() {
        let years = |first, last| {
            let mut options = SearchOptions::default();
            options.filters.min_positive_percent = Some(85);
            options.filters.release_from_year = first;
            options.filters.release_to_year = last;
            options.filters.tags = vec!["Puzzle".to_string()];
            filters(&options, &Currency::italian(), true)
        };

        assert_eq!(
            years(Some(2024), Some(2026)),
            Some("≥ 85% positive · Released 2024–2026 · Tags: Puzzle".to_string())
        );
        assert_eq!(
            years(Some(2024), None),
            Some("≥ 85% positive · Released ≥ 2024 · Tags: Puzzle".to_string())
        );
        assert_eq!(
            years(None, Some(2019)),
            Some("≥ 85% positive · Released ≤ 2019 · Tags: Puzzle".to_string())
        );
        assert_eq!(
            years(Some(2019), Some(2019)),
            Some("≥ 85% positive · Released in 2019 · Tags: Puzzle".to_string())
        );
        assert_eq!(
            years(None, None),
            Some("≥ 85% positive · Tags: Puzzle".to_string())
        );
    }

    #[test]
    fn the_end_of_released_says_how_many_games_are_left() {
        assert_eq!(
            end_title(109),
            "You've seen most of what passes your filters"
        );
        assert_eq!(
            end_note(109),
            "Only 109 games are left. Each choice below brings more."
        );
        assert_eq!(
            end_note(1),
            "Only 1 game is left. Each choice below brings more."
        );
        assert_eq!(end_title(0), "No game passes your filters");
        assert_eq!(end_note(0), "Each choice below brings games back");
        assert_eq!(keep_going(109), "Keep going with the 109 games left");
        assert_eq!(keep_going(1), "Keep going with the 1 game left");
    }

    #[test]
    fn the_ways_to_find_more_say_what_they_do_and_what_they_bring() {
        assert_eq!(
            loosening(LooseningKind::MinReviews(200)),
            "Lower the minimum reviews to 200"
        );
        assert_eq!(
            loosening(LooseningKind::MinReviews(1_000)),
            "Lower the minimum reviews to 1,000"
        );
        assert_eq!(
            loosening(LooseningKind::MinPositivePercent(80)),
            "Accept 80% positive"
        );
        assert_eq!(
            loosening(LooseningKind::AnyReleaseDate),
            "Show every release date"
        );
        assert_eq!(gain(1058), "+1,058");
        assert_eq!(gain(9), "+9");
        assert_eq!(
            new_releases_line(90, 100),
            "Out in the last 90 days, at least 100 reviews"
        );
        assert_eq!(loosening(LooseningKind::NewReleases), "New releases");
    }

    #[test]
    fn a_window_is_said_the_same_in_the_menu_the_summary_and_the_reason() {
        let said: Vec<_> = WINDOWS.iter().map(|&days| window(days)).collect();
        assert_eq!(
            said,
            [
                "last day",
                "last week",
                "last month",
                "last 3 months",
                "last 6 months",
                "last year"
            ]
        );
        assert_eq!(window(45), "last 45 days");
        assert_eq!(window_choice(None), "Any time");
        assert_eq!(window_choice(Some(1)), "Last day");
        assert_eq!(window_choice(Some(90)), "Last 3 months");
        assert_eq!(window_choice(Some(45)), "Last 45 days");

        let mut options = SearchOptions::default();
        options.filters.min_positive_percent = Some(85);
        options.filters.released_within_days = Some(7);
        assert_eq!(
            filters(&options, &Currency::italian(), true),
            Some("≥ 85% positive · Released in the last week".to_string())
        );
        options.filters.released_within_days = Some(45);
        assert_eq!(
            filters(&options, &Currency::italian(), true),
            Some("≥ 85% positive · Released in the last 45 days".to_string())
        );
        assert_eq!(
            discover_place(&DiscoverPlace::LeftOut(LeftOut::NotNew(7)), false),
            "Not in Discover: it didn't come out in the last week"
        );
    }

    #[test]
    fn the_currency_symbol_drops_the_spaces() {
        assert_eq!(currency_symbol(&Currency::italian()), "€");
        assert_eq!(currency_symbol(&dollars()), "$");
    }

    #[test]
    fn counts_votes_in_singular_and_plural() {
        assert_eq!(votes_this_session(1), "1 vote this session");
        assert_eq!(votes_this_session(12), "12 votes this session");
        assert_eq!(votes_last_day(40), "40 in the last 24 hours");
    }

    #[test]
    fn groups_thousands() {
        assert_eq!(count(999), "999");
        assert_eq!(count(43_506), "43,506");
        assert_eq!(count(1_234_567), "1,234,567");
    }

    #[test]
    fn shows_the_discounted_price() {
        let price = Price {
            original_cents: 2499,
            discount: Some(Discount {
                percent: 40,
                final_cents: 1499,
                end: None,
            }),
        };

        assert_eq!(super::price(cost(&price), &Currency::italian()), "14,99€");
        assert_eq!(super::price(cost(&price), &dollars()), "$14.99");
        assert_eq!(discount(40), "−40%");
    }

    #[test]
    fn a_currency_without_decimals_shows_none() {
        let yen = Currency {
            prefix: "¥".to_string(),
            suffix: String::new(),
            decimal_separator: None,
            group_separator: Some(','),
        };
        let price = Price {
            original_cents: 902_000,
            discount: None,
        };

        assert_eq!(super::price(cost(&price), &yen), "¥9,020");
    }

    #[test]
    fn says_free_without_a_price() {
        let price = Price {
            original_cents: 0,
            discount: None,
        };

        assert_eq!(super::price(cost(&price), &Currency::italian()), "Free");
    }

    #[test]
    fn says_when_the_discount_ends() {
        let today = Date::constant(2026, 11, 2);
        let ends = |days: i64| {
            ends_in(Timestamp(NOW.0 + days * 24 * HOUR), &TimeZone::UTC, today).map(ends_text)
        };

        assert_eq!(ends(0), Some("Ends today".to_string()));
        assert_eq!(ends(1), Some("Ends tomorrow".to_string()));
        assert_eq!(ends(2), Some("Ends in 2 days".to_string()));
        assert_eq!(ends(7), Some("Ends in 7 days".to_string()));
        assert_eq!(ends(8), Some("Ends 10 Nov".to_string()));
        assert_eq!(ends(-1), Some("Ends today".to_string()));
    }

    #[test]
    fn says_when_the_discount_ends_in_a_column() {
        let today = Date::constant(2026, 11, 2);
        let ends =
            |days: i64| short_ends(Timestamp(NOW.0 + days * 24 * HOUR), &TimeZone::UTC, today);

        assert_eq!(ends(0), Some("Today".to_string()));
        assert_eq!(ends(1), Some("Tomorrow".to_string()));
        assert_eq!(ends(3), Some("In 3 days".to_string()));
        assert_eq!(ends(10), Some("12 Nov".to_string()));
    }

    #[test]
    fn the_original_price_ignores_the_discount() {
        let price = Price {
            original_cents: 1999,
            discount: Some(Discount {
                percent: 85,
                final_cents: 299,
                end: None,
            }),
        };

        let currency = Currency::italian();

        assert_eq!(original_price(&price, &currency), currency.format(1999));
    }

    #[test]
    fn shortens_counts_over_a_thousand() {
        assert_eq!(short_count(999), "999");
        assert_eq!(short_count(1_000), "1k");
        assert_eq!(short_count(1_540), "1.5k");
        assert_eq!(short_count(9_949), "9.9k");
        assert_eq!(short_count(9_950), "10k");
        assert_eq!(short_count(11_039), "11k");
        assert_eq!(short_count(999_499), "999k");
        assert_eq!(short_count(999_500), "1M");
        assert_eq!(short_count(2_345_678), "2.3M");
    }

    #[test]
    fn rounds_the_positive_reviews() {
        let reviews = Reviews {
            total: 43_506,
            positive: 40_461,
        };

        assert_eq!(
            super::reviews(&reviews),
            ("93%".to_string(), "positive of 44k reviews".to_string())
        );
    }

    #[test]
    fn says_when_there_are_no_reviews() {
        let reviews = Reviews {
            total: 0,
            positive: 0,
        };

        assert_eq!(super::reviews(&reviews).1, "No reviews yet");
    }

    #[test]
    fn writes_the_affinity_as_times() {
        assert_eq!(affinity(6.5), "6.5×");
        assert_eq!(affinity(4.0), "4×");
    }

    #[test]
    fn says_how_few_reviews_count() {
        let few = |total, counted_percent| FewReviews {
            total,
            shown_percent: 95,
            counted_percent,
        };

        assert_eq!(
            few_reviews(few(20, 76)),
            "Only 20 reviews, so they count as 76%"
        );
        assert_eq!(
            few_reviews(few(1, 40)),
            "Only 1 review, so it counts as 40%"
        );
        assert_eq!(
            few_reviews(few(1_234, 76)),
            "Only 1,234 reviews, so they count as 76%"
        );
    }

    #[test]
    fn says_how_often_a_bet_comes() {
        assert_eq!(
            bet(10),
            "A game your votes would rank low. 1 in 10 is a Bet."
        );
    }

    #[test]
    fn the_later_tip_says_when_the_game_comes_back() {
        assert_eq!(later_tip(7), "Back in Discover in 7 days");
    }

    #[test]
    fn names_the_steam_deck_support() {
        assert_eq!(
            steam_deck_line(Some(SteamDeck::Verified)),
            "Steam Deck: Verified"
        );
        assert_eq!(steam_deck_line(None), "Steam Deck: Unknown");
    }

    #[test]
    fn lists_modes_and_controller_in_order() {
        let modes = ["Single-player".to_string(), "Online Co-op".to_string()];

        assert_eq!(
            features(&modes, Some(Controller::Full)),
            ["Single-player", "Online Co-op", "Full controller"]
        );
        assert_eq!(
            features(&[], Some(Controller::Partial)),
            ["Partial controller"]
        );
        assert!(features(&[], None).is_empty());
    }

    fn proton(tier: ProtonTier, reports: u32) -> Option<ProtonDb> {
        Some(ProtonDb { tier, reports })
    }

    #[test]
    fn the_protondb_line_counts_the_reports() {
        assert_eq!(
            protondb_line(proton(ProtonTier::Gold, 2797)),
            "ProtonDB: Gold, 2,797 reports"
        );
        assert_eq!(
            protondb_line(proton(ProtonTier::Silver, 1)),
            "ProtonDB: Silver, 1 report"
        );
        assert_eq!(
            protondb_line(proton(ProtonTier::Pending, 0)),
            "ProtonDB: no reports"
        );
        assert_eq!(protondb_line(None), "ProtonDB: no reports");
    }

    #[test]
    fn names_the_developers() {
        let developers = ["Live Wire".to_string(), "Adglobe".to_string()];

        assert_eq!(
            super::developers(&developers).unwrap(),
            "Live Wire, Adglobe"
        );
        assert_eq!(super::developers(&[]), None);
    }

    #[test]
    fn the_byline_joins_year_and_developers() {
        let developers = || Some("Cyanide Studio".to_string());

        assert_eq!(
            byline(Some("2018".to_string()), developers()).unwrap(),
            "2018 · Cyanide Studio"
        );
        assert_eq!(byline(None, developers()).unwrap(), "Cyanide Studio");
        assert_eq!(byline(Some("2018".to_string()), None).unwrap(), "2018");
        assert_eq!(byline(None, None), None);
    }

    fn playtime_summary(bands: &[PlaytimeBand], table: bool) -> Option<String> {
        let mut options = SearchOptions::default();
        options.filters.playtime = bands.to_vec();
        filters(&options, &Currency::italian(), table)
    }

    #[test]
    fn the_summary_joins_neighbouring_playtime_bands() {
        use PlaytimeBand::*;
        let said = |bands: &[PlaytimeBand]| playtime_summary(bands, true).unwrap();

        assert_eq!(said(&[From20To50]), "20–50 h");
        assert_eq!(said(&[Under5]), "Under 5 h");
        assert_eq!(said(&[Over50]), "Over 50 h");
        assert_eq!(said(&[From5To10, From10To20]), "5–20 h");
        assert_eq!(said(&[Under5, From5To10]), "Under 10 h");
        assert_eq!(said(&[From20To50, Over50]), "Over 20 h");
        assert_eq!(said(&[Under5, From20To50]), "Under 5 h, 20–50 h");
        assert_eq!(
            said(&[Under5, From10To20, Over50]),
            "Under 5 h, 10–20 h, Over 50 h"
        );
        assert_eq!(said(&PlaytimeBand::ALL), "Any known playtime");
    }

    #[test]
    fn the_summary_has_no_playtime_without_the_table_or_the_bands() {
        assert_eq!(playtime_summary(&[PlaytimeBand::Over50], false), None);
        assert_eq!(playtime_summary(&[], true), None);
    }

    #[test]
    fn the_playtime_comes_before_the_release_in_the_summary() {
        let mut options = SearchOptions::default();
        options.filters.playtime = vec![PlaytimeBand::From5To10];
        options.filters.release_from_year = Some(2020);
        assert_eq!(
            filters(&options, &Currency::italian(), true).as_deref(),
            Some("5–10 h · Released ≥ 2020")
        );
    }

    #[test]
    fn each_playtime_band_has_its_text() {
        for (band, text) in [
            (PlaytimeBand::Under5, "Under 5 h"),
            (PlaytimeBand::From5To10, "5–10 h"),
            (PlaytimeBand::From10To20, "10–20 h"),
            (PlaytimeBand::From20To50, "20–50 h"),
            (PlaytimeBand::Over50, "Over 50 h"),
        ] {
            assert_eq!(playtime_band(band), text);
        }
    }

    #[test]
    fn takes_the_release_year() {
        assert_eq!(year(Some(Timestamp(1_624_233_600_000))).unwrap(), "2021");
        assert_eq!(year(None), None);
    }

    #[test]
    fn says_what_was_voted() {
        assert_eq!(
            voted("INFRA", Pick::Vote(VoteKind::WouldTry)),
            "INFRA: voted Would try"
        );
        assert_eq!(
            voted("Firewatch", Pick::Vote(VoteKind::NotForMe)),
            "Firewatch: voted Not for me"
        );
    }
}
