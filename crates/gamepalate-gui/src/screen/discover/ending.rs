use gamepalate_app::{
    LooseningKind, NEW_DAYS,
    discover::{RunningLow, Side},
};
use iced::{
    Center, Element, Fill, Right, Theme, padding,
    widget::{button, column, container, row, scrollable, text},
};

use super::{Message, SCROLLBAR_GAP};
use crate::{font, format, screen::game::detail_title, style};

const WIDTH: f32 = 560.0;
const TOP: f32 = 32.0;
const ROW_SPACING: f32 = 12.0;
const ROW_PADDING: f32 = 12.0;
const NUMBER_WIDTH: f32 = 72.0;
const BUTTON_WIDTH: f32 = 104.0;

/// What a row of the page does when its button is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    OpenNew,
    Apply(LooseningKind),
    KeepGoing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    title: String,
    detail: Option<String>,
    number: Option<String>,
    choice: Choice,
}

/// Whether the page has the row of New: not when New has no game, or its search failed.
pub(super) fn offers_new(low: &RunningLow<'_>, new_failed: bool) -> bool {
    match low.new_games {
        Some(games) => games > 0,
        None => !new_failed,
    }
}

// New first, then the ways to widen the filters, the biggest first, then Keep going.
fn rows(low: &RunningLow<'_>, new: Option<u32>) -> Vec<Row> {
    let new = new.map(|min_reviews| Row {
        title: "New releases".to_string(),
        detail: Some(format::new_releases_line(NEW_DAYS, min_reviews)),
        number: low.new_games.map(format::grouped),
        choice: Choice::OpenNew,
    });
    let loosenings = low.loosenings.iter().map(|step| Row {
        title: format::loosening(step.kind),
        detail: None,
        number: Some(format::gain(step.games)),
        choice: Choice::Apply(step.kind),
    });
    let keep_going = (low.left > 0).then(|| Row {
        title: format::keep_going(low.left),
        detail: None,
        number: None,
        choice: Choice::KeepGoing,
    });

    new.into_iter()
        .chain(loosenings)
        .chain(keep_going)
        .collect()
}

/// The page that takes the place of the game when Released runs low. `new` is the minimum
/// reviews of New when the page offers it.
pub(super) fn view<'a>(low: &RunningLow<'_>, new: Option<u32>) -> Element<'a, Message> {
    let mut page = column![
        detail_title(format::end_title(low.left)),
        text(format::end_note(low.left))
            .size(font::NOTE_SIZE)
            .style(style::muted),
    ]
    .spacing(6)
    .padding(padding::bottom(ROW_PADDING));
    for row in rows(low, new) {
        page = page.push(style::separator()).push(line(row));
    }
    page = page.push(style::separator());

    scrollable(
        container(page.max_width(WIDTH))
            .center_x(Fill)
            .padding(padding::right(SCROLLBAR_GAP).top(TOP)),
    )
    .height(Fill)
    .into()
}

fn line<'a>(row: Row) -> Element<'a, Message> {
    let label = column![text(row.title).size(font::BAR_SIZE)]
        .push(
            row.detail
                .map(|detail| text(detail).size(font::NOTE_SIZE).style(style::muted)),
        )
        .spacing(2);
    let number = container(
        text(row.number.unwrap_or_default())
            .size(font::BAR_SIZE)
            .font(font::BOLD),
    )
    .width(NUMBER_WIDTH)
    .align_x(Right);
    let (name, look, message): (_, fn(&Theme, button::Status) -> button::Style, _) =
        match row.choice {
            Choice::OpenNew => ("Open New", style::primary, Message::Side(Side::New)),
            Choice::Apply(kind) => ("Apply", style::secondary, Message::Loosen(kind)),
            Choice::KeepGoing => ("Keep going", style::text_button, Message::KeepGoing),
        };
    let choose = button(container(text(name).size(font::NOTE_SIZE)).center_x(Fill))
        .width(BUTTON_WIDTH)
        .padding([4, 12])
        .style(look)
        .on_press(message);

    row![container(label).width(Fill), number, choose]
        .spacing(ROW_SPACING)
        .align_y(Center)
        .padding([ROW_PADDING, 0.0])
        .into()
}

#[cfg(test)]
mod tests {
    use gamepalate_app::Loosening;

    use super::*;

    fn low(left: usize, new_games: Option<usize>, loosenings: &[Loosening]) -> RunningLow<'_> {
        RunningLow {
            left,
            new_games,
            loosenings,
        }
    }

    fn steps() -> [Loosening; 3] {
        [
            Loosening {
                kind: LooseningKind::MinReviews(200),
                games: 1058,
            },
            Loosening {
                kind: LooseningKind::MinPositivePercent(80),
                games: 536,
            },
            Loosening {
                kind: LooseningKind::AnyReleaseYear,
                games: 20,
            },
        ]
    }

    fn texts(rows: &[Row]) -> Vec<(&str, Option<&str>, Option<&str>)> {
        rows.iter()
            .map(|row| {
                (
                    row.title.as_str(),
                    row.detail.as_deref(),
                    row.number.as_deref(),
                )
            })
            .collect()
    }

    #[test]
    fn the_rows_are_new_the_steps_in_order_and_keep_going() {
        let steps = steps();
        let rows = rows(&low(109, Some(128), &steps), Some(100));

        assert_eq!(
            texts(&rows),
            [
                (
                    "New releases",
                    Some("Out in the last 90 days, at least 100 reviews"),
                    Some("128")
                ),
                ("Lower the minimum reviews to 200", None, Some("+1,058")),
                ("Accept 80% positive", None, Some("+536")),
                ("Show every release year", None, Some("+20")),
                ("Keep going with the 109 games left", None, None),
            ]
        );
        assert_eq!(rows[0].choice, Choice::OpenNew);
        assert_eq!(
            rows[1].choice,
            Choice::Apply(LooseningKind::MinReviews(200))
        );
        assert_eq!(rows[4].choice, Choice::KeepGoing);
    }

    #[test]
    fn the_row_of_new_has_no_number_until_its_first_page_comes() {
        let rows = rows(&low(109, None, &[]), Some(100));

        assert_eq!(rows[0].number, None);
        assert_eq!(rows[0].title, "New releases");
    }

    #[test]
    fn without_games_left_there_is_no_keep_going() {
        let steps = steps();
        let rows = rows(&low(0, Some(12), &steps), Some(100));

        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|row| row.choice != Choice::KeepGoing));
    }

    #[test]
    fn a_page_without_the_row_of_new_starts_with_the_steps() {
        let steps = steps();
        let rows = rows(&low(50, Some(0), &steps), None);

        assert_eq!(rows[0].title, "Lower the minimum reviews to 200");
    }

    #[test]
    fn the_row_of_new_goes_when_new_has_no_games_or_failed() {
        assert!(offers_new(&low(1, Some(3), &[]), false));
        assert!(offers_new(&low(1, None, &[]), false));
        assert!(!offers_new(&low(1, Some(0), &[]), false));
        assert!(!offers_new(&low(1, None, &[]), true));
    }

    #[test]
    fn the_page_is_built_with_and_without_rows() {
        let steps = steps();
        let _: Element<'_, Message> = view(&low(109, Some(128), &steps), Some(100));
        let _: Element<'_, Message> = view(&low(0, None, &steps), None);
    }
}
