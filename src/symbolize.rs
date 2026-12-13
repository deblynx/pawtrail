//! Maps the stacks that strace -k records (a binary and a file offset per frame) to source lines, with the line tables of
//! the binary (DWARF, read with addr2line). Inlined functions come out as frames of their own, innermost first.
//!
//! The offsets are file offsets; the line tables use virtual addresses, so the offset is mapped through the binary's
//! loadable segments first. For the frames that called (all but the innermost) the address before the return address is
//! looked up, which is inside the call.

use crate::strace::StackEntry;
use object::{Object, ObjectSegment};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct SourceFrame {
    pub file: String,
    pub line: i64,
}

struct Binary {
    loader: addr2line::Loader,
    /// (file offset, size in the file, virtual address) of each loadable segment
    segments: Vec<(u64, u64, u64)>,
}

impl Binary {
    fn open(path: &str) -> Option<Binary> {
        let data = std::fs::read(path).ok()?;
        let file = object::File::parse(&*data).ok()?;
        let segments = file
            .segments()
            .filter_map(|s| {
                let (off, size) = s.file_range();
                (size > 0).then_some((off, size, s.address()))
            })
            .collect();
        Some(Binary { loader: addr2line::Loader::new(path).ok()?, segments })
    }

    fn address(&self, offset: u64) -> Option<u64> {
        self.segments.iter().find(|(off, size, _)| offset >= *off && offset < off + size).map(|(off, _, vaddr)| vaddr + (offset - off))
    }
}

/// Source frames for stack entries; binaries are read once
pub trait Symbolize {
    /// The source frames at one address of a stack: the function, and the ones inlined there, innermost first. `caller`:
    /// the address is a return address (the call is just before it)
    fn frames(&mut self, entry: &StackEntry, caller: bool) -> Vec<SourceFrame>;

    /// The source frames of each physical frame of a stack, innermost first: the first is where the stack was taken, the
    /// others are callers, looked up by their return addresses
    fn stack(&mut self, stack: &[StackEntry]) -> Vec<Vec<SourceFrame>> {
        stack.iter().enumerate().map(|(i, e)| self.frames(e, i > 0)).collect()
    }
}

#[derive(Default)]
pub struct Symbolizer {
    binaries: HashMap<String, Option<Binary>>,
}

impl Symbolize for Symbolizer {
    fn frames(&mut self, entry: &StackEntry, caller: bool) -> Vec<SourceFrame> {
        let Some(bin) = self.binaries.entry(entry.binary.clone()).or_insert_with(|| Binary::open(&entry.binary)) else { return vec![] };
        let Some(addr) = bin.address(entry.offset) else { return vec![] };
        let probe = if caller { addr.saturating_sub(1) } else { addr };
        let mut out = vec![];
        if let Ok(mut frames) = bin.loader.find_frames(probe) {
            while let Ok(Some(f)) = frames.next() {
                if let Some(loc) = f.location {
                    if let (Some(file), Some(line)) = (loc.file, loc.line) {
                        out.push(SourceFrame { file: crate::util::normalize(file), line: line as i64 });
                    }
                }
            }
        }
        out
    }
}

/// Where a source file comes from: the audited tool, a crate from the registry (by name), or the standard library
#[derive(Debug, PartialEq)]
pub enum Origin {
    Own,
    Crate(String),
    Std,
}

