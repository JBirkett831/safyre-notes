use safyre_notes::app::{self, Start};

const USAGE: &str = "usage: safyre-notes [--new | NOTE.md]

Opens Safyre Notes, a new note, or one note file.";

fn main() {
    let start = match std::env::args().nth(1).as_deref() {
        None => Start::Home,
        Some("-h" | "--help") => {
            println!("{USAGE}");
            return;
        }
        Some("--new") => Start::NewNote,
        Some(p) if !p.starts_with('-') => {
            Start::Note(std::fs::canonicalize(p).unwrap_or_else(|_| p.into()))
        }
        Some(a) => {
            eprintln!("safyre-notes: unknown option {a}\n{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(e) = app::run(start) {
        eprintln!("safyre-notes: {e:#}");
        std::process::exit(1);
    }
}
