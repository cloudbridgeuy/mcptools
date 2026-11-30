use super::Point;

const ROUTE_TOLERANCE: f64 = 1.5;
const MIN_ROUTE_STEP: f64 = 1.0;

fn distance(a: Point, b: Point) -> f64 {
    (b.x - a.x).hypot(b.y - a.y)
}

pub(super) fn clean_route(points: &[Point]) -> Vec<Point> {
    let kept: Vec<Point> = points
        .iter()
        .enumerate()
        .filter(|(index, point)| {
            *index == 0 || distance(**point, points[index - 1]) > MIN_ROUTE_STEP
        })
        .map(|(_, point)| *point)
        .collect();
    simplify(&kept)
}

fn simplify(points: &[Point]) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let (first, last) = (points[0], points[points.len() - 1]);
    let (dx, dy) = (last.x - first.x, last.y - first.y);
    let length = dx.hypot(dy);
    let mut worst = (-1.0_f64, 0);
    for (index, point) in points.iter().enumerate().take(points.len() - 1).skip(1) {
        let offset = if length == 0.0 {
            distance(*point, first)
        } else {
            (dy * (point.x - first.x) - dx * (point.y - first.y)).abs() / length
        };
        if offset > worst.0 {
            worst = (offset, index);
        }
    }
    if worst.0 <= ROUTE_TOLERANCE {
        return vec![first, last];
    }
    let mut head = simplify(&points[..=worst.1]);
    head.pop();
    head.extend(simplify(&points[worst.1..]));
    head
}
