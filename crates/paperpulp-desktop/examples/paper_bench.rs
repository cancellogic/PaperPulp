// Release builds on Windows are windowed apps: no black console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Paper instead of scrolling (`cargo run --example paper_bench`).
//!
//! A book (two-page spread), a spiral notebook bound on the left, and a reporter's pad bound on the top. Click the
//! later half of a page to turn forward, the earlier half to turn back. Make the window short and the book folds to
//! its spine; add more books and they stand on a shelf.

use paperpulp_core::{Binding, Book, Desk, LayoutStyle, Notebook};
use paperpulp_desktop::DesktopApp;

const MANUAL: &str = "Pages, not scrolling\n\n\
PaperPulp pages are flat paper. Each one is laid out once, kept as triangles, and simply copied onto the \
screen after that. A still book costs almost nothing, and while nothing moves the window draws no frames at all.\n\n\
Turning a page is a quick cheat: the old leaf folds toward the spine in a frame or two and the new one is \
already there. Your eye does the rest.\n\
\x0CForm feeds\n\n\
A form feed character (\\x0C) starts a new page, the way it did on printers. Everything else flows: \
paragraphs wrap to the page, pages fill in order.\n\n\
Reading direction\n\n\
Right-to-left books are bound on the right and open the other way: Book::with_reading(ReadingDirection::Rtl).\n\
\x0COn the shelf\n\n\
Short on room, a book folds to its spine, title running down it. A row of folded books is a bookshelf.";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
    desk.add(Book::new("Pages, Not Scrolling", MANUAL).with_cover([0.02, 0.10, 0.30]));
    desk.add(Notebook::new("Shift Notes", "07:00 pumps on\n07:40 boiler #2 warm-up\n09:15 Carla: drive to LO\n\nFred wants min/max reset on gauge six. Again."));
    desk.add(Notebook::new("Reporter Pad", "Che: spill mopped.\nAll alarms acknowledged.\nLunch happened.").with_binding(Binding::Top));
    DesktopApp::new("PaperPulp — Paper", desk).with_size(1200.0, 460.0).run()?;
    Ok(())
}
