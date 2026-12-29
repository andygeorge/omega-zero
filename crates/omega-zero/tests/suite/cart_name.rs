//! The name written under the cart the shelf is on: what it says, where it stands, and when it
//! is there.

use crate::common;

use common::{app_booting_at, tmp_root_with_carts, CLOCK_IS_SET};
use omega_input::{Action, Btn};
use omega_ui::kit::action::RISE;
use omega_ui::kit::bar::BarLayout;
use omega_ui::kit::pixel::text_width;
use omega_ui::kit::text::CAPTION_H;
use omega_ui::{out_h, out_w, Draw, TexId, SPRITE_PX, TOP_BAR_H};
use omega_zero::app::{App, Phase};
use tempfile::TempDir;

/// The name's face, as the frontend would have baked it, and how wide it is in art pixels.
const NAME: usize = 930;
const NAME_W: u32 = 42;

fn on_shelf(stems: &[&str]) -> (TempDir, App) {
    let d = tmp_root_with_carts(stems);
    common::clocked(d.path());
    let (mut a, _) = app_booting_at(d.path(), CLOCK_IS_SET);
    a.tick_ms(16);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    (d, a)
}

fn press(a: &mut App, btn: Btn) {
    a.apply(Action::GbaDown(btn));
    a.apply(Action::GbaUp(btn));
}

/// The name baked for the cart the shelf is on now and handed over, as sync_clock does.
fn bake(a: &mut App) {
    a.set_cart_name_face(TexId::from_raw(NAME), NAME_W);
}

/// Where the name is drawn and how much of it shows: x, y, w, h and alpha.
fn name(a: &App) -> Option<[f32; 5]> {
    let mut out = Vec::new();
    a.draw(&mut out);
    let mut found = out.iter().filter_map(|d| match *d {
        Draw::Tex {
            x,
            y,
            w,
            h,
            tex,
            alpha,
        } if tex == TexId::from_raw(NAME) => Some([x, y, w, h, alpha]),
        _ => None,
    });
    let first = found.next();
    assert_eq!(found.next(), None, "the name is drawn twice");
    first
}

/// The shelf moved until it is on the cart `stem`.
fn go_to(a: &mut App, stem: &str) {
    for _ in 0..16 {
        if a.cart_picked().map(|(_, s)| s) == Some(stem) {
            return;
        }
        press(a, Btn::Right);
    }
    panic!("no cart {stem} on the shelf");
}

#[test]
fn the_cart_the_shelf_is_on_is_named_as_its_label_would_print_it() {
    let (_d, mut a) = on_shelf(&["Metroid Fusion (USA) (Rev 1)", "Wario Land 4 [!]"]);
    go_to(&mut a, "Metroid Fusion (USA) (Rev 1)");
    assert_eq!(a.cart_name().as_deref(), Some("Metroid Fusion"));
    go_to(&mut a, "Wario Land 4 [!]");
    assert_eq!(a.cart_name().as_deref(), Some("Wario Land 4"));
}

#[test]
fn carts_that_would_read_the_same_are_named_tags_and_all() {
    let (_d, mut a) = on_shelf(&[
        "Emerald (USA)",
        "Emerald (USA) [Hack by Kaizo]",
        "Emerald Rogue (v2.0)",
        "Fusion (Europe)",
    ]);
    for (stem, name) in [
        ("Emerald (USA)", "Emerald (USA)"),
        (
            "Emerald (USA) [Hack by Kaizo]",
            "Emerald (USA) [Hack by Kaizo]",
        ),
        ("Emerald Rogue (v2.0)", "Emerald Rogue"),
        ("Fusion (Europe)", "Fusion"),
    ] {
        go_to(&mut a, stem);
        assert_eq!(a.cart_name().as_deref(), Some(name));
    }
}

#[test]
fn a_name_wider_than_the_screen_is_cut_short() {
    let long = "The Legend of the Game With a Name That Goes On and On and On Until It Is Done";
    let (_d, mut a) = on_shelf(&[long, "Fusion"]);
    go_to(&mut a, long);
    let name = a.cart_name().unwrap();
    assert!(name.ends_with('…'), "{name}");
    assert!(long.starts_with(name.trim_end_matches('…')), "{name}");
    let room = out_w() / SPRITE_PX - 16;
    assert!(text_width(&name) <= room, "{} of {room}", text_width(&name));
    // and no shorter than it has to be
    assert!(text_width(&name) + 12 > room, "{name}");
}

