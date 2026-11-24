mod common;

use serde_json::{json, Value};

async fn run(code: &str) -> Value {
    let mut mcp = common::spawn_server(&[]).expect("spawn mcptools");
    let executed = mcp.tools_call("execute", json!({"code": code})).await;
    let out = executed["structuredContent"].clone();
    assert_eq!(out["error"], json!(null), "{out}");
    out["result"].clone()
}

const MOMENT: &str = "const d = new Date(Date.UTC(2024, 2, 5, 14, 7, 9));";

async fn dated(expression: &str) -> Value {
    run(&format!("{MOMENT} return {expression};")).await
}

#[tokio::test(flavor = "multi_thread")]
async fn number_currency_percent_and_grouping() {
    let out = run(
        "const f = (o, n) => new Intl.NumberFormat('en-US', o).format(n);
         return [
           f({style:'currency',currency:'USD'}, 1234.5),
           f({style:'currency',currency:'EUR'}, 1234.5),
           f({style:'currency',currency:'JPY'}, 1234.5),
           f({style:'currency',currency:'USD'}, -5),
           f({style:'percent'}, 0.256),
           f({style:'percent', maximumFractionDigits:1}, 0.256),
           f({}, 1234567.891),
           f({useGrouping:false}, 1234.5),
           f({minimumFractionDigits:2}, 3),
           (1234567.891).toLocaleString(),
           (1234.5).toLocaleString('en', {style:'currency',currency:'USD'}),
         ];",
    )
    .await;
    assert_eq!(
        out,
        json!([
            "$1,234.50",
            "€1,234.50",
            "¥1,235",
            "-$5.00",
            "26%",
            "25.6%",
            "1,234,567.891",
            "1234.5",
            "3.00",
            "1,234,567.891",
            "$1,234.50"
        ])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn date_and_time_styles() {
    let out = dated(
        "['full','long','medium','short'].map(s => new Intl.DateTimeFormat('en-US', {dateStyle: s}).format(d))
           .concat(['short','medium','long','full'].map(s => new Intl.DateTimeFormat('en-US', {timeStyle: s}).format(d)))",
    )
    .await;
    assert_eq!(
        out,
        json!([
            "Tuesday, March 5, 2024",
            "March 5, 2024",
            "Mar 5, 2024",
            "3/5/24",
            "2:07\u{202f}PM",
            "2:07:09\u{202f}PM",
            "2:07:09\u{202f}PM UTC",
            "2:07:09\u{202f}PM Coordinated Universal Time"
        ])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn combined_date_time_and_to_locale_methods() {
    let out = dated(
        "[
           new Intl.DateTimeFormat('en-US', {dateStyle:'long', timeStyle:'short'}).format(d),
           new Intl.DateTimeFormat('en-US', {dateStyle:'medium', timeStyle:'short'}).format(d),
           d.toLocaleString(),
           d.toLocaleDateString(),
           d.toLocaleTimeString(),
           d.toLocaleString('en-US', {timeZone:'UTC'}),
         ]",
    )
    .await;
    assert_eq!(
        out,
        json!([
            "March 5, 2024 at 2:07\u{202f}PM",
            "Mar 5, 2024, 2:07\u{202f}PM",
            "3/5/2024, 2:07:09\u{202f}PM",
            "3/5/2024",
            "2:07:09\u{202f}PM",
            "3/5/2024, 2:07:09\u{202f}PM"
        ])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hour12_weekday_and_field_options() {
    let out = dated(
        "[
           new Intl.DateTimeFormat('en-US', {hour:'numeric', minute:'2-digit', hour12:true}).format(d),
           new Intl.DateTimeFormat('en-US', {hour:'2-digit', minute:'2-digit', hour12:false}).format(d),
           new Intl.DateTimeFormat('en-US', {hour:'numeric', hour12:true}).format(new Date(Date.UTC(2024,0,1,0,0,0))),
           new Intl.DateTimeFormat('en-US', {weekday:'long'}).format(d),
           new Intl.DateTimeFormat('en-US', {weekday:'short', month:'short', day:'numeric'}).format(d),
           new Intl.DateTimeFormat('en-US', {year:'numeric', month:'long'}).format(d),
           new Intl.DateTimeFormat('en-US', {year:'numeric', month:'long', day:'numeric'}).format(d),
           new Intl.DateTimeFormat('en-US', {year:'numeric', month:'2-digit', day:'2-digit'}).format(d),
         ]",
    )
    .await;
    assert_eq!(
        out,
        json!([
            "2:07\u{202f}PM",
            "14:07",
            "12\u{202f}AM",
            "Tuesday",
            "Tue, Mar 5",
            "March 2024",
            "March 5, 2024",
            "03/05/2024"
        ])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn format_to_parts() {
    let out = dated(
        "[
           new Intl.NumberFormat('en-US', {style:'currency',currency:'USD'}).formatToParts(-1234.5),
           new Intl.NumberFormat('en-US', {style:'percent'}).formatToParts(0.5),
           new Intl.DateTimeFormat('en-US', {dateStyle:'short'}).formatToParts(d),
           new Intl.DateTimeFormat('en-US', {hour:'numeric', minute:'2-digit', hour12:true}).formatToParts(d),
         ]",
    )
    .await;
    let part = |kind: &str, value: &str| json!({"type": kind, "value": value});
    assert_eq!(
        out[0],
        json!([
            part("minusSign", "-"),
            part("currency", "$"),
            part("integer", "1"),
            part("group", ","),
            part("integer", "234"),
            part("decimal", "."),
            part("fraction", "50")
        ])
    );
    assert_eq!(
        out[1],
        json!([part("integer", "50"), part("percentSign", "%")])
    );
    assert_eq!(
        out[2],
        json!([
            part("month", "3"),
            part("literal", "/"),
            part("day", "5"),
            part("literal", "/"),
            part("year", "24")
        ])
    );
    assert_eq!(
        out[3],
        json!([
            part("hour", "2"),
            part("literal", ":"),
            part("minute", "07"),
            part("literal", "\u{202f}"),
            part("dayPeriod", "PM")
        ])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn plural_rules_categories() {
    let out = run(
        "const c = new Intl.PluralRules('en');
         const o = new Intl.PluralRules('en-US', {type:'ordinal'});
         return [[0,1,2,1.5].map(n => c.select(n)), [1,2,3,4,11,12,13,21,22,23,101].map(n => o.select(n))];",
    )
    .await;
    assert_eq!(
        out,
        json!([
            ["other", "one", "other", "other"],
            ["one", "two", "few", "other", "other", "other", "other", "one", "two", "few", "one"]
        ])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unsupported_locale_and_time_zone_throw_range_error() {
    let out = run(
        "const name = (fn) => { try { fn(); return 'no error'; } catch (e) { return e.name; } };
         return [
           name(() => new Intl.NumberFormat('de-DE')),
           name(() => new Intl.DateTimeFormat('fr-FR')),
           name(() => new Intl.PluralRules('es')),
           name(() => new Intl.DateTimeFormat('en-US', {timeZone:'America/New_York'})),
           name(() => new Date(0).toLocaleString('en-US', {timeZone:'Asia/Tokyo'})),
           name(() => (1).toLocaleString('de-DE')),
           name(() => new Date(0).toLocaleDateString('fr-FR')),
         ];",
    )
    .await;
    assert_eq!(out, json!(vec!["RangeError"; 7]));
}

#[tokio::test(flavor = "multi_thread")]
async fn intl_loads_only_when_a_script_uses_it() {
    let untouched = run(
        "const lazy = () => typeof Object.getOwnPropertyDescriptor(globalThis, 'Intl').get === 'function';
         const before = lazy();
         const sum = [1, 2, 3].reduce((a, b) => a + b, 0) + JSON.stringify({a: 1}).length;
         return [before, lazy(), sum];",
    )
    .await;
    assert_eq!(untouched, json!([true, true, 13]));

    for usage in [
        "typeof Intl",
        "new Intl.NumberFormat('en-US').format(1)",
        "(1).toLocaleString()",
        "new Date(0).toLocaleDateString()",
    ] {
        let touched = run(&format!(
            "const lazy = () => typeof Object.getOwnPropertyDescriptor(globalThis, 'Intl').get === 'function';
             const before = lazy();
             {usage};
             return [before, lazy()];"
        ))
        .await;
        assert_eq!(touched, json!([true, false]), "{usage}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unsupported_date_time_format_options_throw_range_error() {
    let out = run(
        "const probe = (fn) => { try { fn(); return 'no error'; } catch (e) { return e.name + ': ' + e.message; } };
         const unsupported = [
           {era: 'short'},
           {month: 'narrow'},
           {weekday: 'narrow'},
           {fractionalSecondDigits: 3},
           {dayPeriod: 'long'},
           {calendar: 'buddhist'},
           {numberingSystem: 'arab'},
           {hourCycle: 'h24'},
           {year: 'numeric', day: 'numeric'},
           {weekday: 'long', year: 'numeric'},
           {hour: 'numeric', second: 'numeric'},
         ];
         const d = new Date(0);
         const withoutTime = [
           probe(() => new Intl.DateTimeFormat('en-US', {timeZoneName: 'short'})),
           probe(() => d.toLocaleDateString('en-US', {timeZoneName: 'short'})),
         ];
         return withoutTime.map((m) => [m]).concat(unsupported.map((o) => [
           probe(() => new Intl.DateTimeFormat('en-US', o)),
           probe(() => d.toLocaleString('en-US', o)),
           probe(() => d.toLocaleDateString('en-US', o)),
           probe(() => d.toLocaleTimeString('en-US', o)),
         ]));",
    )
    .await;
    for (index, row) in out.as_array().unwrap().iter().enumerate() {
        for message in row.as_array().unwrap() {
            let message = message.as_str().unwrap();
            assert!(
                message.starts_with("RangeError: Unsupported Intl.DateTimeFormat option"),
                "case {index}: {message}"
            );
        }
    }
}
