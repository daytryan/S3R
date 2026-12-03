//! User 10-14 (feature #12, also bug #9): modern flat controller prompts in place of retail's 360-era glossy ones,
//! drawn by tools/make_button_icons.py. Each keeps its retail texture's size and placement, so every layout holds.
//! A PlayStation pad gets its own set (`ps/`, [`PS_PREFIX`]): cross, circle, square, triangle, L1..R2, Create, Options.
//! ponytail: Skate 2's direction variants (DPad_Up, Stick_Left_L, ...) and Skate 1's prompts keep retail's art.

/// The texture path a PlayStation glyph is drawn from (input::pad_glyphs): `ps-buttons/<Xbox name>.rgba`.
pub(crate) const PS_PREFIX: &str = "ps-buttons/";
/// The PlayStation set's names: the Xbox button in each one's place.
pub(crate) const PS_NAMES: [&str; 15] = [
    "A", "B", "Back", "DPad", "L_Bumper", "L_Trigger", "R_Bumper", "R_Trigger", "Start", "Stick_Left", "Stick_Right", "X", "Y",
    "L3_Click", "R3_Click",
];
/// Glyphs Skate 3's disc set lacks (bug 10-17 #30/#39): the replay editor's hide prompt, the Trick Guide's Hall of Meat
/// prompts and the reset-object tips ask for them; apt_scene::glyph serves our art to every movie. Bug 10-25 #21: the
/// Skate 2 Gestures rows' D-pad directions; retail's one-arm `DPad_Up` .. names reach them too (apt_scene::lit_arm).
/// Voice chat's mics (user 10-26): a talker's (MicOn) and a silent one's (MicOff), for the name tags, the roster grid,
/// the Player List's rows and our own. P13b-GLYPHS (lead 11-09): the D-pad pairs (DPad_UpDown, DPad_Arrows) both arms lit.
pub(crate) const EXTRA_GLYPHS: [&str; 10] =
    ["L3_Click", "R3_Click", "DPadUp", "DPadDown", "DPadLeft", "DPadRight", "MicOn", "MicOff", "DPadUpDown", "DPadLeftRight"];

