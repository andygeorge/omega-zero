//! The DELETE panel, baked when it opens on a game and again when its cursor moves, what it says
//! under its rows changes, or the palette does; and the faces of the carts it took off the shelf,
//! each shrunk to a pixel to give its memory back.

use omega_gfx::Compositor;

use crate::app::App;
use crate::frontend::lone::Baked;
use crate::screens::delete::{delete_face, DeleteView};

pub(crate) fn sync_delete(
    app: &mut App,
    compositor: &mut Compositor,
    held: &mut Baked<(DeleteView, u8)>,
) {
    for tex in app.take_dropped_faces() {
        compositor.update_texture(tex, 1, 1, &[0; 4]);
    }
    let Some(view) = app.delete_view() else {
        return;
    };
    let pal = app.palette();
    if let Some(panel) = held.bake(compositor, (view, app.palette_colour()), |(view, _)| {
        delete_face(view, pal)
    }) {
        app.set_delete_panel(panel);
    }
}
