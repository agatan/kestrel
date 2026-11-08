//! Prints the HIR dump of a Kotlin file: `cargo run -p ktrs_hir_builder --example dump -- file.kt [--sources]`.
use ktrs_sema::hir::FileId;

fn main() {
    let path = std::env::args().nth(1).expect("usage: dump <file.kt> [--sources]");
    let with_sources = std::env::args().any(|a| a == "--sources");
    let text = std::fs::read_to_string(&path).expect("read file");
    let tree = ktrs_syntax::parse_file(&text);
    let file = ktrs_hir_builder::build_file(&tree, FileId::new(0));
    if with_sources {
        print!("{}", ktrs_hir_builder::hir_dump_with_sources(&file, &tree));
    } else {
        print!("{}", ktrs_hir_builder::hir_dump(&file));
    }
}
