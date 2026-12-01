use super::*;
use serde_json::json;

fn frame(title: Option<&str>) -> Frame {
    Frame {
        title: title.map(String::from),
        width: 320,
        height: 200,
    }
}

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn bar() -> ChartSpec {
    ChartSpec::Bar {
        frame: frame(Some("Sales")),
        labels: names(&["a", "b", "c"]),
        values: vec![3.0, -1.0, 2.0],
    }
}

#[test]
fn golden_bar() {
    assert_eq!(
        chart_svg(&bar(), Theme::Light).unwrap(),
        include_str!("golden/bar.svg").trim_end()
    );
}

#[test]
fn golden_bar_dark() {
    assert_eq!(
        chart_svg(&bar(), Theme::Dark).unwrap(),
        include_str!("golden/bar_dark.svg").trim_end()
    );
}

#[test]
fn golden_line() {
    let spec = ChartSpec::Line {
        frame: frame(None),
        labels: names(&["mon", "tue", "wed", "thu"]),
        values: vec![1.0, 4.0, 2.0, 8.0],
    };
    assert_eq!(
        chart_svg(&spec, Theme::Light).unwrap(),
        include_str!("golden/line.svg").trim_end()
    );
}

#[test]
fn golden_pie() {
    let spec = ChartSpec::Pie {
        frame: frame(Some("Share")),
        labels: names(&["x", "y", "z"]),
        values: vec![50.0, 30.0, 20.0],
    };
    assert_eq!(
        chart_svg(&spec, Theme::Light).unwrap(),
        include_str!("golden/pie.svg").trim_end()
    );
}

#[test]
fn golden_scatter() {
    let spec = ChartSpec::Scatter {
        frame: frame(None),
        points: vec![(0.0, 0.0), (1.0, 2.0), (3.0, 1.5)],
    };
    assert_eq!(
        chart_svg(&spec, Theme::Light).unwrap(),
        include_str!("golden/scatter.svg").trim_end()
    );
}

#[test]
fn svg_escapes_markup_in_labels_and_title() {
    let spec = ChartSpec::Bar {
        frame: frame(Some("<b>&")),
        labels: names(&["\"q\"", "x<y"]),
        values: vec![1.0, 2.0],
    };
    let svg = chart_svg(&spec, Theme::Light).unwrap();
    assert!(svg.contains("&lt;b&gt;&amp;"), "{svg}");
    assert!(
        svg.contains("x&lt;y") && svg.contains("&quot;q&quot;"),
        "{svg}"
    );
    assert!(!svg.contains("<b>"), "{svg}");
}

#[test]
fn pie_rejects_negative_and_all_zero_values() {
    for values in [vec![1.0, -1.0], vec![0.0, 0.0]] {
        let spec = ChartSpec::Pie {
            frame: frame(None),
            labels: names(&["a", "b"]),
            values,
        };
        assert!(chart_svg(&spec, Theme::Light).is_err());
    }
}

#[test]
fn parse_chart_reads_type_data_title_size_and_theme() {
    let (spec, theme) = parse_chart(&json!({
        "type": "bar", "data": {"a": 1, "b": 2}, "title": "T",
        "width": 300, "height": 150, "theme": "dark"
    }))
    .unwrap();
    assert_eq!(theme, Theme::Dark);
    assert_eq!(
        spec,
        ChartSpec::Bar {
            frame: Frame {
                title: Some("T".into()),
                width: 300,
                height: 150
            },
            labels: names(&["a", "b"]),
            values: vec![1.0, 2.0],
        }
    );
}

#[test]
fn parse_chart_reads_scatter_pairs_and_objects() {
    let (spec, _) =
        parse_chart(&json!({"type": "scatter", "data": [[1, 2], {"x": 3, "y": 4}]})).unwrap();
    match spec {
        ChartSpec::Scatter { points, frame } => {
            assert_eq!(points, vec![(1.0, 2.0), (3.0, 4.0)]);
            assert_eq!((frame.width, frame.height), (640, 400));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn parse_chart_rejects_bad_specs() {
    for spec in [
        json!({"data": [1]}),
        json!({"type": "donut", "data": [1]}),
        json!({"type": "bar"}),
        json!({"type": "bar", "data": []}),
        json!({"type": "bar", "data": [1], "width": 10}),
        json!({"type": "bar", "data": [1], "width": 99999}),
        json!({"type": "bar", "data": [1], "theme": "neon"}),
        json!({"type": "scatter", "data": [[1]]}),
        json!("bar"),
    ] {
        assert!(parse_chart(&spec).is_err(), "accepted {spec}");
    }
}

#[test]
fn chart_svg_is_deterministic() {
    assert_eq!(
        chart_svg(&bar(), Theme::Light).unwrap(),
        chart_svg(&bar(), Theme::Light).unwrap()
    );
}

#[test]
fn image_file_name_is_stable_and_typed() {
    let png = image_file_name(b"abc", ImageFormat::Png);
    assert_eq!(png, image_file_name(b"abc", ImageFormat::Png));
    assert_ne!(png, image_file_name(b"xyz", ImageFormat::Png));
    assert!(
        png.starts_with("present-") && png.ends_with(".png"),
        "{png}"
    );
    assert!(image_file_name(b"abc", ImageFormat::Svg).ends_with(".svg"));
}

#[test]
fn image_markdown_wraps_path_and_escapes_alt() {
    assert_eq!(
        image_markdown("Sales", "/tmp/a.png"),
        "![Sales](/tmp/a.png)"
    );
    assert_eq!(image_markdown("a]b", "/tmp/a.png"), "![a\\]b](/tmp/a.png)");
    assert_eq!(
        image_markdown("x", "/tmp/my dir/a.png"),
        "![x](</tmp/my dir/a.png>)"
    );
}

#[test]
fn expired_images_only_touches_present_files() {
    let day = 86_400_000;
    let files = vec![
        ("present-old.png".to_string(), 0),
        ("present-new.png".to_string(), 10 * day),
        ("present-newer.svg".to_string(), 10 * day + 1),
        ("notes.txt".to_string(), 0),
    ];
    assert_eq!(
        expired_images(&files, 10 * day, 7 * day, 500),
        vec!["present-old.png".to_string()]
    );
    assert_eq!(
        expired_images(&files, 10 * day, 7 * day, 1),
        vec!["present-new.png".to_string(), "present-old.png".to_string()]
    );
}

#[test]
fn mermaid_page_embeds_script_and_escapes_source() {
    let page = mermaid_page("/*lib*/", "graph TD; A-->B; </script><b>");
    assert!(page.contains("/*lib*/"));
    assert!(page.contains("mermaid.render"));
    assert!(!page.contains("</script><b>"), "{page}");
    assert!(page.contains("graph TD; A--\\u003eB"), "{page}");
}
