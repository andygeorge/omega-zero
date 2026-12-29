//! The shelf: the carts in a row over the background and the bar across the top. Each is a
//! layer of its own as the shelf slides away to a menu and back. The bar across the bottom, with
//! the shelf's system in its pill, is drawn over every screen (bar.rs).
//!
//! The cart the shelf is on has its name written under it, between the carts and the bar: a
//! label scan or a game's box art does not always say which game it is, and two hacks of one
//! game wear the same picture.

use omega_gfx::{out_h, out_w, TexId};
use omega_store::Platform;
use omega_ui::kit::bar::BarLayout;
use omega_ui::kit::pixel::text_width;
use omega_ui::kit::text::CAPTION_H;
use omega_ui::{clean_label, ease, Draw, Printed, TopBar, SPRITE_PX};

use crate::app::App;
use crate::nav::Offsets;
use crate::screens::lone::fitted;

/// How far over the bar the name's face ends, in art pixels: clear of the bar's actions, which
/// stand 4 higher than the bar at either end of it.
const NAME_OVER_BAR: u32 = 5;
/// The room left clear at either end of the name, in art pixels.
const NAME_MARGIN: u32 = 8;
/// How much of a cart's way into the handheld its name takes to fade out, and of its way back
/// out to fade in.
const NAME_FADE: f32 = 0.25;

/// The name of the cart the shelf was on when it was last baked, and whose name it is: a face
/// is drawn only under the cart it names.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CartName {
    platform: Platform,
    stem: String,
    face: Printed,
}

/// `text` as it fits `room` art pixels across: whole, or its start and its end with an
/// ellipsis between them, the end having half the room.
fn fitted_ends(text: &str, room: u32) -> String {
    if text_width(text) <= room {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let wide = |s: &str| text_width(s) > room;
    let mut from = chars.len();
    while from > 0 && text_width(&chars[from - 1..].iter().collect::<String>()) <= room / 2 {
        from -= 1;
    }
    let end: String = chars[from..].iter().collect();
    let end = end.trim_start();
    let mut start: String = chars[..from].iter().collect();
    while !start.is_empty() && wide(&format!("{}…{end}", start.trim_end())) {
        start.pop();
    }
    format!("{}…{end}", start.trim_end())
}

const CORE_PICKER_RECEDE: f32 = 0.26;
const CORE_PICKER_DIM: f32 = 0.614;

impl App {
    /// The shelf, its carts moved `off.carts_dx` across and `off.carts_dy` down, its top bar
    /// `off.bar_dy` down.
    pub(crate) fn draw_shelf(&self, off: Offsets, out: &mut Vec<Draw>) {
        let carts = out.len();
        match (self.core_picker_shown(), self.selected_stem()) {
            (Some(picker), Some(stem)) => {
                let open = ease(picker.openness(self.now()));
                let dim = 1.0 + (CORE_PICKER_DIM - 1.0) * open;
                self.shelf()
                    .draw_row(Some(stem), 0.0, CORE_PICKER_RECEDE * open, dim, out);
                // the name goes as the picker comes, and comes back as it goes
                self.draw_cart_name(1.0 - open, out);
                shift(&mut out[carts..], off.carts_dx, off.carts_dy);
            }
            _ => {
                self.shelf()
                    .draw_row(None, self.shelf_shake(), 0.0, 1.0, out);
                self.draw_cart_name(1.0, out);
                shift(&mut out[carts..], off.carts_dx, off.carts_dy);
            }
        }
        let bar = out.len();
        self.draw_top_bar(out);
        shift(&mut out[bar..], 0.0, off.bar_dy);
    }

    /// The cart the shelf is on: its system and its name on the card.
    pub fn cart_picked(&self) -> Option<(Platform, &str)> {
        let (platform, shelf) = self.shelves.get(self.shelf_at)?;
        let cart = shelf.carts.get(shelf.index)?;
        Some((*platform, cart.stem.as_str()))
    }

    /// What is written under the cart the shelf is on: its name as its label would print it,
    /// without the tags in brackets, cut short where it is wider than the screen. Where another
    /// cart on the shelf would read the same, it is the whole name, tags and all: a hack and
    /// its game, or two regions of one, are told apart by them. The tags are at the end, so
    /// such a name too wide for the screen is cut in its middle and keeps them.
    pub fn cart_name(&self) -> Option<String> {
        let (_, stem) = self.cart_picked()?;
        let name = clean_label(stem);
        let same = |other: &&omega_store::Cart| clean_label(&other.stem) == name;
        let twins = self.shelf().carts.iter().filter(same).count() > 1;
        let room = (out_w() / SPRITE_PX).saturating_sub(2 * NAME_MARGIN);
        Some(if twins {
            fitted_ends(stem, room)
        } else {
            fitted(&name, room)
        })
    }

    /// Takes the face of `cart_name`, `w` art pixels wide, baked for the cart the shelf is on
    /// now.
    pub fn set_cart_name_face(&mut self, tex: TexId, w: u32) {
        self.cart_name = self.cart_picked().map(|(platform, stem)| CartName {
            platform,
            stem: stem.to_string(),
            face: Printed::new(tex, w),
        });
    }

    /// Where the name's face `w` art pixels wide is drawn: in the middle of the screen, on the
    /// art grid, over the bar.
    pub fn cart_name_place(w: u32) -> [f32; 2] {
        let px = |art: u32| (art * SPRITE_PX) as f32;
        let x = (out_w() / SPRITE_PX / 2).saturating_sub(w / 2);
        [
            px(x),
            BarLayout::top(out_h()) - px(CAPTION_H + NAME_OVER_BAR),
        ]
    }

    /// The name of the cart the shelf is on, under it, once its face is baked. A face baked for
    /// another cart is not drawn: the shelf moves on before the next one is ready.
    pub(crate) fn draw_cart_name(&self, alpha: f32, out: &mut Vec<Draw>) {
        let (Some(name), Some(picked)) = (&self.cart_name, self.cart_picked()) else {
            return;
        };
        let Some(tex) = name.face.face else {
            return;
        };
        if (name.platform, name.stem.as_str()) != picked || alpha <= 0.0 {
            return;
        }
        let [x, y] = Self::cart_name_place(name.face.w);
        out.push(Draw::Tex {
            x,
            y,
            w: (name.face.w * SPRITE_PX) as f32,
            h: (CAPTION_H * SPRITE_PX) as f32,
            tex,
            alpha,
        });
    }

    /// How much of the name shows while a cart is `seat` of its way into the handheld.
    pub fn cart_name_alpha(seat: f32) -> f32 {
        (1.0 - seat / NAME_FADE).clamp(0.0, 1.0)
    }

    /// The bar across the top, in the chrome's colours, its faces baked in its ink.
    pub(crate) fn draw_top_bar(&self, out: &mut Vec<Draw>) {
        let r = self.top_readouts;
        TopBar {
            colours: self.chrome_colours(),
            links: self.links(),
            faces: self.link_faces.as_ref(),
            clock: r.clock,
            battery: self.battery,
            percent: r.percent,
            bolt: r.bolt,
        }
        .draw(out);
    }
}

/// Moves each of `drawn` `dx` across and `dy` down.
fn shift(drawn: &mut [Draw], dx: f32, dy: f32) {
    for d in drawn {
        *d = d.shifted(dx, dy);
    }
}
