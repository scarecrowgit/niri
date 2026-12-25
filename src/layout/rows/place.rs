//! Where the strips and windows of the overview in rows go: pure functions of sizes.

use niri_ipc::OverviewDirection;
use smithay::utils::{Logical, Point, Rectangle, Size};

/// The least zoom. What does not fit at this one scrolls.
pub const ZOOM_FLOOR: f64 = 0.08;
/// The steps in which the zoom goes down until everything fits.
const ZOOM_STEP: f64 = 0.002;

/// From the strips of a row to its captions, and the height of a line of them.
pub const CAPTION_GAP: f64 = 10.;
pub const CAPTION_LINE: f64 = 20.;
/// A column has no more lines of captions than this.
pub const MAX_CAPTIONS: usize = 5;

/// An empty workspace takes at least this much of a row.
pub const EMPTY_WIDTH: f64 = 72.;

/// What a workspace puts into the rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Strip {
    /// Windows of this width together, in workspace pixels.
    Windows(f64),
    /// The empty workspace at the end; it wants this width in workspace pixels.
    Spare(f64),
    /// An empty workspace between others.
    Empty,
}

/// The room for the rows on the screen, and the distances in it, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub area: Rectangle<f64, Logical>,
    pub gap: f64,
    pub row_gap: f64,
    pub max_zoom: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// Where the strip goes on the screen, before scrolling and without its captions.
    pub rect: Rectangle<f64, Logical>,
    pub row: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub zoom: f64,
    /// The height of all rows with their captions.
    pub height: f64,
    /// For each strip.
    pub places: Vec<Place>,
}

/// Row, distance from its start and width of each strip at `zoom`.
fn wrap(strips: &[Strip], zoom: f64, room: &Room) -> Vec<(usize, f64, f64)> {
    let fit = room.area.size.w;
    let (mut row, mut x) = (0, 0.);
    let place = |strip: &Strip| {
        let width = match strip {
            Strip::Windows(width) | Strip::Spare(width) => width * zoom,
            Strip::Empty => EMPTY_WIDTH,
        };
        let least = match strip {
            Strip::Spare(_) => width.min(EMPTY_WIDTH),
            _ => width,
        };
        if x > 0. && x + least > fit {
            row += 1;
            x = 0.;
        }
        let shown = match strip {
            Strip::Spare(_) => width.min(fit - x).max(least),
            _ => width,
        };
        let placed = (row, x, shown);
        x += width + room.gap;
        placed
    };
    strips.iter().map(place).collect()
}

/// Puts the strips into rows like words, at the largest zoom at which all of them fit.
///
/// `height` is the one of the strips in workspace pixels, `lines` how many lines of captions are
/// under every row.
pub fn place(strips: &[Strip], height: f64, lines: usize, room: &Room) -> Placement {
    let captions = CAPTION_GAP + lines as f64 * CAPTION_LINE;
    let widest = strips.iter().map(|strip| match strip {
        Strip::Windows(width) | Strip::Spare(width) => *width,
        Strip::Empty => 0.,
    });
    let widest = widest.fold(0., f64::max);

    let at_zoom = |zoom: f64| {
        let wrapped = wrap(strips, zoom, room);
        let rows = wrapped.last().map_or(0, |(row, _, _)| row + 1) as f64;
        let total = rows * (height * zoom + captions) + (rows - 1.).max(0.) * room.row_gap;
        (wrapped, total)
    };

    let max = room.max_zoom.max(0.001);
    let floor = ZOOM_FLOOR.min(max);
    let mut zoom = max;
    let mut step = 0.;
    let (wrapped, total) = loop {
        let (wrapped, total) = at_zoom(zoom);
        let fits = total <= room.area.size.h && widest * zoom <= room.area.size.w;
        if fits || zoom <= floor {
            break (wrapped, total);
        }
        step += 1.;
        zoom = f64::max(max - step * ZOOM_STEP, floor);
    };

    // In the middle, or from the top if there is more than fits.
    let lead = f64::max((room.area.size.h - total) / 2., 0.);
    let top = room.area.loc.y + lead;
    let pitch = height * zoom + captions + room.row_gap;
    let places = wrapped.into_iter().map(|(row, x, width)| {
        let loc = Point::from((room.area.loc.x + x, top + row as f64 * pitch));
        let rect = Rectangle::new(loc, Size::from((width, height * zoom)));
        Place { rect, row }
    });
    Placement {
        zoom,
        height: total,
        places: places.collect(),
    }
}

/// How far the rows are scrolled up so that the row from `top` to `bottom` (without scrolling) is
/// in sight, starting from `scroll` and moving no further than necessary.
pub fn scroll_to(room: &Room, height: f64, (top, bottom): (f64, f64), scroll: f64) -> f64 {
    let max = f64::max(height - room.area.size.h, 0.);
    let (first, last) = (room.area.loc.y, room.area.loc.y + room.area.size.h);
    let scroll = if top - scroll < first {
        top - first
    } else if bottom - scroll > last {
        bottom - last
    } else {
        scroll
    };
    scroll.clamp(0., max)
}

