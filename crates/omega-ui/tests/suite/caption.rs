//! The caption: a line written straight on the shelf's backdrop, the name of the cart the shelf
//! is on. It is the kit's line of text, which kit.rs holds to the storybook, with a dark pixel
//! round its ink. No screenshot of it is compared here: none has been made.

use omega_ui::kit::pixel::text_width;
use omega_ui::kit::text::{caption_face, text_face, CAPTION_H, WORD_H};
use omega_ui::UndoFace;

use crate::kit::RAMP;

/// The colour at (`x`, `y`) of `face`, or nothing where it is clear or off the face.
fn at(face: &UndoFace, x: i32, y: i32) -> Option<[u8; 3]> {
    if x < 0 || y < 0 || x >= face.w as i32 || y >= face.h as i32 {
        return None;
    }
    let i = ((y as u32 * face.w + x as u32) * 4) as usize;
    (face.rgba[i + 3] != 0).then(|| [face.rgba[i], face.rgba[i + 1], face.rgba[i + 2]])
}

fn pixels(face: &UndoFace) -> impl Iterator<Item = (i32, i32)> + '_ {
    (0..face.h as i32).flat_map(move |y| (0..face.w as i32).map(move |x| (x, y)))
}

fn around(x: i32, y: i32) -> impl Iterator<Item = (i32, i32)> {
    (-1..=1)
        .flat_map(move |dy| (-1..=1).map(move |dx| (x + dx, y + dy)))
        .filter(move |at| *at != (x, y))
}

#[test]
fn a_caption_is_the_kits_line_in_cream_a_pixel_in_and_two_rows_down() {
    let text = "Golden Sun - The Lost Age";
    let line = text_face(text, RAMP.cream);
    let caption = caption_face(text, &RAMP);
    assert_eq!((caption.w, caption.h), (text_width(text) + 1, CAPTION_H));
    assert_eq!(CAPTION_H, WORD_H + 3);
    let cream = |face: &UndoFace, x, y| at(face, x, y) == Some(RAMP.cream);
    for (x, y) in pixels(&caption) {
        assert_eq!(
            cream(&caption, x, y),
            cream(&line, x - 1, y - 2),
            "the ink at {x}, {y}"
        );
    }
    assert!(pixels(&line).any(|(x, y)| cream(&line, x, y)));
}

#[test]
fn a_caption_has_a_dark_pixel_all_round_its_ink_and_nowhere_else() {
    for text in [
        "Golden Sun",
        "Pokémon Émeraude",
        "g",
        "Wario Land 4 (USA, Europe)",
    ] {
        let caption = caption_face(text, &RAMP);
        for (x, y) in pixels(&caption) {
            let near_ink = around(x, y).any(|(x, y)| at(&caption, x, y) == Some(RAMP.cream));
            match at(&caption, x, y) {
                Some(c) if c == RAMP.cream => {
                    let bare = around(x, y).find(|(x, y)| at(&caption, *x, *y).is_none());
                    assert_eq!(bare, None, "{text}: ink at {x}, {y} with no outline");
                }
                Some(c) => {
                    assert_eq!(c, RAMP.dark, "{text}: a third colour at {x}, {y}");
                    assert!(near_ink, "{text}: an outline with no ink at {x}, {y}");
                }
                None => assert!(!near_ink, "{text}: no outline at {x}, {y}"),
            }
        }
    }
}

#[test]
fn a_caption_keeps_the_accent_of_a_capital() {
    let plain = caption_face("AGUA", &RAMP);
    let accented = caption_face("ÁGUA", &RAMP);
    let ink = |face: &UndoFace| {
        pixels(face)
            .filter(|(x, y)| at(face, *x, *y) == Some(RAMP.cream))
            .count()
    };
    assert!(ink(&accented) > ink(&plain), "the accent was cut off");
}

#[test]
fn a_caption_of_nothing_is_a_clear_face() {
    let caption = caption_face("", &RAMP);
    assert_eq!((caption.w, caption.h), (2, CAPTION_H));
    assert!(pixels(&caption).all(|(x, y)| at(&caption, x, y).is_none()));
}
