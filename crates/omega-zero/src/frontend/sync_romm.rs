//! The RomM panel, baked again whenever what it shows or the palette changes.

use omega_gfx::Compositor;

use crate::app::App;
use crate::frontend::lone::Baked;
use crate::screens::romm::{romm_face, RommView};

pub(crate) fn sync_romm(
    app: &mut App,
    compositor: &mut Compositor,
    panel: &mut Baked<(RommView, u8)>,
) {
    let Some(view) = app.romm_view() else {
        return;
    };
    let pal = app.palette();
    let from = (view, app.palette_colour());
    if let Some(baked) = panel.bake(compositor, from, |(view, _)| romm_face(view, pal)) {
        app.set_romm_panel(baked);
    }
}
