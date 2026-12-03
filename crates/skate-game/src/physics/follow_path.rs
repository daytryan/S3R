//! PHYSICS_STATE_FOLLOW_PATH 105 (TU3 vtable 0x82328650, 36 bytes): a skater whose controller sends an
//! external-physics record with bit 31 and not bit 25 (a Skate 3 leader on his board: 0x8246DB50 / 0x824702AC) is
//! moved by it (selector 0x82D8B050; left for 100 on a record with bit 25, 0x82D8B44C). Slots 0 (PreState) and 24
//! (FillPhysOut) are the shared 0x82D33598 / 0x82D34DA8; Exit is the empty 0x82B61BB8.
use super::{GamePhysics, SkaterRuntime};
use skate_core::{
    physics::{
        board::BodyId,
        follow_path::{self, BoardPathSettings, FOLLOW, HEADING, POSITION, VELOCITY},
    },
    math::Vector3,
};
use skate_data::collections::Collections;

/// [[0x830CFDA4]+0x110] (0x8289D2E8): its class has no name in the vault, only this hash.
const CLASS: &str = "Hash_527C93F55CFC663D";

pub(crate) fn load(data: &Collections) -> Result<BoardPathSettings, String> {
    let f = |hash: &str| data.float(CLASS, "default", &format!("Hash_{hash}"));
    Ok(BoardPathSettings {
        velocity_limit: f("789DB7452B1D4849")?,
        velocity_rate: f("B94905DC80B9AF3A")?,
        position_limit: f("9C4EE757D0E6595D")?,
        position_rate: f("0CDADEBEB684D3FC")?,
        heading_limit_degrees: f("FF6F2622D3F9B765")?,
        heading_rate: f("D3214727731FBA60")?,
    })
}

fn v(t: Vector3, w: f32) -> follow_path::V {
    [t.x, t.y, t.z, w]
}

/// Enter 0x82D430D0: the board drive disable Slide's and Skitch's Enter make ((S+4)+0x122 = 0, X+0x3C0..0x3DC).
pub(crate) fn enter(physics: &mut GamePhysics, skater: &mut SkaterRuntime) {
    physics
        .board
        .hook_mut()
        .drive
        .disable_animation(&mut skater.ground_lifecycle.board_animated_290);
}

/// Update 0x82D43118: the pull 0x82C05D78 (bit 30), then Slide's reckoning (0x82D8E5C0, the +0x470 / +0x4B0 seeds,
/// 0x82D8C8F0) and Ground's skeleton update with its board error (0x82BDF530, 0x82C04368).
pub(crate) fn update(physics: &mut GamePhysics, skater: &mut SkaterRuntime) -> Result<(), String> {
    let p = &skater.player_input.processed;
    let record = p.external_physics_1616;
    if record.flags & POSITION != 0 {
        let deck = physics.board.part_transforms()[BodyId::Deck.index()];
        let target = record.vectors[3].map(f32::from_bits);
        let body = &mut physics.board.bodies_mut()[BodyId::Deck.index()].rates;
        let pulled = follow_path::pull(target, v(deck.translation, 1.0), v(body.linear_velocity, 0.0), p.timestep_2604);
        body.linear_velocity = Vector3::new(pulled[0], pulled[1], pulled[2]);
    }
    let t = skater
        .player_input
        .toolkit
        .as_ref()
        .ok_or("FollowPath requires current BoardToolkit")?;
    physics.riding.update_slide_reckoning(
        &skater.player_input.processed,
        t,
        skater.animation_input.extra.physical_body_spin,
        skater.animation_input.fields.balance,
    );
    super::input_phase::update_ground(physics, skater)
}

/// PostPhysics 0x82D43190, and the second half of PhysicsGround's and SlideGround's 0x82D387A8: with the record's
/// bit 31 the board path 0x82C05EC0: the deck part's origin (bit 30), velocity (bit 28) and heading (bit 29).
pub(crate) fn board_path(physics: &mut GamePhysics, skater: &SkaterRuntime) {
    let record = skater.player_input.processed.external_physics_1616;
    if record.flags & FOLLOW == 0 {
        return;
    }
    let s = &skater.follow_path;
    let target = |i: usize| record.vectors[i].map(f32::from_bits);
    if record.flags & POSITION != 0 {
        let mut deck = physics.board.part_transforms()[BodyId::Deck.index()];
        let moved = follow_path::nudge_origin(target(3), v(deck.translation, 1.0), s);
        deck.translation = Vector3::new(moved[0], moved[1], moved[2]);
        physics.board.set_body_transform(BodyId::Deck, deck);
    }
    if record.flags & VELOCITY != 0 {
        let body = &mut physics.board.bodies_mut()[BodyId::Deck.index()].rates;
        let nudged = follow_path::nudge_velocity(target(4), v(body.linear_velocity, 0.0), s);
        body.linear_velocity = Vector3::new(nudged[0], nudged[1], nudged[2]);
    }
    if record.flags & HEADING != 0 {
        let deck = physics.board.part_transforms()[BodyId::Deck.index()];
        let ground = physics.riding.reckoning_frames.ground;
        let rows = deck.basis.columns.map(|c| [c[0], c[1], c[2], 0.0]);
        let turned = follow_path::turn_heading(target(2), [ground[0], ground[1], ground[2]], rows, s);
        let mut moved = deck;
        moved.basis.columns = turned.map(|r| [r[0], r[1], r[2]]);
        physics.board.set_transform(moved);
    }
}
