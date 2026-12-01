use super::*;
use serde_json::json;
use unicode_width::UnicodeWidthStr;

fn opts(style: TableStyle) -> TableOpts {
    TableOpts {
        style,
        ..TableOpts::default()
    }
}

#[test]
fn table_markdown_objects() {
    let rows = vec![
        json!({"name": "ada", "n": 1}),
        json!({"name": "bob", "n": 22}),
    ];
    let options = TableOpts {
        columns: Some(vec!["name".into(), "n".into()]),
        ..TableOpts::default()
    };
    assert_eq!(
        table(&rows, &options).unwrap(),
        "| name | n   |\n| ---- | --- |\n| ada  | 1   |\n| bob  | 22  |"
    );
}

#[test]
fn table_box_style() {
    let rows = vec![json!({"a": "x"}), json!({"a": "yy"})];
    assert_eq!(
        table(&rows, &opts(TableStyle::Box)).unwrap(),
        "┌────┐\n│ a  │\n├────┤\n│ x  │\n│ yy │\n└────┘"
    );
}

#[test]
fn table_compact_style() {
    let rows = vec![json!({"a": "x", "b": "1"}), json!({"a": "yy", "b": "2"})];
    assert_eq!(
        table(&rows, &opts(TableStyle::Compact)).unwrap(),
        "a   b\n--  -\nx   1\nyy  2"
    );
}

#[test]
fn table_cjk_and_emoji_align_by_display_width() {
    let rows = vec![
        json!({"k": "日本語"}),
        json!({"k": "ab"}),
        json!({"k": "😀"}),
    ];
    let out = table(&rows, &opts(TableStyle::Box)).unwrap();
    let widths: Vec<usize> = out.lines().map(UnicodeWidthStr::width).collect();
    assert!(widths.iter().all(|w| *w == widths[0]), "{out}");
    assert_eq!(widths[0], 10);
}

#[test]
fn table_empty_rows_is_error() {
    assert_eq!(
        table(&[], &TableOpts::default()),
        Err(PresentError::EmptyData)
    );
}

#[test]
fn table_ragged_array_rows_report_row_index() {
    let rows = vec![json!([1, 2]), json!([3, 4]), json!([5])];
    assert_eq!(
        table(&rows, &TableOpts::default()),
        Err(PresentError::RaggedRows { row: 2 })
    );
}

#[test]
fn table_missing_object_keys_are_blank_and_columns_union_in_order() {
    let rows = vec![json!({"a": 1}), json!({"a": 2, "b": true})];
    let out = table(&rows, &opts(TableStyle::Compact)).unwrap();
    assert_eq!(out, "a  b\n-  ----\n1\n2  true");
}

#[test]
fn table_columns_option_selects_and_orders() {
    let rows = vec![json!({"a": 1, "b": 2})];
    let options = TableOpts {
        columns: Some(vec!["b".into()]),
        ..TableOpts::default()
    };
    assert_eq!(table(&rows, &options).unwrap(), "| b   |\n| --- |\n| 2   |");
}

#[test]
fn table_escapes_pipes_and_newlines_in_markdown() {
    let rows = vec![json!({"a": "x|y\nz"})];
    let out = table(&rows, &TableOpts::default()).unwrap();
    assert!(out.ends_with("| x\\|y z |"), "{out}");
}

#[test]
fn table_over_max_rows_is_too_large() {
    let rows = vec![json!({"a": 1}), json!({"a": 2})];
    let options = TableOpts {
        max_rows: Some(1),
        ..TableOpts::default()
    };
    assert_eq!(
        table(&rows, &options),
        Err(PresentError::TooLarge { limit: 1 })
    );
}

#[test]
fn sparkline_scales_to_blocks() {
    let chart = AsciiChart::Sparkline(vec![0.0, 3.5, 7.0]);
    assert_eq!(ascii_chart(&chart, 40, 10).unwrap(), "▁▅█");
}

#[test]
fn sparkline_constant_series_is_flat_middle() {
    let chart = AsciiChart::Sparkline(vec![2.0, 2.0]);
    assert_eq!(ascii_chart(&chart, 40, 10).unwrap(), "▄▄");
}