/// The window to aim at next, from the one at `at`, of windows at these places in reading order.
///
/// Left and right go through all of them, around the ends. Up and down go to the nearest one in
/// that direction, by its middle, if there is any; a distance to the side counts twice.
pub fn next_window(
    windows: &[Rectangle<f64, Logical>],
    at: Option<usize>,
    direction: OverviewDirection,
) -> Option<usize> {
    let count = windows.len();
    let Some(at) = at.filter(|at| *at < count) else {
        return (count > 0).then_some(0);
    };

    let middle = |idx: usize| {
        let rect: &Rectangle<f64, Logical> = &windows[idx];
        rect.loc + rect.size.downscale(2.).to_point()
    };
    let nearest = |sign: f64| {
        let from = middle(at);
        let distance = |idx: usize| {
            let to = middle(idx) - from;
            to.y.abs() + to.x.abs() * 2.
        };
        (0..count)
            .filter(|idx| (middle(*idx).y - from.y) * sign > 1.)
            .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
    };
    match direction {
        OverviewDirection::Left => Some((at + count - 1) % count),
        OverviewDirection::Right => Some((at + 1) % count),
        OverviewDirection::Up => nearest(-1.).or(Some(at)),
        OverviewDirection::Down => nearest(1.).or(Some(at)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The room of the design: 1920x1080 with a rail of 64 and a bar of 52.
    fn room() -> Room {
        Room {
            area: Rectangle::new(Point::from((96., 112.)), Size::from((1792., 850.))),
            gap: 48.,
            row_gap: 24.,
            max_zoom: 0.46,
        }
    }
    const HEIGHT: f64 = 1004.;

    /// A strip of columns with these shares of the width, as niri makes them.
    fn strip(columns: &[f64]) -> Strip {
        let widths = columns.iter().map(|share| share * (1856. - 12.) - 12.);
        Strip::Windows(widths.sum::<f64>() + 12. * (columns.len() - 1) as f64)
    }

    const HALF: f64 = 1. / 2.;
    const THIRD: f64 = 1. / 3.;
    const QUARTER: f64 = 1. / 4.;
    const SPARE: Strip = Strip::Spare(910.);

    /// Row, left edge and width of every place, to a thousandth.
    #[track_caller]
    fn check(placement: &Placement, zoom: f64, tops: &[f64], expected: &[(usize, f64, f64)]) {
        assert!((placement.zoom - zoom).abs() < 1e-9, "{}", placement.zoom);
        assert_eq!(placement.places.len(), expected.len());
        for (place, (row, x, width)) in placement.places.iter().zip(expected) {
            assert_eq!(place.row, *row);
            let Rectangle { loc, size } = place.rect;
            let actual = [loc.x, loc.y, size.w, size.h];
            let expected = [*x, tops[*row], *width, HEIGHT * zoom];
            for (actual, expected) in actual.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-3, "{place:?} {expected}");
            }
        }
    }

    /// The numbers here are those that the source of the design computes.
    #[test]
    fn places_of_the_design_with_13_windows() {
        let strips = [
            strip(&[HALF, HALF]),
            strip(&[QUARTER, HALF, THIRD]),
            strip(&[HALF, THIRD]),
            strip(&[2. / 3., THIRD]),
            strip(&[HALF, HALF]),
            SPARE,
        ];
        let expected = [
            (0, 96., 578.912),
            (0, 722.912, 627.471),
            (0, 1398.383, 481.795),
            (1, 96., 578.912),
            (1, 722.912, 578.912),
            (1, 1349.824, 287.560),
        ];
        let placement = place(&strips, HEIGHT, 2, &room());
        check(&placement, 0.316, &[157.736, 549.], &expected);
    }

    #[test]
    fn places_of_the_design_with_26_windows() {
        let strips = [
            strip(&[HALF, HALF, THIRD]),
            strip(&[QUARTER, HALF, THIRD, HALF]),
            strip(&[HALF, THIRD, THIRD]),
            strip(&[2. / 3., THIRD]),
            strip(&[HALF, HALF]),
            strip(&[HALF, QUARTER, HALF]),
            strip(&[THIRD, THIRD, THIRD]),
            SPARE,
        ];
        let expected = [
            (0, 96., 479.547),
            (0, 623.547, 569.903),
            (0, 1241.449, 419.309),
            (1, 96., 359.072),
            (1, 503.072, 359.072),
            (1, 910.144, 449.428),
            (1, 1407.572, 359.072),
            // The rest of the row is all it gets.
            (1, 1814.644, 73.356),
        ];
        let placement = place(&strips, HEIGHT, 3, &room());
        check(&placement, 0.196, &[258.216, 549.], &expected);
    }

    #[test]
    fn few_windows_get_the_largest_zoom() {
        let placement = place(&[strip(&[HALF]), SPARE], HEIGHT, 1, &room());
        let width = 910. * 0.46;
        let top = 112. + (850. - 1004. * 0.46 - 30.) / 2.;
        let expected = [(0, 96., width), (0, 96. + width + 48., width)];
        check(&placement, 0.46, &[top], &expected);
        // Only an empty workspace.
        let placement = place(&[SPARE], HEIGHT, 1, &room());
        check(&placement, 0.46, &[top], &[(0, 96., width)]);
        assert_eq!(place(&[], HEIGHT, 0, &room()).places, []);
    }

    #[test]
    fn a_long_strip_sets_the_zoom() {
        let placement = place(&[Strip::Windows(9000.), SPARE], HEIGHT, 1, &room());
        assert!(9000. * placement.zoom <= 1792.);
        assert!(9000. * (placement.zoom + 0.002) > 1792.);
        assert_eq!(placement.places[1].row, 1);
    }

    #[test]
    fn empty_workspaces_are_narrow_except_the_last_one() {
        let strips = [Strip::Empty, strip(&[HALF]), Strip::Empty, SPARE];
        let placement = place(&strips, HEIGHT, 1, &room());
        let widths = placement.places.iter().map(|place| place.rect.size.w);
        let half = 910. * 0.46;
        assert_eq!(widths.collect::<Vec<_>>(), [72., half, 72., half]);
        assert_eq!(placement.places[1].rect.loc.x, 96. + 72. + 48.);
    }

    #[test]
    fn too_many_workspaces_scroll() {
        let strips = vec![strip(&[HALF, HALF]); 90];
        let placement = place(&strips, HEIGHT, 1, &room());
        assert_eq!(placement.zoom, ZOOM_FLOOR);
        assert!(placement.height > 850.);
        assert_eq!(placement.places[0].rect.loc.y, 112.);

        // Only as far as needed for the row, and not past the ends.
        let last = placement.places[89].rect.loc.y;
        let row = |top: f64| (top, top + HEIGHT * ZOOM_FLOOR + 30.);
        let scroll = |top, from| scroll_to(&room(), placement.height, row(top), from);
        assert_eq!(scroll(112., 0.), 0.);
        let end = placement.height - 850.;
        assert!((scroll(last, 0.) - end).abs() < 1e-9);
        assert_eq!(scroll(last, 5000.), end);
        assert_eq!(scroll(112., end), 0.);
        let middle = placement.places[45].rect.loc.y;
        assert_eq!(scroll(middle, middle - 400.), middle - 400.);
        assert_eq!(scroll(middle, end), end);
        // Nothing scrolls if everything fits.
        assert_eq!(scroll_to(&room(), 400., (112., 300.), 77.), 0.);
    }

    #[test]
    fn no_room_is_no_problem() {
        let nothing = Room {
            area: Rectangle::default(),
            ..room()
        };
        let placement = place(&[strip(&[HALF]), Strip::Empty, SPARE], HEIGHT, 3, &nothing);
        for place in &placement.places {
            assert!(place.rect.size.w > 0. && place.rect.size.h > 0.);
        }
        let tiny = Room {
            max_zoom: 0.,
            ..room()
        };
        assert!(place(&[SPARE], HEIGHT, 0, &tiny).zoom > 0.);
    }

    #[test]
    fn next_window_in_reading_order_and_up_and_down() {
        use OverviewDirection::*;
        let rect = |x: f64, y: f64, w: f64, h: f64| {
            Rectangle::new(Point::from((x, y)), Size::from((w, h))) //
        };
        // The second workspace and the first one of the second row of the design.
        let windows = [
            rect(723., 158., 142., 157.),
            rect(723., 319., 142., 156.),
            rect(869., 158., 288., 317.),
            rect(1160., 158., 190., 317.),
            rect(96., 549., 384., 317.),
            rect(723., 549., 288., 317.),
        ];
        let next = |at, direction| next_window(&windows, Some(at), direction).unwrap();
        assert_eq!(next(0, Right), 1);
        assert_eq!(next(5, Right), 0);
        assert_eq!(next(0, Left), 5);
        // Within a column first.
        assert_eq!(next(0, Down), 1);
        assert_eq!(next(1, Up), 0);
        assert_eq!(next(1, Down), 5);
        // The middle of this one is lower than its own.
        assert_eq!(next(2, Down), 1);
        assert_eq!(next(3, Down), 1);
        assert_eq!(next(4, Up), 1);
        // There is nothing there.
        assert_eq!(next(5, Down), 5);
        assert_eq!(next(0, Up), 0);

        assert_eq!(next_window(&windows, None, Left), Some(0));
        assert_eq!(next_window(&[], None, Left), None);
        assert_eq!(next_window(&windows, Some(9), Down), Some(0));
    }
}
