//! The PAD panel.

use omega_gfx::Compositor;

use crate::app::App;
use crate::frontend::lone::Baked;
use crate::list_view::ListView;
use crate::screens::pad::pad_face;

/// The panel is baked again when its rows or the palette change.
pub(crate) fn sync_pad(
    app: &mut App,
    compositor: &mut Compositor,
    panel: &mut Baked<(ListView, u8)>,
) {
    let Some(view) = app.pad_view() else {
        return;
    };
    let pal = app.palette();
    let from = (view, app.palette_colour());
    if let Some(baked) = panel.bake(compositor, from, |(view, _)| pad_face(view, pal)) {
        app.set_pad_panel(baked);
    }
}
