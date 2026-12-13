//! V8 stack traces, which the code under audit shapes (file names, function names): never fails
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    for f in pawtrail::stack::parse_stack(&text) {
        let _ = pawtrail::stack::package_of(&f.file);
        let _ = pawtrail::stack::is_internal(&f.file);
    }
    let _ = pawtrail::util::file_url_to_path(&text);
    let _ = pawtrail::symbolize::origin(&text);
});
