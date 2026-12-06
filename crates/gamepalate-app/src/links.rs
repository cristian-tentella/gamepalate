use gamepalate_core::ids::AppId;

pub fn play_url(id: AppId) -> String {
    format!("steam://rungameid/{}", id.0)
}

pub fn library_url(id: AppId) -> String {
    format!("steam://nav/games/details/{}", id.0)
}

/// The store page of a game in the Steam client.
pub fn store_client_url(id: AppId) -> String {
    format!("steam://store/{}", id.0)
}

pub fn protondb_url(id: AppId) -> String {
    format!("https://www.protondb.com/app/{}", id.0)
}

pub fn hltb_url(name: &str) -> String {
    format!("https://howlongtobeat.com/?q={}", search_text(name))
}

pub fn eneba_url(name: &str) -> String {
    format!(
        "https://www.eneba.com/it/store/all?drms%5B%5D=steam&regions%5B%5D=global&regions%5B%5D=europe&sortBy=PRICE_ASC&text={}",
        search_text(name)
    )
}

fn search_text(name: &str) -> String {
    let name: String = name.chars().filter(|c| !"™®©".contains(*c)).collect();
    let mut encoded = String::new();
    for byte in name.trim().bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_by_name_without_trademarks() {
        assert_eq!(
            hltb_url("Hades™ II: Café & Co. "),
            "https://howlongtobeat.com/?q=Hades%20II%3A%20Caf%C3%A9%20%26%20Co."
        );
        assert!(eneba_url("Celeste").ends_with("&text=Celeste"));
        assert_eq!(
            eneba_url("Celeste"),
            "https://www.eneba.com/it/store/all?drms%5B%5D=steam&regions%5B%5D=global&regions%5B%5D=europe&sortBy=PRICE_ASC&text=Celeste"
        );
    }

    #[test]
    fn opens_a_game_in_steam_by_its_app_id() {
        assert_eq!(play_url(AppId(1145360)), "steam://rungameid/1145360");
        assert_eq!(
            library_url(AppId(1145360)),
            "steam://nav/games/details/1145360"
        );
        assert_eq!(store_client_url(AppId(1145360)), "steam://store/1145360");
    }

    #[test]
    fn the_protondb_page_is_the_one_of_the_game() {
        assert_eq!(
            protondb_url(AppId(1085660)),
            "https://www.protondb.com/app/1085660"
        );
    }
}
