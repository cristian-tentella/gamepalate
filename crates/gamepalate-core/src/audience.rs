use std::sync::Arc;

use crate::ids::AppId;

/// The audience of each game: a few numbers per game, taken from who reviewed
/// it, as they are in the file. Empty when there is no file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Audience {
    date: u32,
    columns: usize,
    ids: Vec<AppId>,
    values: Vec<f32>,
    means: Vec<f64>,
    variances: Vec<f64>,
}

impl Audience {
    /// `None` when the ids are not in strictly ascending order, there are no
    /// columns, or the numbers are not `ids.len() * columns`.
    pub fn new(date: u32, columns: usize, ids: Vec<AppId>, values: Vec<f32>) -> Option<Audience> {
        let sorted = ids.windows(2).all(|pair| pair[0] < pair[1]);
        let fits = ids.len().checked_mul(columns) == Some(values.len());
        if columns == 0 || !sorted || !fits {
            return None;
        }

        let (means, variances) = means_and_variances(&values, columns);
        Some(Audience {
            date,
            columns,
            ids,
            values,
            means,
            variances,
        })
    }

    /// The day of the data, as `YYYYMMDD`.
    pub fn date(&self) -> u32 {
        self.date
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn ids(&self) -> &[AppId] {
        &self.ids
    }

    /// The mean of each column over all the games of the table.
    pub fn means(&self) -> &[f64] {
        &self.means
    }

    /// The variance of each column over all the games of the table.
    pub fn variances(&self) -> &[f64] {
        &self.variances
    }

    pub fn get(&self, id: AppId) -> Option<&[f32]> {
        let i = self.ids.binary_search(&id).ok()?;
        Some(&self.values[i * self.columns..(i + 1) * self.columns])
    }
}

fn means_and_variances(values: &[f32], columns: usize) -> (Vec<f64>, Vec<f64>) {
    let rows = || values.chunks_exact(columns);
    let n = rows().len().max(1) as f64;

    let mut sums = vec![0.0; columns];
    for row in rows() {
        for (sum, &x) in sums.iter_mut().zip(row) {
            *sum += f64::from(x);
        }
    }
    let means: Vec<f64> = sums.iter().map(|sum| sum / n).collect();

    let mut squares = vec![0.0; columns];
    for row in rows() {
        for ((square, mean), &x) in squares.iter_mut().zip(&means).zip(row) {
            *square += (f64::from(x) - mean).powi(2);
        }
    }
    let variances = squares.iter().map(|square| square / n).collect();

    (means, variances)
}

/// One game's numbers in a shared table: a pointer and a row, never a copy.
#[derive(Clone)]
pub struct AudienceRow {
    table: Arc<Audience>,
    row: usize,
}

impl AudienceRow {
    /// `None` for a game that is not in the table, or has only zeros: it has no direction.
    pub fn new(table: &Arc<Audience>, id: AppId) -> Option<AudienceRow> {
        let row = table.ids.binary_search(&id).ok()?;
        let row = AudienceRow {
            table: Arc::clone(table),
            row,
        };
        row.values()
            .iter()
            .any(|&value| value != 0.0)
            .then_some(row)
    }

    /// The numbers brought to length 1.
    pub fn unit(&self) -> Vec<f64> {
        let values = || self.values().iter().map(|&value| f64::from(value));
        let norm = values().map(|value| value * value).sum::<f64>().sqrt();
        values().map(|value| value / norm).collect()
    }

    pub fn values(&self) -> &[f32] {
        let columns = self.table.columns;
        &self.table.values[self.row * columns..(self.row + 1) * columns]
    }
}

impl std::fmt::Debug for AudienceRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudienceRow")
            .field("id", &self.table.ids[self.row])
            .finish()
    }
}

impl PartialEq for AudienceRow {
    fn eq(&self, other: &AudienceRow) -> bool {
        self.values() == other.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[u32]) -> Vec<AppId> {
        ids.iter().copied().map(AppId).collect()
    }

    #[test]
    fn a_game_is_found_by_its_id() {
        let audience =
            Audience::new(20261212, 2, ids(&[10, 30]), vec![1.0, 2.0, -3.0, 4.5]).unwrap();

        assert_eq!(audience.len(), 2);
        assert_eq!(audience.columns(), 2);
        assert_eq!(audience.date(), 20261212);
        assert_eq!(audience.get(AppId(30)), Some(&[-3.0, 4.5][..]));
        assert_eq!(audience.get(AppId(10)), Some(&[1.0, 2.0][..]));
        assert_eq!(audience.get(AppId(20)), None);
    }

    #[test]
    fn a_row_points_into_the_table_without_copying_it() {
        let table = Arc::new(
            Audience::new(20261212, 2, ids(&[10, 30]), vec![1.0, 2.0, -3.0, 4.5]).unwrap(),
        );

        let row = AudienceRow::new(&table, AppId(30)).unwrap();

        assert_eq!(row.values(), &[-3.0, 4.5][..]);
        assert_eq!(Arc::strong_count(&table), 2);
        assert_eq!(row, row.clone());
        assert!(AudienceRow::new(&table, AppId(20)).is_none());
        assert!(AudienceRow::new(&Arc::default(), AppId(10)).is_none());
    }

    #[test]
    fn a_row_has_length_one_and_a_row_of_zeros_is_no_row() {
        let table = Arc::new(
            Audience::new(20261212, 2, ids(&[10, 30]), vec![0.0, 0.0, -3.0, 4.0]).unwrap(),
        );

        assert_eq!(
            AudienceRow::new(&table, AppId(30)).unwrap().unit(),
            [-0.6, 0.8]
        );
        assert!(AudienceRow::new(&table, AppId(10)).is_none());
    }

    #[test]
    fn each_column_has_its_mean_and_variance() {
        let table = Audience::new(0, 2, ids(&[1, 2]), vec![1.0, 5.0, 3.0, 5.0]).unwrap();
        assert_eq!(table.means(), [2.0, 5.0]);
        assert_eq!(table.variances(), [1.0, 0.0]);

        let one = Audience::new(0, 2, ids(&[1]), vec![1.0, -5.0]).unwrap();
        assert_eq!(one.means(), [1.0, -5.0]);
        assert_eq!(one.variances(), [0.0, 0.0]);

        let none = Audience::new(0, 2, Vec::new(), Vec::new()).unwrap();
        assert_eq!(none.means(), [0.0, 0.0]);
        assert_eq!(none.variances(), [0.0, 0.0]);
    }

    #[test]
    fn the_default_is_empty() {
        let audience = Audience::default();

        assert!(audience.is_empty());
        assert_eq!(audience.get(AppId(10)), None);
    }

    #[test]
    fn ids_out_of_order_or_numbers_that_do_not_fit_are_refused() {
        assert!(Audience::new(0, 1, ids(&[2, 1]), vec![0.0, 0.0]).is_none());
        assert!(Audience::new(0, 1, ids(&[1, 1]), vec![0.0, 0.0]).is_none());
        assert!(Audience::new(0, 2, ids(&[1]), vec![0.0]).is_none());
        assert!(Audience::new(0, 0, ids(&[1]), Vec::new()).is_none());
    }
}
