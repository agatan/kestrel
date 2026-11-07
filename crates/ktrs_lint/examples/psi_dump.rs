//! Print the PSI-compatible tree of a Kotlin file (or stdin), for writing rule ports:
//! `cargo run -q -p ktrs_lint --example psi_dump -- [file.kt]`.

use std::io::Read;

fn main() -> std::io::Result<()> {
    let (name, text) = match std::env::args().nth(1) {
        Some(p) => (p.clone(), std::fs::read_to_string(&p)?),
        None => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            ("stdin.kt".to_owned(), s)
        }
    };
    let tree = if name.ends_with(".kts") { ktrs_syntax::parse_script(&text) } else { ktrs_syntax::parse_file(&text) };
    print!("{}", tree.debug_dump(&name));
    Ok(())
}