/// P13b-GLYPHS (lead 11-09): each glyph's opaque extent (alpha > 40) in retail's in-game button bank (fedynamic.big
/// data/fe/source/images/buttons/xbox360/buttons.rx2: 64x64 textures, the slot their frame [8, 8, 40, 40]), in units of
/// the 32-unit slot, plain and `_hud` (S/story/b9/measure_bank.py): the size apt_scene::glyph_frame draws our art at.
const RETAIL_BOXES: [(&str, [i8; 4]); 66] = [
    ("A", [4, 4, 28, 28]),
    ("A_hud", [3, 3, 29, 29]),
    ("B", [4, 4, 28, 28]),
    ("B_hud", [3, 3, 29, 29]),
    ("Back", [4, 8, 29, 25]),
    ("Back_hud", [3, 7, 30, 27]),
    ("DPad", [2, 2, 30, 30]),
    ("DPad_Arrows", [-7, 2, 39, 30]),
    ("DPad_Arrows_hud", [-8, 1, 40, 31]),
    ("DPad_Down", [2, 2, 30, 39]),
    ("DPad_Down_hud", [1, 1, 31, 40]),
    ("DPad_Left", [-7, 2, 30, 30]),
    ("DPad_Left_hud", [-8, 1, 31, 31]),
    ("DPad_Right", [2, 2, 39, 30]),
    ("DPad_Right_hud", [1, 1, 40, 31]),
    ("DPad_Up", [2, -7, 30, 30]),
    ("DPad_UpDown", [2, -7, 30, 39]),
    ("DPad_UpDown_hud", [1, -8, 31, 40]),
    ("DPad_Up_hud", [1, -8, 31, 31]),
    ("DPad_hud", [1, 1, 31, 31]),
    ("L3_Click", [3, -1, 29, 33]),
    ("L3_Click_hud", [2, -3, 31, 34]),
    ("L_Bumper", [1, 7, 31, 26]),
    ("L_Bumper_hud", [-1, 5, 33, 27]),
    ("L_Trigger", [-1, 5, 33, 27]),
    ("L_Trigger_hud", [-2, 4, 35, 29]),
    ("R3_Click", [2, -1, 29, 33]),
    ("R3_Click_hud", [1, -3, 32, 34]),
    ("R_Bumper", [1, 7, 31, 26]),
    ("R_Bumper_hud", [-1, 5, 33, 27]),
    ("R_Trigger", [-1, 5, 33, 27]),
    ("R_Trigger_hud", [-3, 4, 34, 29]),
    ("Start", [4, 8, 29, 25]),
    ("Start_hud", [3, 7, 30, 27]),
    ("Stick_Left", [2, 2, 30, 30]),
    ("Stick_Left_Down", [2, 2, 30, 39]),
    ("Stick_Left_Down_hud", [1, 1, 31, 40]),
    ("Stick_Left_L", [-7, 2, 30, 30]),
    ("Stick_Left_L_R", [-7, 2, 39, 30]),
    ("Stick_Left_L_R_hud", [-8, 1, 40, 31]),
    ("Stick_Left_L_hud", [-8, 1, 31, 31]),
    ("Stick_Left_R", [2, 2, 39, 30]),
    ("Stick_Left_R_hud", [1, 1, 40, 31]),
    ("Stick_Left_Up", [2, -7, 30, 30]),
    ("Stick_Left_Up_down", [2, -7, 30, 39]),
    ("Stick_Left_Up_down_hud", [1, -8, 31, 40]),
    ("Stick_Left_Up_hud", [1, -8, 31, 31]),
    ("Stick_Left_hud", [1, 1, 31, 31]),
    ("Stick_Right", [2, 2, 30, 30]),
    ("Stick_Right_Down", [2, 2, 30, 39]),
    ("Stick_Right_Down_hud", [1, 1, 31, 40]),
    ("Stick_Right_L", [-7, 2, 30, 30]),
    ("Stick_Right_L_R", [-7, 2, 39, 30]),
    ("Stick_Right_L_R_hud", [-8, 1, 40, 31]),
    ("Stick_Right_L_hud", [-8, 1, 31, 31]),
    ("Stick_Right_R", [2, 2, 39, 30]),
    ("Stick_Right_R_hud", [1, 1, 40, 31]),
    ("Stick_Right_Up", [2, -7, 30, 30]),
    ("Stick_Right_Up_down", [2, -7, 30, 39]),
    ("Stick_Right_Up_down_hud", [1, -8, 31, 40]),
    ("Stick_Right_Up_hud", [1, -8, 31, 31]),
    ("Stick_Right_hud", [1, 1, 31, 31]),
    ("X", [3, 3, 28, 28]),
    ("X_hud", [3, 3, 29, 29]),
    ("Y", [4, 4, 28, 28]),
    ("Y_hud", [3, 3, 29, 29]),
];

/// Retail's box for glyph `name` (as a movie names it, `_hud` or plain), if the bank has one.
pub(crate) fn retail_box(name: &str) -> Option<[f32; 4]> {
    RETAIL_BOXES.iter().find(|b| b.0 == name).map(|b| b.1.map(f32::from))
}

/// Our flat art's opaque extent (alpha > 40) in its 40x30 texture (tools/make_button_icons.py): the bumpers' and the
/// triggers' own shapes, every other button round.
pub(crate) fn art_box(name: &str) -> [f32; 4] {
    if name.contains("_Bumper") {
        [1., 6., 40., 24.]
    } else if name.contains("_Trigger") {
        [4., 2., 36., 29.]
    } else {
        [7., 2., 33., 29.]
    }
}

