fn main() {
    let path = std::env::args().nth(1).expect("path");
    let text = std::fs::read_to_string(&path).expect("read");
    let tree = if path.ends_with(".kts") { ktrs_syntax::parse_script(&text) } else { ktrs_syntax::parse_file(&text) };
    print!("{}", tree.debug_dump(&path));
}
