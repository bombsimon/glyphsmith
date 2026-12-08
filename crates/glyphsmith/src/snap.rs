//! Snapping a dragged text to the screen's centre and to other texts, with the guides that
//! show what it lined up with.

use eframe::egui::{Rect, Vec2, pos2, vec2};

/// A line a dragged text lined up with, in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Guide {
    /// Whether the line runs up and down, lining up `x`, or across, lining up `y`.
    pub vertical: bool,
    /// Where the line is across the other axis.
    pub position: f32,
    /// Where the line starts and ends along its own axis.
    pub from: f32,
    pub to: f32,
}

/// Something to line up with on one axis: a position, and the stretch of the other axis a
/// guide to it covers.
struct Target {
    position: f32,
    from: f32,
    to: f32,
}

/// How far to move `moving` so its edges or centre line up with the screen's centre or with
/// those of `others`, within `threshold` pixels, and the guides to what it lined up with.
///
/// The move is in whole pixels, as texts sit on them.
pub fn snap(moving: Rect, others: &[Rect], screen: Vec2, threshold: f32) -> (Vec2, Vec<Guide>) {
    let screen_rect = Rect::from_min_size(pos2(0.0, 0.0), screen);
    let along_x = targets(screen_rect, others, true);
    let along_y = targets(screen_rect, others, false);
    let horizontal = snap_axis(
        [moving.left(), moving.center().x, moving.right()],
        &along_x,
        threshold,
    );
    let vertical = snap_axis(
        [moving.top(), moving.center().y, moving.bottom()],
        &along_y,
        threshold,
    );
    let shift = vec2(
        horizontal.as_ref().map_or(0.0, |(shift, _)| *shift),
        vertical.as_ref().map_or(0.0, |(shift, _)| *shift),
    );
    let moved = moving.translate(shift);
    let mut guides = Vec::new();

    for (vertical_line, snapped) in [(true, horizontal), (false, vertical)] {
        let Some((_, lined_up)) = snapped else {
            continue;
        };

        for target in lined_up {
            // A guide reaches the moved text too, so both ends of the alignment show.
            let (start, end) = if vertical_line {
                (moved.top(), moved.bottom())
            } else {
                (moved.left(), moved.right())
            };
            guides.push(Guide {
                vertical: vertical_line,
                position: target.position,
                from: target.from.min(start),
                to: target.to.max(end),
            });
        }
    }

    (shift, guides)
}

/// The screen's centre line and the edges and centres of `others`, along x or along y.
fn targets(screen: Rect, others: &[Rect], along_x: bool) -> Vec<Target> {
    let across = |rect: Rect| {
        if along_x {
            (rect.top(), rect.bottom())
        } else {
            (rect.left(), rect.right())
        }
    };
    let positions = |rect: Rect| {
        if along_x {
            [rect.left(), rect.center().x, rect.right()]
        } else {
            [rect.top(), rect.center().y, rect.bottom()]
        }
    };
    let (screen_from, screen_to) = across(screen);
    let mut targets = vec![Target {
        position: positions(screen)[1],
        from: screen_from,
        to: screen_to,
    }];

    for other in others {
        let (from, to) = across(*other);
        targets.extend(
            positions(*other)
                .into_iter()
                .map(|position| Target { position, from, to }),
        );
    }

    targets
}

/// The whole-pixel shift lining one of `edges` up with the nearest target within
/// `threshold`, and every target that shift lines up with.
fn snap_axis(edges: [f32; 3], targets: &[Target], threshold: f32) -> Option<(f32, Vec<&Target>)> {
    let nearest = targets
        .iter()
        .flat_map(|target| edges.map(|edge| target.position - edge))
        .filter(|distance| distance.abs() <= threshold)
        .min_by(|left, right| left.abs().total_cmp(&right.abs()))?;
    let shift = nearest.round();
    // A centre between two pixels is off by half a pixel once moved by whole ones.
    let lined_up: Vec<&Target> = targets
        .iter()
        .filter(|target| {
            edges
                .iter()
                .any(|edge| (edge + shift - target.position).abs() <= 0.5)
        })
        .collect();

    Some((shift, lined_up))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Vec2 = vec2(454.0, 454.0);

    fn text(left: f32, top: f32, width: f32, height: f32) -> Rect {
        Rect::from_min_size(pos2(left, top), vec2(width, height))
    }

    #[test]
    fn centres_a_text_near_the_middle_with_a_line_across_the_screen() {
        let (shift, guides) = snap(text(100.0, 40.0, 250.0, 30.0), &[], SCREEN, 6.0);

        assert_eq!(shift, vec2(2.0, 0.0));
        assert_eq!(
            guides,
            [Guide {
                vertical: true,
                position: 227.0,
                from: 0.0,
                to: 454.0
            }]
        );
    }

    #[test]
    fn lines_up_with_another_texts_edge_reaching_both_texts() {
        let other = text(60.0, 300.0, 80.0, 20.0);
        let (shift, guides) = snap(text(63.0, 100.0, 30.0, 20.0), &[other], SCREEN, 6.0);

        assert_eq!(shift, vec2(-3.0, 0.0));
        assert_eq!(
            guides,
            [Guide {
                vertical: true,
                position: 60.0,
                from: 100.0,
                to: 320.0
            }]
        );
    }

    #[test]
    fn stays_put_when_nothing_is_near() {
        let (shift, guides) = snap(text(10.0, 10.0, 40.0, 20.0), &[], SCREEN, 6.0);

        assert_eq!(shift, Vec2::ZERO);
        assert!(guides.is_empty());
    }

    #[test]
    fn snaps_both_axes_at_once() {
        let (shift, guides) = snap(text(205.0, 214.0, 40.0, 20.0), &[], SCREEN, 6.0);

        assert_eq!(shift, vec2(2.0, 3.0));
        assert_eq!(guides.len(), 2);
    }
}