#[test]
fn a_shelf_with_no_cart_names_none() {
    let (_d, mut a) = on_shelf(&[]);
    assert_eq!(a.cart_picked(), None);
    assert_eq!(a.cart_name(), None);
    bake(&mut a);
    assert_eq!(name(&a), None);
}

#[test]
fn the_name_stands_in_the_middle_between_the_carts_and_the_bar() {
    let (_d, mut a) = on_shelf(&["Emerald", "Fusion"]);
    assert_eq!(name(&a), None, "a name is drawn with no face baked");
    bake(&mut a);
    let [x, y, w, h, alpha] = name(&a).expect("the name is not drawn");
    assert_eq!(
        [w, h],
        [(NAME_W * SPRITE_PX) as f32, (CAPTION_H * SPRITE_PX) as f32]
    );
    assert_eq!(alpha, 1.0);
    assert_eq!(x + w / 2.0, (out_w() / 2) as f32, "off the middle");
    assert_eq!([x % 2.0, y % 2.0], [0.0, 0.0], "off the art grid");
    assert_eq!([x, y], App::cart_name_place(NAME_W));
    // clear of the bar's actions, which stand higher than the bar at its ends
    let actions = BarLayout::top(out_h()) - (RISE * SPRITE_PX) as f32;
    assert!(y + h <= actions, "{} over {actions}", y + h);
    // and under the lowest any cart stands: a PlayStation disc, 288 across and in the middle
    // between the bars of a screen 480 tall, which a taller one keeps as far over its bar
    let floor = (out_h() - 480) as f32 + (TOP_BAR_H + 450.0) / 2.0 + 144.0;
    assert!(y > floor, "{y} is not under {floor}");
}

#[test]
fn a_name_baked_for_one_cart_is_not_drawn_under_the_next() {
    let (_d, mut a) = on_shelf(&["Emerald", "Fusion"]);
    bake(&mut a);
    assert!(name(&a).is_some());
    let was = a.cart_picked().map(|(_, stem)| stem.to_string());
    press(&mut a, Btn::Right);
    assert_ne!(a.cart_picked().map(|(_, stem)| stem.to_string()), was);
    assert_eq!(name(&a), None, "the last cart's name under this one");
    bake(&mut a);
    assert!(name(&a).is_some());
    // back on the first, the face is this one's no more
    press(&mut a, Btn::Left);
    assert_eq!(name(&a), None);
}

#[test]
fn the_name_leaves_with_the_carts_for_a_menu_and_comes_back_with_them() {
    let (_d, mut a) = on_shelf(&["Emerald", "Fusion"]);
    bake(&mut a);
    let rest = name(&a).unwrap();
    let run = |a: &mut App, ms: u64| {
        for _ in 0..ms / 16 {
            a.update(1.0 / 60.0);
        }
    };
    press(&mut a, Btn::Start);
    run(&mut a, 96);
    let sliding = name(&a).expect("the name went before the carts");
    assert_ne!(sliding[0], rest[0], "the carts left it behind");
    assert_eq!(sliding[1], rest[1]);
    run(&mut a, 640);
    assert!(
        matches!(a.phase(), Phase::Settings { .. }),
        "{:?}",
        a.phase()
    );
    assert_eq!(name(&a), None, "a name over Settings");
    press(&mut a, Btn::B);
    run(&mut a, 640);
    assert_eq!(name(&a), Some(rest));
}

#[test]
fn the_name_fades_as_its_cart_goes_into_the_handheld() {
    assert_eq!(App::cart_name_alpha(0.0), 1.0);
    assert_eq!(App::cart_name_alpha(0.125), 0.5);
    assert_eq!(App::cart_name_alpha(0.25), 0.0);
    assert_eq!(App::cart_name_alpha(1.0), 0.0);
    let (_d, mut a) = on_shelf(&["Emerald", "Fusion"]);
    bake(&mut a);
    let rest = name(&a).unwrap();
    press(&mut a, Btn::A);
    assert!(
        matches!(a.phase(), Phase::Inserting { .. }),
        "{:?}",
        a.phase()
    );
    let mut seen = vec![rest[4]];
    for _ in 0..40 {
        a.update(1.0 / 60.0);
        match name(&a) {
            Some([x, y, _, _, alpha]) => {
                assert_eq!([x, y], [rest[0], rest[1]], "the name moved");
                seen.push(alpha);
            }
            None => seen.push(0.0),
        }
    }
    assert!(seen.windows(2).all(|w| w[1] <= w[0]), "{seen:?}");
    assert!(
        seen.iter().any(|a| *a > 0.0 && *a < 1.0),
        "no fade: {seen:?}"
    );
    assert_eq!(seen.last(), Some(&0.0), "{seen:?}");
}

