use gamepalate_app::{LooseningKind, NEW_DAYS, NEW_MIN_REVIEWS, discover::RunningLow};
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
    Apply(LooseningKind),
    KeepGoing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    title: String,
    detail: Option<String>,
    number: Option<String>,
    choice: Choice,
    // New releases has the primary button
    primary: bool,
}

// The ways to find more, New releases first and the others from the biggest, then Keep going.
fn rows(low: &RunningLow<'_>) -> Vec<Row> {
    let loosenings = low.loosenings.iter().map(|step| {
        let new = step.kind == LooseningKind::NewReleases;
        Row {
            title: format::loosening(step.kind),
            detail: new.then(|| format::new_releases_line(NEW_DAYS, NEW_MIN_REVIEWS)),
            number: Some(if new {
                format::grouped(step.games)
            } else {
                format::gain(step.games)
            }),
            choice: Choice::Apply(step.kind),
            primary: new,
        }
    });
    let keep_going = (low.left > 0).then(|| Row {
        title: format::keep_going(low.left),
        detail: None,
        number: None,
        choice: Choice::KeepGoing,
        primary: false,
    });

    loosenings.chain(keep_going).collect()
}

/// The page that takes the place of the game when Released runs low.
pub(super) fn view<'a>(low: &RunningLow<'_>) -> Element<'a, Message> {
    let mut page = column![
        detail_title(format::end_title(low.left)),
        text(format::end_note(low.left))
            .size(font::NOTE_SIZE)
            .style(style::muted),
    ]
    .spacing(6)
    .padding(padding::bottom(ROW_PADDING));
    for row in rows(low) {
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
            Choice::Apply(kind) if row.primary => ("Apply", style::primary, Message::Loosen(kind)),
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

    fn low(left: usize, loosenings: &[Loosening]) -> RunningLow<'_> {
        RunningLow { left, loosenings }
    }

    fn steps() -> [Loosening; 4] {
        [
            Loosening {
                kind: LooseningKind::NewReleases,
                games: 128,
            },
            Loosening {
                kind: LooseningKind::MinReviews(200),
                games: 1058,
            },
            Loosening {
                kind: LooseningKind::MinPositivePercent(80),
                games: 536,
            },
            Loosening {
                kind: LooseningKind::AnyReleaseDate,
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
    fn the_rows_are_new_releases_the_steps_in_order_and_keep_going() {
        let steps = steps();
        let rows = rows(&low(109, &steps));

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
                ("Show every release date", None, Some("+20")),
                ("Keep going with the 109 games left", None, None),
            ]
        );
        assert_eq!(rows[0].choice, Choice::Apply(LooseningKind::NewReleases));
        assert!(rows[0].primary);
        assert!(rows[1..].iter().all(|row| !row.primary));
        assert_eq!(
            rows[1].choice,
            Choice::Apply(LooseningKind::MinReviews(200))
        );
        assert_eq!(rows[4].choice, Choice::KeepGoing);
    }

    #[test]
    fn without_games_left_there_is_no_keep_going() {
        let steps = steps();
        let rows = rows(&low(0, &steps));

        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|row| row.choice != Choice::KeepGoing));
    }

    #[test]
    fn a_page_without_new_releases_starts_with_the_steps() {
        let steps = steps();
        let rows = rows(&low(50, &steps[1..]));

        assert_eq!(rows[0].title, "Lower the minimum reviews to 200");
        assert!(rows.iter().all(|row| !row.primary));
    }

    #[test]
    fn the_page_is_built_with_and_without_rows() {
        let steps = steps();
        let _: Element<'_, Message> = view(&low(109, &steps));
        let _: Element<'_, Message> = view(&low(0, &steps[1..]));
    }
}
