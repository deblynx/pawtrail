//! pawtrail.snap, which a pull request can change: any text is either a snapshot or an error naming the line; a snapshot
//! written back reads back the same; and a target made into an entry's pattern matches the target it was made from
#![no_main]
use libfuzzer_sys::fuzz_target;
use pawtrail::snapshot::{generalize, Snapshot};

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    match Snapshot::parse(&text) {
        Ok(s) => {
            let written = s.to_text();
            let back = Snapshot::parse(&written).expect("a written snapshot reads back");
            assert_eq!(back.to_text(), written);
        }
        Err(e) => assert!(e.to_string().starts_with("pawtrail.snap:"), "{e}"),
    }
    // The first line as a target: its pattern matches it (a pattern with a variable, which none is here, is an error)
    let target = text.lines().next().unwrap_or("");
    for kind in ["fs.write", "net", "exec"] {
        let t = if kind == "fs.write" { format!("/{}", target.trim_start_matches('/')) } else { target.to_string() };
        let p = generalize(kind, &t, &[], &vec![]);
        if let Ok(m) = pawtrail::patterns::matches(kind, &p, &t, &Default::default()) {
            assert!(m, "{kind} {p:?} does not match {t:?}");
        }
    }
});
