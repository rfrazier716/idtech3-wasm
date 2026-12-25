//! Dump tokens for differential comparison against the C reference.
//! Usage: dump <file> [include-dir]  (includes resolve from include-dir)
use script::{FileLoader, GlobalDefines, Source};
struct Fs(String);
impl FileLoader for Fs {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        std::fs::read(filename)
            .or_else(|_| std::fs::read(format!("{}/{}", self.0, filename)))
            .ok()
    }
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("read fixture");
    let globals = GlobalDefines::new();
    let mut source = Source::from_memory(&args[1], &bytes, &globals).expect("load");
    let mut loader = Fs(args.get(2).cloned().unwrap_or_default());
    while let Some(t) = source.read_token(&mut loader) {
        println!(
            "{:?} {} {} {} {} {} {} {}",
            t.text,
            t.ty as i32,
            t.subtype,
            t.int_value,
            t.float_value,
            t.line,
            t.lines_crossed,
            t.whitespace_before as i32
        );
        for w in source.take_warnings() {
            print!("WARN {}", w);
        }
    }
    for w in source.take_warnings() {
        print!("WARN {}", w);
    }
}