#[test]
fn bar_chart_scales_and_aligns_labels() {
    let chart = AsciiChart::Bar {
        labels: vec!["日本".into(), "b".into()],
        values: vec![10.0, 5.0],
    };
    let out = ascii_chart(&chart, 19, 10).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("日本 │"), "{out}");
    assert!(lines[1].starts_with("b    │"), "{out}");
    let blocks = |line: &str| line.matches('█').count();
    assert_eq!(blocks(lines[0]), 2 * blocks(lines[1]));
    assert!(lines[0].ends_with(" 10") && lines[1].ends_with(" 5"));
}

#[test]
fn line_chart_has_height_rows_and_axis_labels() {
    let chart = AsciiChart::Line {
        values: vec![0.0, 1.0, 2.0, 3.0],
    };
    let out = ascii_chart(&chart, 4, 4).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 4);
    assert!(lines[0].starts_with("3 │"), "{out}");
    assert!(lines[3].starts_with("0 │"), "{out}");
    assert_eq!(out.matches('*').count(), 4);
    assert!(lines[0].ends_with('*') && lines[3].contains("│*"));
}

#[test]
fn histogram_bins_counts() {
    let chart = AsciiChart::Histogram {
        values: vec![0.0, 1.0, 1.0, 9.0, 10.0],
        bins: 2,
    };
    let out = ascii_chart(&chart, 30, 10).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("[0, 5)  │"), "{out}");
    assert!(lines[1].starts_with("[5, 10] │"), "{out}");
    assert!(lines[0].ends_with(" 3") && lines[1].ends_with(" 2"));
}

#[test]
fn charts_reject_empty_data() {
    for chart in [
        AsciiChart::Sparkline(vec![]),
        AsciiChart::Line { values: vec![] },
        AsciiChart::Histogram {
            values: vec![],
            bins: 3,
        },
        AsciiChart::Bar {
            labels: vec![],
            values: vec![],
        },
    ] {
        assert_eq!(ascii_chart(&chart, 10, 5), Err(PresentError::EmptyData));
    }
}

#[test]
fn charts_reject_oversized_dimensions() {
    let chart = AsciiChart::Sparkline(vec![1.0]);
    assert_eq!(
        ascii_chart(&chart, MAX_DIMENSION + 1, 5),
        Err(PresentError::TooLarge {
            limit: MAX_DIMENSION
        })
    );
}

#[test]
fn series_accepts_numbers_pairs_and_maps() {
    let numbers = series(&json!([1, 2.5])).unwrap();
    assert_eq!(numbers.values, vec![1.0, 2.5]);
    assert_eq!(numbers.labels, vec!["0", "1"]);
    let pairs = series(&json!([{"label": "a", "value": 3}])).unwrap();
    assert_eq!(
        (pairs.labels, pairs.values),
        (vec!["a".to_string()], vec![3.0])
    );
    let map = series(&json!({"x": 1, "y": 2})).unwrap();
    assert_eq!(map.labels, vec!["x", "y"]);
}

#[test]
fn series_non_numeric_names_the_field() {
    assert_eq!(
        series(&json!([1, "two"])),
        Err(PresentError::NonNumeric {
            field: "[1]".into()
        })
    );
    assert_eq!(
        series(&json!({"x": null})),
        Err(PresentError::NonNumeric { field: "x".into() })
    );
    assert_eq!(
        series(&json!([{"label": "a", "value": "q"}])),
        Err(PresentError::NonNumeric {
            field: "[0].value".into()
        })
    );
}

#[test]
fn series_empty_is_error() {
    assert_eq!(series(&json!([])), Err(PresentError::EmptyData));
    assert_eq!(series(&json!({})), Err(PresentError::EmptyData));
}

#[test]
fn tree_renders_nested_values() {
    let value = json!({"a": 1, "b": {"c": "x", "d": [1, 2]}});
    assert_eq!(
        tree(&value, &TreeOpts::default()),
        "├── a: 1\n└── b\n    ├── c: \"x\"\n    └── d\n        ├── [0]: 1\n        └── [1]: 2"
    );
}

