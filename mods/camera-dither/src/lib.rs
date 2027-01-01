//! Optional screen-door transparency around the player, with no camera or collision takeover.
use cyrus_mod_sdk::{Cx, Mod, Vec3};

struct CameraDither;

impl Mod for CameraDither {
    const ID: &'static str = "camera-dither";

    fn frame(cx: &Cx) {
        let Some(position) = cx.player.position() else {
            return;
        };
        let center = position.map_to_scene() + Vec3::UP;
        cx.effects
            .camera_obstruction(center, cx.settings.number("radius").clamp(0.5, 3.0));
    }
}

cyrus_mod_sdk::export_mod!(CameraDither);
