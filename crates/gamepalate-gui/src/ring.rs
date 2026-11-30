//! The ring of the update: one arc for each step, in the colours of `style::meter`. iced has no
//! round progress bar, so it is drawn on a canvas.

use std::f32::consts::{FRAC_PI_2, TAU};

use iced::{
    Background, Color, Element, Point, Radians, Rectangle, Renderer, Theme, mouse,
    widget::canvas::{self, Frame, Geometry, Path, Stroke, path::Arc, stroke::LineCap},
};

use crate::style;

pub const SIZE: f32 = 16.0;
const WIDTH: f32 = 3.0;
const GAP: f32 = 0.5;

/// The step that is running: it fills as it goes, or pulses when it cannot say how far it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Current {
    Fraction(f32),
    Pulse(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub arcs: usize,
    pub done: usize,
    pub current: Current,
}

impl Ring {
    pub fn full() -> Ring {
        Ring {
            arcs: 1,
            done: 1,
            current: Current::Fraction(0.0),
        }
    }
}

/// Where each arc starts and ends, clockwise from the top. One arc alone is the whole circle.
pub fn arc_angles(arcs: usize) -> Vec<(f32, f32)> {
    let top = -FRAC_PI_2;
    if arcs <= 1 {
        return vec![(top, top + TAU)];
    }
    let share = TAU / arcs as f32;

    (0..arcs)
        .map(|arc| {
            let start = top + share * arc as f32 + GAP / 2.0;
            (start, start + share - GAP)
        })
        .collect()
}

pub fn ring<'a, Message: 'a>(ring: Ring) -> Element<'a, Message> {
    canvas::Canvas::new(ring).width(SIZE).height(SIZE).into()
}

fn color(background: Background) -> Color {
    match background {
        Background::Color(color) => color,
        Background::Gradient(_) => Color::TRANSPARENT,
    }
}

impl<Message> canvas::Program<Message> for Ring {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let meter = style::meter(theme);
        let (empty, filled) = (color(meter.background), color(meter.bar));
        let mut frame = Frame::new(renderer, bounds.size());
        let center = frame.center();
        let radius = (bounds.width.min(bounds.height) - WIDTH) / 2.0;
        let mut stroke = |start: f32, end: f32, color: Color| {
            let path = Path::new(|builder| {
                builder.arc(Arc {
                    center: Point::new(center.x, center.y),
                    radius,
                    start_angle: Radians(start),
                    end_angle: Radians(end),
                });
            });
            frame.stroke(
                &path,
                Stroke::default()
                    .with_width(WIDTH)
                    .with_color(color)
                    .with_line_cap(LineCap::Butt),
            );
        };

        for (arc, (start, end)) in arc_angles(self.arcs).into_iter().enumerate() {
            if arc < self.done {
                stroke(start, end, filled);
                continue;
            }
            stroke(start, end, empty);
            if arc > self.done {
                continue;
            }
            match self.current {
                Current::Fraction(fraction) if fraction > 0.0 => {
                    stroke(start, start + (end - start) * fraction.min(1.0), filled);
                }
                Current::Fraction(_) => {}
                Current::Pulse(alpha) => stroke(start, end, filled.scale_alpha(alpha)),
            }
        }

        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn one_arc_is_the_whole_circle_from_the_top() {
        let angles = arc_angles(1);

        assert_eq!(angles.len(), 1);
        assert!(close(angles[0].0, -FRAC_PI_2));
        assert!(close(angles[0].1, 3.0 * FRAC_PI_2));
    }

    #[test]
    fn two_arcs_are_halves_with_a_gap_between() {
        let angles = arc_angles(2);

        assert!(close(angles[0].0, -FRAC_PI_2 + GAP / 2.0));
        assert!(close(angles[0].1, FRAC_PI_2 - GAP / 2.0));
        assert!(close(angles[1].0, FRAC_PI_2 + GAP / 2.0));
        assert!(close(angles[1].1, 3.0 * FRAC_PI_2 - GAP / 2.0));
    }

    #[test]
    fn four_arcs_are_quarters_of_the_same_length() {
        let angles = arc_angles(4);

        assert_eq!(angles.len(), 4);
        for (arc, (start, end)) in angles.iter().enumerate() {
            assert!(close(
                *start,
                -FRAC_PI_2 + arc as f32 * FRAC_PI_2 + GAP / 2.0
            ));
            assert!(close(end - start, PI / 2.0 - GAP));
        }
    }
}
