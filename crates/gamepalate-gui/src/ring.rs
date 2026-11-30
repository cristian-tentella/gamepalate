//! The ring of the update: it fills clockwise from the top as the update goes on, in the colours
//! of `style::meter`. iced has no round progress bar, so it is drawn on a canvas.

use std::f32::consts::{FRAC_PI_2, TAU};

use iced::{
    Background, Color, Element, Point, Radians, Rectangle, Renderer, Theme, mouse,
    widget::canvas::{self, Frame, Geometry, Path, Stroke, path::Arc, stroke::LineCap},
};

use crate::style;

const WIDTH: f32 = 3.0;

/// How much of the ring is filled, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring(pub f32);

/// Where the filled part ends, clockwise from the top.
pub fn filled_end(fraction: f32) -> f32 {
    -FRAC_PI_2 + TAU * fraction.clamp(0.0, 1.0)
}

/// The ring, `size` wide and high.
pub fn ring<'a, Message: 'a>(ring: Ring, size: f32) -> Element<'a, Message> {
    canvas::Canvas::new(ring).width(size).height(size).into()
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
        let mut frame = Frame::new(renderer, bounds.size());
        let center = frame.center();
        let radius = (bounds.width.min(bounds.height) - WIDTH) / 2.0;
        let mut stroke = |end: f32, color: Color| {
            let path = Path::new(|builder| {
                builder.arc(Arc {
                    center: Point::new(center.x, center.y),
                    radius,
                    start_angle: Radians(-FRAC_PI_2),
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

        stroke(filled_end(1.0), color(meter.background));
        if self.0 > 0.0 {
            stroke(filled_end(self.0), color(meter.bar));
        }

        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn the_ring_fills_clockwise_from_the_top() {
        assert!(close(filled_end(0.0), -FRAC_PI_2));
        assert!(close(filled_end(0.25), 0.0));
        assert!(close(filled_end(0.5), FRAC_PI_2));
        assert!(close(filled_end(1.0), 3.0 * FRAC_PI_2));
    }

    #[test]
    fn the_fill_stays_within_the_circle() {
        assert!(close(filled_end(-0.1), -FRAC_PI_2));
        assert!(close(filled_end(1.2), 3.0 * FRAC_PI_2));
    }
}