pub fn origin(file: &str) -> Origin {
    if file.starts_with("/rustc/") || file.contains("/lib/rustlib/") {
        return Origin::Std;
    }
    // A registry: <index>/<name>-<version>/...
    if let Some(i) = file.find("/.cargo/registry/src/") {
        let dir = file[i..].split('/').nth(5).unwrap_or("");
        let name = match dir.rsplit_once('-') {
            Some((n, v)) if v.chars().next().is_some_and(|c| c.is_ascii_digit()) => n,
            _ => dir,
        };
        return Origin::Crate(name.to_string());
    }
    // A git dependency: <name>-<hash of the repository URL>/<revision>/... (the name is the repository's)
    if let Some(i) = file.find("/.cargo/git/checkouts/") {
        let dir = file[i..].split('/').nth(4).unwrap_or("");
        return Origin::Crate(dir.rsplit_once('-').map_or(dir, |(n, _)| n).to_string());
    }
    Origin::Own
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        assert_eq!(origin("/rustc/2d81/library/std/src/fs.rs"), Origin::Std);
        assert_eq!(origin("/root/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde_json-1.0.154/src/de.rs"), Origin::Crate("serde_json".into()));
        assert_eq!(origin("/root/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/oxc_ast-0.157.0/src/a.rs"), Origin::Crate("oxc_ast".into()));
        assert_eq!(origin("/root/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/x-beta/src/a.rs"), Origin::Crate("x-beta".into()));
        // a git dependency: the name is in the checkout's directory, not in the revision's
        assert_eq!(origin("/home/u/.cargo/git/checkouts/ureq-4f1c2a9e8b7d6c5f/a1b2c3d/src/lib.rs"), Origin::Crate("ureq".into()));
        assert_eq!(origin("/home/u/.cargo/git/checkouts/my-crate-4f1c2a9e8b7d6c5f/a1b2c3d/src/lib.rs"), Origin::Crate("my-crate".into()));
        assert_eq!(origin("/usr/lib/rustlib/src/rust/library/core/src/x.rs"), Origin::Std);
        assert_eq!(origin("/w/pawtrail/src/run.rs"), Origin::Own);
    }

    /// The test binary itself: the frames of a function of this crate map back to this file
    #[test]
    fn maps_offsets_of_this_binary_to_source_lines() {
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let data = std::fs::read(&exe).unwrap();
        let file = object::File::parse(&*data).unwrap();
        // The file offset of a function of this crate, through its symbol and the segments
        let sym = object::Object::symbols(&file)
            // pawtrail::symbolize::origin itself, not a closure or shim near it (v0 mangling ends with the path; legacy
            // mangling puts a hash after it)
            .find(|s| object::ObjectSymbol::name(s).is_ok_and(|n| n.ends_with("8pawtrail9symbolize6origin") || n.contains("8pawtrail9symbolize6origin17h")))
            .expect("symbol");
        let addr = object::ObjectSymbol::address(&sym);
        let seg = file.segments().find(|s| addr >= s.address() && addr < s.address() + s.size()).unwrap();
        let offset = seg.file_range().0 + (addr - seg.address());
        let mut s = Symbolizer::default();
        let frames = s.frames(&StackEntry { binary: exe.clone(), offset: offset + 1 }, false);
        assert!(frames.iter().any(|f| f.file.ends_with("src/symbolize.rs")), "{frames:?}");
        // A caller's frame is looked up one byte before its return address: still inside the function
        let frames = s.frames(&StackEntry { binary: exe.clone(), offset: offset + 2 }, true);
        assert!(frames.iter().any(|f| f.file.ends_with("src/symbolize.rs")), "{frames:?}");
        // An offset outside every loadable segment, a binary that is not there (twice: it is remembered), one that is not
        // an executable: no frames
        assert!(s.frames(&StackEntry { binary: exe, offset: u64::MAX / 2 }, false).is_empty());
        for _ in 0..2 {
            assert!(s.frames(&StackEntry { binary: "/nonexistent/bin".into(), offset: 1 }, false).is_empty());
        }
        assert!(s.frames(&StackEntry { binary: file!().into(), offset: 1 }, false).is_empty());
    }

    /// The innermost frame of a stack is where it was taken; every frame past it is a caller
    #[test]
    fn the_frames_past_the_first_are_callers() {
        struct Calls(Vec<bool>);
        impl Symbolize for Calls {
            fn frames(&mut self, _: &StackEntry, caller: bool) -> Vec<SourceFrame> {
                self.0.push(caller);
                vec![]
            }
        }
        let mut c = Calls(vec![]);
        let e = StackEntry { binary: String::new(), offset: 0 };
        assert_eq!(c.stack(&[e.clone(), e.clone(), e]).len(), 3);
        assert_eq!(c.0, [false, true, true]);
    }

    /// File offsets map to addresses in their own segment only: the first byte of a segment does, the byte past its end
    /// does not (unless the next segment starts there)
    #[test]
    fn offsets_map_within_their_segment() {
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let b = Binary::open(&exe).unwrap();
        assert!(!b.segments.is_empty() && b.segments.iter().all(|&(_, size, _)| size > 0));
        for &(off, size, vaddr) in &b.segments {
            assert_eq!(b.address(off), Some(vaddr));
            assert_eq!(b.address(off + size - 1), Some(vaddr + size - 1));
            let past = off + size;
            if !b.segments.iter().any(|&(o, s, _)| past >= o && past < o + s) {
                assert_eq!(b.address(past), None, "{off:#x}+{size:#x}");
            }
        }
    }
}