/// The new art for a retail button texture `path` of `size`, if it is one of the replaced buttons.
pub(crate) fn replace(path: &str, size: [u32; 2]) -> Option<&'static [u8]> {
    let file = path.rsplit(['/', '\\']).next()?;
    if let Some(name) = path.strip_prefix(PS_PREFIX).and_then(|p| p.strip_suffix(".rgba")).filter(|_| size == [40, 30]) {
        return ps(name);
    }
    let (name, game) = if let Some(n) = file.strip_suffix(".rgba").filter(|_| path.contains("runtime/buttons/") && size == [40, 30]) {
        (n, 3)
    } else if let Some(n) = file.strip_suffix(".Texture.rgba").filter(|_| path.contains("buttons/xbox360/buttons/") && size == [64, 64]) {
        (n.split_once("_button_")?.1, 2)
    } else {
        return None;
    };
    Some(if game == 3 { s3(name)? } else { s2(name)? })
}

fn s3(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "A" => include_bytes!("button_icons/s3/A.rgba"),
        "B" => include_bytes!("button_icons/s3/B.rgba"),
        "Back" => include_bytes!("button_icons/s3/Back.rgba"),
        "DPad" => include_bytes!("button_icons/s3/DPad.rgba"),
        "L_Bumper" => include_bytes!("button_icons/s3/L_Bumper.rgba"),
        "L_Trigger" => include_bytes!("button_icons/s3/L_Trigger.rgba"),
        "R_Bumper" => include_bytes!("button_icons/s3/R_Bumper.rgba"),
        "R_Trigger" => include_bytes!("button_icons/s3/R_Trigger.rgba"),
        "Start" => include_bytes!("button_icons/s3/Start.rgba"),
        "Stick_Left" => include_bytes!("button_icons/s3/Stick_Left.rgba"),
        "Stick_Right" => include_bytes!("button_icons/s3/Stick_Right.rgba"),
        "X" => include_bytes!("button_icons/s3/X.rgba"),
        "Y" => include_bytes!("button_icons/s3/Y.rgba"),
        "L3_Click" => include_bytes!("button_icons/s3/L3_Click.rgba"),
        "R3_Click" => include_bytes!("button_icons/s3/R3_Click.rgba"),
        "DPadUp" => include_bytes!("button_icons/s3/DPadUp.rgba"),
        "DPadDown" => include_bytes!("button_icons/s3/DPadDown.rgba"),
        "DPadLeft" => include_bytes!("button_icons/s3/DPadLeft.rgba"),
        "DPadRight" => include_bytes!("button_icons/s3/DPadRight.rgba"),
        "DPadUpDown" => include_bytes!("button_icons/s3/DPadUpDown.rgba"),
        "DPadLeftRight" => include_bytes!("button_icons/s3/DPadLeftRight.rgba"),
        "MicOn" => include_bytes!("button_icons/s3/MicOn.rgba"),
        "MicOff" => include_bytes!("button_icons/s3/MicOff.rgba"),
        _ => return None,
    })
}

fn ps(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "A" => include_bytes!("button_icons/ps/A.rgba"),
        "B" => include_bytes!("button_icons/ps/B.rgba"),
        "Back" => include_bytes!("button_icons/ps/Back.rgba"),
        "DPad" => include_bytes!("button_icons/ps/DPad.rgba"),
        "L_Bumper" => include_bytes!("button_icons/ps/L_Bumper.rgba"),
        "L_Trigger" => include_bytes!("button_icons/ps/L_Trigger.rgba"),
        "R_Bumper" => include_bytes!("button_icons/ps/R_Bumper.rgba"),
        "R_Trigger" => include_bytes!("button_icons/ps/R_Trigger.rgba"),
        "Start" => include_bytes!("button_icons/ps/Start.rgba"),
        "Stick_Left" => include_bytes!("button_icons/ps/Stick_Left.rgba"),
        "Stick_Right" => include_bytes!("button_icons/ps/Stick_Right.rgba"),
        "X" => include_bytes!("button_icons/ps/X.rgba"),
        "Y" => include_bytes!("button_icons/ps/Y.rgba"),
        "L3_Click" => include_bytes!("button_icons/ps/L3_Click.rgba"),
        "R3_Click" => include_bytes!("button_icons/ps/R3_Click.rgba"),
        _ => return None,
    })
}

