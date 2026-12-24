// Release builds on Windows are windowed apps: no black console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! A shelf of disappointing fairy tales (`cargo run --example bookshelf`).
//!
//! Every book starts on the shelf. Click a spine to take that book down (one at a time: the open one goes back).
//! Click the later half of a page to read on, or use the keyboard: Space / arrows / Page Down forward, Backspace /
//! Page Up back, Home / End, Escape to put it back. The yellow star opens a menu: close, prior, next, Text + / -.

use paperpulp_core::{Book, Desk, LayoutStyle, Shelf};
use paperpulp_desktop::DesktopApp;

// \x0C starts a new page.
const TALES: [(&str, [f32; 3], &str); 8] = [
    ("The Fox and the Grapes", [0.22, 0.02, 0.12],
        "The Fox and the Grapes\n\nA fox saw grapes hanging high on a vine. He did not jump for them. He waited \
         for September, when the clusters were heavy and the farmer's ladder was left out overnight.\x0C\
         He did not eat a single grape. Grapes are poison to dogs and, presumably, foxes: their tartaric acid \
         gathers in the kidneys, which can fail within three days. The fox wanted wine, not a funeral.\x0C\
         He picked only ripe, sound fruit and trod it barefoot in a stone vat. Afterwards he did not lick his feet, \
         which for a fox is the hardest part of winemaking. The juice ran out of the spout into a jar.\x0C\
         The jar was a pithos: big, clay, and buried to its shoulders in the cellar floor, where the earth keeps it \
         cool. He had lined it with pine pitch so it would not leak. The wine would taste faintly of pine forever. \
         This was considered normal.\x0C\
         Fermentation began on its own within a day or two, from the yeasts already on the grape skins. The must \
         foamed and grew warm. He stirred it twice a day and kept the cellar cool, because a ferment that runs too \
         hot stalls or turns harsh.\x0C\
         After some weeks the foaming stopped. He filled the jar to the brim, because air turns wine to vinegar, and \
         sealed it with a clay lid and more pitch. Then he waited through the winter. This part is mostly waiting.\x0C\
         As the wine grew stronger and the cellar grew cold, the tartaric acid settled out as small hard crystals on \
         the bottom of the jar. Winemakers call them wine diamonds. The fox called them the part that would have \
         killed him.\x0C\
         In spring he drew the clear wine off its sediment, crystals and all, into amphorae, sealed the stoppers \
         with pitch, and stacked them on their sides away from sun and the kitchen fire. He left the crystal poison \
         behind.\x0C\
         The wine was passable. Respectable Greeks mixed it with two or three parts water before drinking. The fox \
         drank it unmixed, which the Greeks considered barbaric. Alcohol is poison to canids too, only slower.\x0C\
         He lived to the age of four, which is a perfectly ordinary age for a fox, and died of cirrhosis of the \
         liver. His kidneys were in excellent condition.\x0C\
         Moral: patience gets you wine. Water gets you years, as long as you can avoid typhoid, cholera, \
         dysentery, giardia, cryptosporidium, hepatitis A and norovirus.\n\nThe End."),
    ("Little Red: Rap Sheet", [0.45, 0.02, 0.02],
        "WANTED\n\nR. Riding Hood, a.k.a. \"Little Red\"\x0CCharges\n\n1. Trespass: left the marked path.\n\
         2. Picking wildflowers in a protected forest.\n3. Giving a stranger her grandmother's home address.\n\
         4. Delivering unlicensed baked goods.\x0CKnown associates: one wolf (deceased), one woodcutter (armed).\x0C\
         Last seen wearing a red hood. Not hard to spot.\n\nCase closed."),
    ("The Frog Prince", [0.04, 0.16, 0.05],
        "The Frog Prince\n\nA princess kissed a frog.\x0CIt was a frog.\x0CThe frog was also disappointed.\n\nThe End."),
    ("Three Pigs Apply for Permits", [0.30, 0.10, 0.10],
        "The first pig built a house of straw. The permit office said no.\n\nThe second pig built a house of sticks. \
         The permit office said no.\x0CThe third pig built a house of bricks. The permit office lost the forms.\x0C\
         The wolf took a job at the permit office. He is very happy there.\n\nThe End."),
    ("Goldilocks Leaves a Review", [0.40, 0.28, 0.02],
        "The first bowl of porridge was room temperature. So was the second. So was the third.\x0C\
         The chairs were fine. The beds were fine.\x0C\"Three stars,\" she wrote. \"Bears were not home. \
         Porridge: adequate.\"\n\nThe End."),
    ("The Tortoise and the Hare", [0.10, 0.12, 0.14],
        "The race was postponed for rain.\x0CThen for more rain.\x0CBoth retired. The trophy is in storage.\n\nThe End."),
    ("Rumpelstiltskin", [0.18, 0.04, 0.16],
        "\"Guess my name,\" said the little man, \"and you may keep your child.\"\x0C\"Rumpelstiltskin?\" said the queen.\x0C\
         He had just had business cards printed.\n\nThe End."),
    ("How Writing Began", [0.02, 0.10, 0.30],
        "How Writing Began\n\nOnce upon a time, hunters were tracking deer across soft earth. The deer left little \
         prints, like this:  ^  ^  ^\n\nThe hunters followed in silence, because talking scares deer.\x0C\
         Then one hunter saw a bear.\n\nHe couldn't shout; that would scare the deer. So he pressed a bear's footprint \
         into the mud and pointed at it, very hard.\x0CThat footprint was the very first written word.\x0C\
         And that is why the characters for deer and bear look nothing like footprints today: the first people to \
         write them were not quite as smart as the deer, and the bear ate them before they could finish.\n\nThe End."),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
    let shelf = Shelf::new();
    for (title, cover, text) in TALES {
        desk.add(Book::new(title, text).with_cover(cover).on_shelf(&shelf));
    }
    DesktopApp::new("Disappointing Fairy Tales", desk).with_size(900.0, 420.0).run()?;
    Ok(())
}