#[test]
fn carts_that_would_read_the_same_keep_their_tags_when_cut_short() {
    let game = "The Legend of the Game With a Name That Goes On and On and On (USA, Europe)";
    let kaizo = format!("{game} [Hack by Kaizo]");
    let zed = format!("{game} [Hack by Zed]");
    let (_d, mut a) = on_shelf(&[&kaizo, &zed]);
    let room = out_w() / SPRITE_PX - 16;
    let mut names = Vec::new();
    for (stem, tag) in [(&kaizo, "[Hack by Kaizo]"), (&zed, "[Hack by Zed]")] {
        go_to(&mut a, stem);
        let name = a.cart_name().unwrap();
        assert!(name.starts_with("The Legend of the Game"), "{name}");
        assert!(name.ends_with(tag), "{name}");
        assert_eq!(name.matches('…').count(), 1, "{name}");
        assert!(!name.contains(" …") && !name.contains("… "), "{name}");
        assert!(text_width(&name) <= room, "{} of {room}", text_width(&name));
        assert!(
            text_width(&name) + 12 > room,
            "shorter than it has to be: {name}"
        );
        names.push(name);
    }
    assert_ne!(names[0], names[1]);
}

#[test]
fn the_name_goes_as_the_core_picker_opens_and_comes_back_as_it_shuts() {
    let (_d, mut a) = on_shelf(&["Emerald", "Fusion"]);
    bake(&mut a);
    let rest = name(&a).unwrap();
    let id = TexId::from_raw;
    a.set_core_part_faces(
        vec![id(902), id(903)],
        vec![id(904), id(905)],
        id(906),
        [id(907), id(908)],
    );
    a.set_core_board_faces(id(900), id(901));
    press(&mut a, Btn::X);
    assert!(a.core_picker().is_some(), "X opened no picker");
    let alphas = |a: &mut App| {
        let mut seen = Vec::new();
        for _ in 0..60 {
            a.update(1.0 / 60.0);
            seen.push(name(a).map_or(0.0, |n| n[4]));
        }
        seen
    };
    let going = alphas(&mut a);
    assert!(going.windows(2).all(|w| w[1] <= w[0]), "{going:?}");
    assert!(going.iter().any(|a| *a > 0.0 && *a < 1.0), "{going:?}");
    assert_eq!(going.last(), Some(&0.0), "a name under the open picker");
    press(&mut a, Btn::B);
    let coming = alphas(&mut a);
    assert_eq!(a.core_picker(), None, "B did not close the picker");
    assert!(coming.windows(2).all(|w| w[1] >= w[0]), "{coming:?}");
    assert!(coming.iter().any(|a| *a > 0.0 && *a < 1.0), "{coming:?}");
    assert_eq!(name(&a), Some(rest));
}

#[test]
fn the_name_comes_back_as_its_cart_comes_out_of_the_handheld() {
    let (_d, mut a) = on_shelf(&["Emerald", "Fusion"]);
    bake(&mut a);
    let rest = name(&a).unwrap();
    press(&mut a, Btn::A);
    for _ in 0..90 {
        a.update(1.0 / 60.0);
    }
    assert_eq!(name(&a), None, "a name under a cart in the handheld");
    a.apply(Action::Eject);
    assert!(
        matches!(a.phase(), Phase::Ejecting { .. }),
        "{:?}",
        a.phase()
    );
    let mut seen = Vec::new();
    for _ in 0..240 {
        a.update(1.0 / 60.0);
        seen.push(name(&a).map_or(0.0, |n| n[4]));
        if matches!(a.phase(), Phase::Shelf) {
            break;
        }
    }
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert!(seen.windows(2).all(|w| w[1] >= w[0]), "{seen:?}");
    assert!(
        seen.iter().any(|a| *a > 0.0 && *a < 1.0),
        "no fade while the cart comes out: {seen:?}"
    );
    assert_eq!(name(&a), Some(rest));
}
