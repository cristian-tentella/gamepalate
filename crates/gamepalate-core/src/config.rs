use crate::{ids::SteamId, region::Region};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub steam_id: Option<SteamId>,
    pub signals: SignalsConfig,
    pub relevance: RelevanceConfig,
    pub results: ResultsConfig,
    pub corrections: CorrectionsConfig,
    pub families: FamiliesConfig,
    pub prices_max_age_hours: u32,
    pub tags_max_age_days: f64,
    pub kept_updates: u32,
    pub renewal_requests: u32,
    pub region: Region,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            steam_id: None,
            signals: SignalsConfig::default(),
            relevance: RelevanceConfig::default(),
            results: ResultsConfig::default(),
            corrections: CorrectionsConfig::default(),
            families: FamiliesConfig::default(),
            prices_max_age_hours: 24,
            tags_max_age_days: 7.0,
            kept_updates: 3,
            renewal_requests: 150,
            region: Region::ITALY,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SignalsConfig {
    pub min_hours: f64,
    pub max_hours: f64,
    pub recent_hours_multiplier: f64,
    pub wishlist_hours: f64,
    pub wishlist_cap: f64,
    pub followed_hours: f64,
    pub would_try_hours: f64,
    pub upcoming_would_try_hours: f64,
    pub elsewhere_hours: f64,
    pub steam_client_hours: Option<bool>,
    pub steam_client_accounts: Option<bool>,
}

impl Default for SignalsConfig {
    fn default() -> Self {
        SignalsConfig {
            min_hours: 2.0,
            max_hours: 200.0,
            recent_hours_multiplier: 3.0,
            wishlist_hours: 5.0,
            wishlist_cap: 1.0,
            followed_hours: 3.0,
            would_try_hours: 5.0,
            upcoming_would_try_hours: 3.0,
            elsewhere_hours: 20.0,
            steam_client_hours: None,
            steam_client_accounts: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RelevanceConfig {
    pub quality_weight: f64,
    pub min_reviews: u32,
    pub votes_weight: f64,
}

impl Default for RelevanceConfig {
    fn default() -> Self {
        RelevanceConfig {
            quality_weight: 0.75,
            min_reviews: 1000,
            votes_weight: 0.25,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultsConfig {
    pub count: usize,
    pub early_access: bool,
    pub min_positive_percent: u8,
    pub bet_every: usize,
}

impl Default for ResultsConfig {
    fn default() -> Self {
        ResultsConfig {
            count: 16,
            early_access: true,
            min_positive_percent: 75,
            bet_every: 10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorrectionsConfig {
    pub boost: f64,
    pub dampen: f64,
}

impl Default for CorrectionsConfig {
    fn default() -> Self {
        CorrectionsConfig {
            boost: 2.0,
            dampen: 0.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FamiliesConfig {
    pub automatic: bool,
}

impl Default for FamiliesConfig {
    fn default() -> Self {
        FamiliesConfig { automatic: true }
    }
}
