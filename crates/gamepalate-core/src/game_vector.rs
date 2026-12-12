use rayon::prelude::*;

use crate::{
    audience::AudienceRow,
    catalog::Catalog,
    ids::AppId,
    quality::quality,
    tag_vector::{TagVector, norm, tf_idf_vector},
};

#[derive(Debug, Clone)]
pub struct GameVector {
    pub id: AppId,
    pub tag_vector: TagVector,
    pub norm: f64,
    pub quality: f64,
    pub audience: Option<AudienceRow>,
}

pub fn game_vectors(catalog: &Catalog) -> Vec<GameVector> {
    let audience = catalog.shared_audience();

    catalog
        .games()
        .par_iter()
        .map(|game| {
            let tag_vector = tf_idf_vector(&game.tags, &catalog.idf);
            let norm = norm(&tag_vector);

            GameVector {
                id: game.id,
                tag_vector,
                norm,
                quality: quality(&game.reviews),
                audience: AudienceRow::new(&audience, game.id),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, sync::Arc};

    use super::*;
    use crate::{
        audience::Audience,
        catalog::Freshness,
        currency::Currency,
        game::{Game, Price, Reviews},
        region::Region,
        timestamp::Timestamp,
    };

    fn catalog() -> Catalog {
        let game = |id: u32| Game {
            id: AppId(id),
            name: format!("game {id}"),
            price: Price {
                original_cents: 0,
                discount: None,
            },
            reviews: Reviews {
                total: 10,
                positive: 5,
            },
            is_early_access: false,
            tags: Vec::new(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        };
        Catalog::new(
            vec![game(1), game(2), game(3)],
            BTreeMap::new(),
            BTreeMap::new(),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        )
    }

    #[test]
    fn a_game_in_the_table_points_at_its_row_and_the_rest_have_none() {
        let bare = game_vectors(&catalog());
        assert!(bare.iter().all(|vector| vector.audience.is_none()));

        let table = Arc::new(
            Audience::new(
                20261212,
                1,
                vec![AppId(1), AppId(3), AppId(9)],
                vec![0.5, 1.5, 2.5],
            )
            .unwrap(),
        );
        let rich = game_vectors(&catalog().with_audience(Arc::clone(&table)));

        let rows: Vec<Option<&[f32]>> = rich
            .iter()
            .map(|vector| vector.audience.as_ref().map(|row| row.values()))
            .collect();
        assert_eq!(rows, [Some(&[0.5][..]), None, Some(&[1.5][..])]);
        assert_eq!(Arc::strong_count(&table), 1 + 2);
        for (a, b) in bare.iter().zip(&rich) {
            assert_eq!((a.id, a.norm, a.quality), (b.id, b.norm, b.quality));
            assert_eq!(a.tag_vector, b.tag_vector);
        }
    }
}
