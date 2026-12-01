//! The reports with any text in what the code under audit shapes (targets, test names, paths): never fails, and the
//! data can never end the page's script element (report.html has exactly its own two)
#![no_main]
use libfuzzer_sys::fuzz_target;
use pawtrail::lang::Lang;
use pawtrail::snapshot::Entry;
use pawtrail::verify::{Capture, Finding, SeenEntry, Summary};

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data).into_owned();
    let parts: Vec<String> = text.split('\u{0}').map(String::from).collect();
    let part = |i: usize| parts.get(i).cloned().unwrap_or_default();
    let entry = Entry { site: part(2), kind: part(0), via: Some(part(9)), target: part(3), reason: Some(part(6)) };
    let mut findings = vec![Finding {
        rule: "new",
        fail: true,
        number: Some(1),
        at: Some(part(9)),
        signature: Some(part(8)),
        entry: Some(entry.clone()),
        kind: Some(part(0)),
        op: Some(part(1)),
        site: Some(part(2)),
        targets: vec![part(3)],
        tests: vec![part(4)],
        process: Some(part(5)),
        detail: Some(part(6)),
        count: 1,
        ..Default::default()
    }];
    findings.push(Finding { rule: "not-seen", fail: false, number: Some(2), entry: Some(entry.clone()), ..findings[0].clone() });
    findings.push(Finding { rule: "sandbox-denied", entry: None, number: None, ..findings[0].clone() });
    let entries = vec![SeenEntry { entry, count: 1 }];
    let captures = vec![Capture {
        source: "js",
        basis: part(7),
        kind: part(0),
        ops: vec![part(1)],
        targets: vec![part(3)],
        tests: vec![part(4)],
        count: 1,
        ..Default::default()
    }];
    let summary = Summary {
        hook_events: 1,
        strace_events: 1,
        processes: 1,
        hooked_processes: 1,
        sinks: 1,
        entries: 1,
        entries_seen: 1,
        lines: None,
        functions: None,
        branches: None,
        cut_stacks: 0,
    };
    let lint = pawtrail::lint::LintResult::default();
    for lang in [Lang::En, Lang::Ja] {
        let _ = pawtrail::report::markdown(&findings, &summary, &captures, &entries, None, None, Some(&lint), "/r", lang);
        let c = pawtrail::report::comment_markdown(&part(8), "/r", &summary, &findings, &captures, None, None, lang);
        assert!(c.encode_utf16().count() <= 60_100);
        let page =
            pawtrail::report::render_html(&pawtrail::report::html_data("/r", &summary, &findings, &captures, &entries, None, None, &lint, "1970-01-01T00:00:00.000Z", lang));
        assert_eq!(page.to_lowercase().matches("</script").count(), 2, "the data ended a script element");
        assert_eq!(page.to_lowercase().matches("<script").count(), 2);
    }
});