fn s2(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "A" => include_bytes!("button_icons/s2/A.rgba"),
        "B" => include_bytes!("button_icons/s2/B.rgba"),
        "Back" => include_bytes!("button_icons/s2/Back.rgba"),
        "DPad" => include_bytes!("button_icons/s2/DPad.rgba"),
        "L_Bumper" => include_bytes!("button_icons/s2/L_Bumper.rgba"),
        "L_Trigger" => include_bytes!("button_icons/s2/L_Trigger.rgba"),
        "R_Bumper" => include_bytes!("button_icons/s2/R_Bumper.rgba"),
        "R_Trigger" => include_bytes!("button_icons/s2/R_Trigger.rgba"),
        "Start" => include_bytes!("button_icons/s2/Start.rgba"),
        "Stick_Left" => include_bytes!("button_icons/s2/Stick_Left.rgba"),
        "Stick_Right" => include_bytes!("button_icons/s2/Stick_Right.rgba"),
        "X" => include_bytes!("button_icons/s2/X.rgba"),
        "Y" => include_bytes!("button_icons/s2/Y.rgba"),
        "L3_Click" => include_bytes!("button_icons/s2/L3_Click.rgba"),
        "R3_Click" => include_bytes!("button_icons/s2/R3_Click.rgba"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::replace;

    /// P13b-GLYPHS: art_box is each 40x30 icon's opaque extent (alpha > 40), Xbox and PlayStation sets alike.
    #[test]
    fn the_art_boxes_are_our_icons_extents() {
        let names = super::PS_NAMES.iter().map(|n| format!("{}{n}.rgba", super::PS_PREFIX));
        let names = names.chain(super::PS_NAMES.iter().chain(&super::EXTRA_GLYPHS).map(|n| format!("runtime/buttons/{n}.rgba")));
        for path in names {
            let art = replace(&path, [40, 30]).unwrap();
            let mut b = [40_usize, 30, 0, 0];
            for (i, px) in art.chunks_exact(4).enumerate().filter(|(_, px)| px[3] > 40) {
                let (x, y) = (i % 40, i / 40);
                b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
            }
            let name = path.rsplit('/').next().unwrap().trim_end_matches(".rgba");
            assert_eq!(b.map(|v| v as f32), super::art_box(name), "{path}");
        }
    }

    #[test]
    fn retail_buttons_get_the_new_art_at_their_own_size() {
        assert_eq!(replace("runtime/buttons/A.rgba", [40, 30]).map(<[u8]>::len), Some(40 * 30 * 4));
        let s2 = "assets/data/fe/source/images/buttons/xbox360/buttons/0016_button_Start.Texture.rgba";
        assert_eq!(replace(s2, [64, 64]).map(<[u8]>::len), Some(64 * 64 * 4));
        assert!(replace("assets/data/fe/source/images/buttons/xbox360/buttons/0008_button_DPad_Up.Texture.rgba", [64, 64]).is_none());
        assert!(replace("runtime/buttons/A.rgba", [64, 64]).is_none(), "another size is another texture");
        for name in super::PS_NAMES {
            let art = replace(&format!("{}{name}.rgba", super::PS_PREFIX), [40, 30]);
            assert_eq!(art.map(<[u8]>::len), Some(40 * 30 * 4), "{name}");
            // The D-pad cross and the three-line Menu / Options icon are the same on both pads.
            if !["DPad", "Start"].contains(&name) {
                assert_ne!(art, replace(&format!("runtime/buttons/{name}.rgba"), [40, 30]), "{name}: its own art");
            }
        }
        for name in super::EXTRA_GLYPHS {
            assert_eq!(replace(&format!("runtime/buttons/{name}.rgba"), [40, 30]).map(<[u8]>::len), Some(40 * 30 * 4), "{name}");
        }
        // Full circles: the face buttons' art stays inside the texture (bug #9's clipped tops).
        let a = replace("runtime/buttons/A.rgba", [40, 30]).unwrap();
        assert!((0..40).all(|x| a[x * 4 + 3] == 0 && a[(29 * 40 + x) * 4 + 3] == 0), "top and bottom rows clear");
    }
}