#[test]
fn tree_scalars_and_empty_containers() {
    assert_eq!(tree(&json!(5), &TreeOpts::default()), "5");
    assert_eq!(tree(&json!({}), &TreeOpts::default()), "{}");
    assert_eq!(tree(&json!([]), &TreeOpts::default()), "[]");
}

#[test]
fn tree_max_depth_elides() {
    let value = json!({"a": {"b": {"c": 1}}});
    let options = TreeOpts { max_depth: Some(1) };
    assert_eq!(tree(&value, &options), "└── a\n    └── …");
}

#[test]
fn diff_identical_is_empty() {
    assert_eq!(diff("a\nb\n", "a\nb\n", 3), "");
}

#[test]
fn diff_marks_changes_with_context() {
    let before = "1\n2\n3\n4\n5\n6\n7\n8\n9";
    let after = "1\n2\n3\n4\nX\n6\n7\n8\n9";
    assert_eq!(diff(before, after, 1), "@@ -4,3 +4,3 @@\n 4\n-5\n+X\n 6");
}

#[test]
fn diff_splits_distant_changes_into_hunks() {
    let before = "a\nb\nc\nd\ne\nf\ng\nh";
    let after = "A\nb\nc\nd\ne\nf\ng\nH";
    let out = diff(before, after, 1);
    assert_eq!(out.matches("@@ -").count(), 2, "{out}");
    assert!(out.starts_with("@@ -1,2 +1,2 @@\n-a\n+A\n b"), "{out}");
}

#[test]
fn diff_from_empty_adds_everything() {
    assert_eq!(diff("", "x\ny", 3), "@@ -0,0 +1,2 @@\n+x\n+y");
}

#[test]
fn timeline_draws_ranges_and_points() {
    let items = vec![
        TimelineItem {
            label: "build".into(),
            start: 0.0,
            end: Some(5.0),
        },
        TimelineItem {
            label: "ship".into(),
            start: 10.0,
            end: None,
        },
    ];
    assert_eq!(timeline(&items, 11), "build │██████\nship  │          ●");
}

#[test]
fn timeline_empty_is_empty_string() {
    assert_eq!(timeline(&[], 10), "");
}

#[test]
fn timeline_aligns_cjk_labels() {
    let items = vec![
        TimelineItem {
            label: "日本".into(),
            start: 0.0,
            end: Some(1.0),
        },
        TimelineItem {
            label: "a".into(),
            start: 0.0,
            end: Some(1.0),
        },
    ];
    let out = timeline(&items, 4);
    let columns: Vec<usize> = out
        .lines()
        .map(|line| UnicodeWidthStr::width(line.split('│').next().unwrap()))
        .collect();
    assert_eq!(columns, vec![5, 5]);
}

#[test]
fn call_dispatches_table_and_reports_errors() {
    let out = call("table", &[json!([{"a": 1}]), json!({"style": "compact"})]).unwrap();
    assert_eq!(out, "a\n-\n1");
    assert_eq!(call("table", &[json!([])]), Err(PresentError::EmptyData));
    assert!(matches!(
        call("table", &[json!([{"a": 1}]), json!({"style": "fancy"})]),
        Err(PresentError::InvalidArgument { .. })
    ));
    assert!(matches!(
        call("nope", &[]),
        Err(PresentError::InvalidArgument { .. })
    ));
}

#[test]
fn call_dispatches_charts_with_options() {
    assert_eq!(call("sparkline", &[json!([0, 7])]).unwrap(), "▁█");
    assert!(
        call("histogram", &[json!([1, 2, 3]), json!({"bins": 3})])
            .unwrap()
            .lines()
            .count()
            == 3
    );
}

#[test]
fn bar_chart_draws_a_glyph_for_small_nonzero_values_next_to_a_large_one() {
    let chart = AsciiChart::Bar {
        labels: vec!["a".into(), "b".into(), "c".into(), "d".into()],
        values: vec![244.0, 2.0, 1.0, 0.0],
    };
    let out = ascii_chart(&chart, 40, 10).unwrap();
    let blocks: Vec<usize> = out.lines().map(|l| l.matches('█').count()).collect();
    assert!(blocks[1] >= 1 && blocks[2] >= 1, "{out}");
    assert_eq!(blocks[3], 0, "{out}");
}
