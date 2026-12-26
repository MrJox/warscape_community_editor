//! A binary UI file to XML, printed. `--trace` (for a version the reader does not know): each line with the file's offset after it, and a
//! file that fails as far as it could be read.
//!
//!   cargo run --release -p wce_ui_format --example ui_dump -- <file> [--trace]

fn main() {
    let (options, files): (Vec<String>, Vec<String>) = std::env::args().skip(1).partition(|a| a.starts_with("--"));
    let data = std::fs::read(files.first().expect("a file")).expect("read");
    let (xml, read) = if options.iter().any(|a| a == "--trace") {
        wce_ui_format::ui_trace(&data)
    } else {
        match wce_ui_format::ui_to_xml(&data) {
            Ok(x) => (x.xml, Ok(())),
            Err(e) => (String::new(), Err(e)),
        }
    };
    print!("{xml}");
    if let Err(e) = read {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
