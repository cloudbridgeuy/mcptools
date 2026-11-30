use super::{
    arrow_between_points, dashed_if, decode_html_entities, label, path, round, text_height,
    text_width, Board, Bounds, Color, Dash, Frame, Layout, Op, Point, SequenceGeometry,
};

const TITLE_PADDING: f64 = 12.0;
const TITLE_INSET_X: i64 = 6;
const TITLE_INSET_Y: i64 = 2;
const LIFELINE_CLEARANCE: i64 = 3;
const BAR_CLEARANCE: i64 = 2;
const TITLE_GAP: i64 = 4;
const LABEL_GAP: f64 = 8.0;
const SELF_LABEL_GAP: i64 = 6;
const MIN_HEAD_WIDTH: f64 = 130.0;

struct Title {
    frame: usize,
    text: String,
    at: Board,
    width: i64,
    height: i64,
    fits: bool,
}

struct Bar {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

fn bars(sequence: &SequenceGeometry, layout: &Layout) -> Vec<Bar> {
    sequence
        .activations
        .iter()
        .map(|bounds| {
            let at = layout.at(Point {
                x: bounds.x,
                y: bounds.y,
            });
            Bar {
                x: at.x,
                y: at.y,
                w: layout.size(bounds.w),
                h: layout.size(bounds.h),
            }
        })
        .collect()
}

fn place_title(
    frame: &Frame,
    index: usize,
    lifelines: &[i64],
    bars: &[Bar],
    layout: &Layout,
) -> Title {
    let corner = layout.at(Point {
        x: frame.bounds.x,
        y: frame.bounds.y,
    });
    let right = layout
        .at(Point {
            x: frame.bounds.x + frame.bounds.w,
            y: frame.bounds.y,
        })
        .x;
    let text = decode_html_entities(&frame.title);
    let width = round(text_width(&text) + TITLE_PADDING);
    let height = text_height(&text);
    let (mut x, y) = (corner.x + TITLE_INSET_X, corner.y + TITLE_INSET_Y);
    let blockers: Vec<(i64, i64)> = lifelines
        .iter()
        .map(|line| (line - LIFELINE_CLEARANCE, line + LIFELINE_CLEARANCE))
        .chain(
            bars.iter()
                .filter(|bar| bar.y < y + height && bar.y + bar.h > y)
                .map(|bar| (bar.x - BAR_CLEARANCE, bar.x + bar.w + BAR_CLEARANCE)),
        )
        .collect();
    while let Some((_, high)) = blockers
        .iter()
        .find(|(low, high)| *low < x + width && *high > x)
    {
        x = high + TITLE_GAP;
    }
    let fits = x + width <= right - TITLE_GAP;
    if !fits {
        x = corner.x + TITLE_INSET_X;
    }
    Title {
        frame: index,
        text,
        at: Board { x, y },
        width,
        height,
        fits,
    }
}

fn lifeline_segments(top: i64, bottom: i64, mut gaps: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    gaps.sort_unstable();
    let mut segments = Vec::new();
    let mut cursor = top;
    for (start, end) in gaps {
        if start > cursor {
            segments.push((cursor, start));
        }
        cursor = cursor.max(end);
    }
    if bottom > cursor {
        segments.push((cursor, bottom));
    }
    segments
}

pub(super) fn map(sequence: &SequenceGeometry, layout: &Layout) -> (Vec<Op>, Vec<String>) {
    let mut ops = Vec::new();
    let lifelines: Vec<i64> = sequence
        .participants
        .iter()
        .filter_map(|participant| participant.lifeline.first())
        .map(|point| layout.at(*point).x)
        .collect();
    let bars = bars(sequence, layout);
    let titles: Vec<Title> = sequence
        .frames
        .iter()
        .enumerate()
        .map(|(index, frame)| place_title(frame, index, &lifelines, &bars, layout))
        .collect();
    for title in &titles {
        let frame = &sequence.frames[title.frame];
        ops.push(layout.shape(
            layout.id("f", &frame.id),
            super::Geo::Rectangle,
            frame.bounds,
            None,
            Some(Color::Grey),
            Some(Dash::Dashed),
        ));
        ops.push(label(layout.id("ft", &frame.id), &title.text, title.at));
        for (index, section) in frame.sections.iter().enumerate() {
            let left = layout.at(Point {
                x: frame.bounds.x,
                y: section.y,
            });
            let right = layout.at(Point {
                x: frame.bounds.x + frame.bounds.w,
                y: section.y,
            });
            let key = format!("{}-{index}", frame.id);
            ops.push(path(
                layout.id("fs", &key),
                vec![left, right],
                Some(Dash::Dashed),
                Some(Color::Grey),
            ));
            if !section.title.is_empty() {
                let text = decode_html_entities(&section.title);
                ops.push(label(
                    layout.id("fst", &key),
                    &text,
                    Board {
                        x: left.x + TITLE_INSET_X,
                        y: left.y + TITLE_INSET_Y,
                    },
                ));
            }
        }
    }
    for participant in &sequence.participants {
        let [top, bottom] = match participant.lifeline.as_slice() {
            [top, bottom] => [layout.at(*top), layout.at(*bottom)],
            _ => continue,
        };
        let mut gaps: Vec<(i64, i64)> = bars
            .iter()
            .filter(|bar| bar.x <= top.x && top.x <= bar.x + bar.w)
            .map(|bar| (bar.y, bar.y + bar.h))
            .collect();
        gaps.extend(
            titles
                .iter()
                .filter(|title| !title.fits)
                .filter(|title| {
                    title.at.x - TITLE_GAP <= top.x && top.x <= title.at.x + title.width + TITLE_GAP
                })
                .map(|title| (title.at.y, title.at.y + title.height)),
        );
        for (index, (start, end)) in lifeline_segments(top.y, bottom.y, gaps)
            .into_iter()
            .enumerate()
        {
            ops.push(path(
                layout.id("l", &format!("{}-{index}", participant.id)),
                vec![Board { x: top.x, y: start }, Board { x: top.x, y: end }],
                Some(Dash::Dashed),
                None,
            ));
        }
    }
    for (index, bounds) in sequence.activations.iter().enumerate() {
        ops.push(layout.shape(
            layout.id("a", &index.to_string()),
            super::Geo::Rectangle,
            *bounds,
            None,
            Some(Color::Orange),
            None,
        ));
    }
    for participant in &sequence.participants {
        let text = decode_html_entities(&participant.label);
        let color = if participant.actor == "actor" {
            Color::Violet
        } else {
            Color::Blue
        };
        for (index, head) in participant.heads.iter().enumerate() {
            let width = head.w.max(MIN_HEAD_WIDTH);
            let widened = Bounds {
                x: head.x + head.w / 2.0 - width / 2.0,
                w: width,
                ..*head
            };
            ops.push(layout.shape(
                layout.id("p", &format!("{}-{index}", participant.id)),
                super::Geo::Rectangle,
                widened,
                Some(text.clone()),
                Some(color),
                None,
            ));
        }
    }
    for note in &sequence.notes {
        ops.push(layout.shape(
            layout.id("note", &note.id),
            super::Geo::Rectangle,
            note.bounds,
            Some(decode_html_entities(&note.text)),
            Some(Color::Yellow),
            None,
        ));
    }
    let mut labels = Vec::new();
    for message in &sequence.messages {
        let (Some(start), Some(end)) = (message.points.first(), message.points.last()) else {
            continue;
        };
        let text = decode_html_entities(&message.label);
        let (first, last) = (layout.at(*start), layout.at(*end));
        let dash = dashed_if(message.dashed);
        if message.from == message.to {
            let right = message
                .points
                .iter()
                .map(|point| layout.at(*point).x)
                .max()
                .unwrap_or(first.x);
            ops.push(path(
                layout.id("m", &message.id),
                vec![
                    first,
                    Board {
                        x: right,
                        y: first.y,
                    },
                    Board {
                        x: right,
                        y: last.y,
                    },
                ],
                dash,
                None,
            ));
            ops.push(arrow_between_points(
                layout.id("ma", &message.id),
                Board {
                    x: right,
                    y: last.y,
                },
                Board {
                    x: first.x,
                    y: last.y,
                },
                dash,
            ));
            if !text.is_empty() {
                labels.push(label(
                    layout.id("mt", &message.id),
                    &text,
                    Board {
                        x: right + SELF_LABEL_GAP,
                        y: round((first.y + last.y) as f64 / 2.0 - text_height(&text) as f64 / 2.0),
                    },
                ));
            }
        } else {
            ops.push(arrow_between_points(
                layout.id("m", &message.id),
                first,
                last,
                dash,
            ));
            if !text.is_empty() {
                let middle = (first.x + last.x) as f64 / 2.0;
                labels.push(label(
                    layout.id("mt", &message.id),
                    &text,
                    Board {
                        x: round(middle - text_width(&text) / 2.0),
                        y: round(first.y as f64 - LABEL_GAP - text_height(&text) as f64),
                    },
                ));
            }
        }
    }
    ops.extend(labels);
    (ops, Vec::new())
}
