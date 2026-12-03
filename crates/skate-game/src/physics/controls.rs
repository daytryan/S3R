//! Controller-derived state is evaluated on the same fixed gameplay tick.
use super::{GamePhysics, skater::SkaterRuntime};
use crate::input::PublishedTickInput;
use bevy::prelude::*;
use skate_core::graph::intents::IntentMap;
use skate_core::input::{
    controller::{ActionMap, DerivedControllerInput, MagnitudeHeldSettings},
    riding_intentions::{self, PushPreferences, RidingIntent},
    wipeout_intentions,
};

/// The input restriction mask's bits (player+0x774, read by 0x825999f0; stage1_traces 2.3), named by what they block.
/// 0x4 is not applied (spec 18.16).
// The names document the mask; the lessons pass it raw (EnableInputRestriction 2672), so most go unread.
#[allow(dead_code)]
pub(crate) mod restriction {
    pub const TURNS: u32 = 0x1;
    pub const BODY_SPIN: u32 = 0x2;
    pub const FLIPS: u32 = 0x8;
    pub const LATE_FLIPS: u32 = 0x10;
    pub const FINGERFLIPS: u32 = 0x20;
    pub const SELF_BAIL: u32 = 0x40;
    pub const BRAKE: u32 = 0x80;
    pub const POWERSLIDES: u32 = 0x100;
    pub const MANUALS: u32 = 0x200;
    pub const OFF_BOARD: u32 = 0x400;
    pub const PUSH: u32 = 0x800;
    pub const ADVANCED_FLIPS: u32 = 0x1000;
}

#[derive(Resource)]
pub(crate) struct PlayerControls {
    pub controller: DerivedControllerInput,
    pub offboard_direction: Option<[f32; 4]>,
    pub intents: Vec<RidingIntent>,
    pub action_intents: IntentMap,
    pub ticks: u64,
    pub actor_flags: u32,
    pub bumper_state_502: bool,
    pub bumper_state_104: bool,
    pub preferences: PushPreferences,
    /// An AI rider's controls (physics/riders.rs): its off-board analog intents are its own controller's, written
    /// through the AI's off-board input (vtable 0x822FBA10: OB_Mag / OB_MagHeld 0x82470D08, OB_Steer / OB_MagHeld
    /// 0x82470D78), so the neutral pad's do not overwrite them (1108d P10).
    pub ai: bool,
    /// A Skate 3 leader's controller feed this tick (0x8246DB50 / 0x824702AC: [actor+0x730] and actor+0x770 bit 27,
    /// cleared each frame by 0x825939F0): the actor publication 0x825937EC copies it to packet 10512 and the bit to
    /// 10688. None for the player and every other skater.
    pub external_physics: Option<skate_core::animation::output::actor_packet::ExternalPhysicsInput>,
    /// Packet 10689 (0x825937EC: a brain at actor+0x724): a Skate 3 leader's.
    pub external_controller: bool,
    //One tick's native PlayerUI82898D20 result, shared by animation and PhysIn.
    //None means the native offboard remap gate did not run, not missing camera.
    offboard_axes: Option<[f32; 2]>,
    gestures: Option<crate::input::gesture_input::GestureInput>,
}
impl Default for PlayerControls {
    fn default() -> Self {
        let mut controller = DerivedControllerInput::from_words([0; 26]);
        controller.initialize();
        Self {
            controller,
            offboard_direction: None,
            intents: Vec::new(),
            action_intents: IntentMap::new(),
            ticks: 0,
            actor_flags: 0,
            bumper_state_502: false,
            bumper_state_104: false,
            preferences: PushPreferences::default(),
            ai: false,
            external_physics: None,
            external_controller: false,
            offboard_axes: None,
            gestures: None,
        }
    }
}

pub(super) fn sample(
    input: Res<PublishedTickInput>,
    physics: Res<GamePhysics>,
    skater: Res<SkaterRuntime>,
    camera: Res<crate::camera::CameraRuntime>,
    mut player: ResMut<PlayerControls>,
) {
    let mut map = input.0.actions();
    player
        .update_for_physics(&mut map, &physics, &skater, &camera)
        .unwrap_or_else(|error| panic!("Offboard controller publication: {error}"));
    player.publish_gestures(
        physics.animation_profile.physics_mode,
        skater.player_input.physical.state.state_16,
    );
}

impl PlayerControls {
    /// PlayerUI82898920 transforms the gameplay packet before Raw/Derived input.
    /// Only its offboard branch is enabled here; onboard behavior is unchanged.
    pub fn update_for_physics(
        &mut self,
        map: &mut impl ActionMap,
        physics: &GamePhysics,
        skater: &SkaterRuntime,
        camera: &crate::camera::CameraRuntime,
    ) -> Result<(), String> {
        let physical = &skater.player_input.physical;
        //82DB7678/7694 writes category and State75 from the same category==500.
        //82898B80..BC4 excludes grabbing an object (304) and state503.
        let remap = physical.state.category_12 == 500
            && physical.off_board.flag_304 == 0
            && physical.state.state_16 != 503;
        let axes = if remap {
            let frame = camera
                .frame
                .as_ref()
                .ok_or("Native offboard input requires a completed presentation camera frame")?;
            Some(camera_relative_axes(
                [map.value(64), map.value(65)],
                frame.basis.columns,
            ))
        } else {
            None
        };
        self.update(
            &mut SimulationActions {
                source: map,
                offboard_axes: axes,
            },
            physics.settings.step.simulation.time_step,
            physics.settings.input_magnitude_threshold,
            physical.scoring.capabilities_204,
        );
        self.offboard_axes = axes;
        self.offboard_direction = axes.map(|v| [v[0], 0., v[1], 0.]);
        Ok(())
    }

    /// Parent must pass this SAME sampled mapping into input_phase::advance.
    /// Do not rotate again: the camera/state may have advanced since sampling.
    pub fn simulation_actions<'a>(&self, source: &'a mut dyn ActionMap) -> SimulationActions<'a> {
        SimulationActions {
            source,
            offboard_axes: self.offboard_axes,
        }
    }

    /// EnableInputRestriction (vt+0x6c 0x8256e4c0, then vt+0x80 0x82592510 on the local player only): the mask ORed
    /// in. Bit 2 is left out (spec 18.16).
    pub fn restrict(&mut self, bits: u32) {
        self.actor_flags |= bits & !0x4;
    }

    /// ClearInputRestrictions (vt+0x70 0x8256e4d8).
    pub fn clear_restrictions(&mut self) {
        self.actor_flags = 0;
    }

    pub fn load(root: &std::path::Path) -> Result<Self, String> {
        Ok(Self {
            gestures: Some(crate::input::gesture_input::GestureInput::load(root)?),
            ..Self::default()
        })
    }

    pub fn publish_gestures(&mut self, difficulty: u32, physical_state: u32) {
        if let Some(gestures) = &mut self.gestures {
            let words = self.controller.words();
            let axes = [[words[7], words[8]], [words[9], words[10]]].map(|p| p.map(f32::from_bits));
            gestures.publish(
                axes,
                difficulty,
                self.actor_flags,
                physical_state,
                &mut self.action_intents,
            );
        }
    }

    pub fn update(
        &mut self,
        map: &mut impl ActionMap,
        dt: f32,
        magnitude_threshold: f32,
        physical_capabilities: u32,
    ) {
        self.offboard_axes = None;
        self.controller.update(
            map,
            dt,
            self.bumper_state_502,
            self.bumper_state_104,
            &MagnitudeHeldSettings {
                attribute: Some(magnitude_threshold),
                // The validated field is present, so no engine missing-field path runs.
                missing_attribute_value: 0.0,
            },
        );
        self.intents =
            riding_intentions::produce(&self.controller, self.actor_flags, self.preferences);
        self.intents
            .extend(skate_core::input::manual_intentions::produce(
                &self.controller,
                self.actor_flags,
            ));
        self.intents.extend(wipeout_intentions::produce(
            &self.controller,
            self.actor_flags,
            physical_capabilities,
        ));
        self.intents
            .extend(skate_core::input::anticipation_intentions::produce(
                &self.controller,
            ));
        let flags = self.actor_flags;
        self.intents.extend(
            skate_core::input::trick_intentions::produce(&self.controller)
                .into_iter()
                // 0x8259ae50: the late-flips bit drops DarkCatch / NewDarkCatch too (stage1_traces 2.3).
                .filter(|intent| flags & restriction::LATE_FLIPS == 0 || !intent.name.ends_with("DarkCatch"))
                .map(|intent| RidingIntent {
                    name: intent.name,
                    value: intent.value,
                }),
        );
        //GenerateActionGraphIntents82594310 clears the AG map through82BC1B68
        //before Listener::Fill. MG lifecycle intents use a different persistent map.
        self.action_intents.clear();
        for intent in &self.intents {
            self.action_intents.insert(intent.name, intent.value);
        }
        self.ticks += 1;
    }
}

/// Borrow the existing action packet; override only the native left-stick pair.
pub(crate) struct SimulationActions<'a> {
    source: &'a mut dyn ActionMap,
    offboard_axes: Option<[f32; 2]>,
}

impl ActionMap for SimulationActions<'_> {
    fn value(&mut self, action: u32) -> f32 {
        if let Some(axes) = self.offboard_axes {
            match action {
                64 => return axes[0],
                65 => return axes[1],
                _ => {}
            }
        }
        self.source.value(action)
    }

    fn state(&mut self, action: u32) -> u8 {
        if self.offboard_axes.is_some() && matches!(action, 64 | 65) {
            return u8::from(self.value(action) != 0.0);
        }
        self.source.state(action)
    }
}

/// Complete numerical remap82898D20; camera is the native XYZ presentation
/// basis, before Bevy's presentation-only two-axis sign conversion.
fn camera_relative_axes(stick: [f32; 2], camera: [[f32; 3]; 3]) -> [f32; 2] {
    let [mut right, mut up, mut forward] = camera;
    //82898D98..DB4: ABS(dot(world_up, camera_Z)) < literal820ED5E8.
    //Near either vertical pole, native retains ALL original camera axes.
    if forward[1].abs() < f32::from_bits(0x3f7d_70a4) {
        right = normalize_camera_axis(cross_camera_axis([0.0, 1.0, 0.0], forward));
        forward = normalize_camera_axis(cross_camera_axis(right, [0.0, 1.0, 0.0]));
        up = normalize_camera_axis(cross_camera_axis(forward, right));
    }
    //CacheLine includes its count at0.82898EE0..F0C reads Buttons17-16
    //and Buttons18-19: [-LeftAnalogStickLR, 0, LeftAnalogStickUD].
    let local = [-stick[0], 0.0, stick[1]];
    let world: [f32; 3] = std::array::from_fn(|i| {
        forward[i].mul_add(local[2], up[i].mul_add(local[1], right[i] * local[0]))
    });
    //82898F44..FAC splits world X/Z into positive/negative pad channels;
    //stock actions64/65 subtract those channels again. Keep that ordering.
    let negative_x = if world[0] >= 0.0 { 0.0 } else { -world[0] };
    let positive_x = if world[0] > 0.0 { world[0] } else { 0.0 };
    let negative_z = if world[2] >= 0.0 { 0.0 } else { -world[2] };
    let positive_z = if world[2] <= 0.0 { 0.0 } else { world[2] };
    [positive_x - negative_x, positive_z - negative_z]
}

fn cross_camera_axis(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        (-a[2]).mul_add(b[1], a[1] * b[2]),
        (-a[0]).mul_add(b[2], a[2] * b[0]),
        (-a[1]).mul_add(b[0], a[0] * b[1]),
    ]
}

fn normalize_camera_axis(v: [f32; 3]) -> [f32; 3] {
    let squared = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    //Independent PC rsqrt seed, retaining both native refinement iterations.
    //No fitted epsilon/fallback and no claim of bit-exact Xenon emulation.
    let mut inverse = skate_core::physics::reciprocal_square_root_estimate(squared);
    for _ in 0..2 {
        let correction = (-squared).mul_add(inverse * inverse, 1.0);
        inverse = (inverse * 0.5).mul_add(correction, inverse);
    }
    v.map(|component| component * inverse)
}

#[cfg(test)]
#[path = "controls/offboard_tests.rs"]
mod offboard_tests;

#[cfg(test)]
mod restriction_tests {
    use super::{PlayerControls, restriction::*};
    use skate_core::input::gameplay_map::GameplayActions;

    /// One tick's intent names, B (action 81) held or not.
    fn tick(c: &mut PlayerControls, b: bool) -> Vec<&'static str> {
        let mut values = [0.0; 18];
        values[17] = f32::from(u8::from(b));
        c.update(&mut GameplayActions::from_values(values), 1.0 / 60.0, 0.0, 0);
        c.intents.iter().map(|i| i.name).collect()
    }

    /// EnableInputRestriction ORs (vt+0x6c 0x8256e4c0); only ClearInputRestrictions empties it (stage1_traces 2.1).
    #[test]
    fn enable_ors_and_only_clear_empties() {
        let mut c = PlayerControls::default();
        c.restrict(PUSH);
        c.restrict(MANUALS);
        assert_eq!(c.actor_flags, PUSH | MANUALS);
        c.restrict(0);
        assert_eq!(c.actor_flags, PUSH | MANUALS, "only a clear empties it");
        c.clear_restrictions();
        assert_eq!(c.actor_flags, 0);
    }

    /// Spec 18.16: bit 2 (0x4) is not applied.
    #[test]
    fn bit_2_changes_nothing() {
        let mut c = PlayerControls::default();
        c.restrict(0x4);
        assert_eq!(c.actor_flags, 0);
    }

    /// The lessons' masks (stage1_traces 2.3): 8191 tut_sksc_02, 2672 tut_sksc_06_4, 960 tut_sksc_04_0.
    #[test]
    fn the_lesson_masks() {
        assert_eq!(PUSH | MANUALS | SELF_BAIL | FINGERFLIPS | LATE_FLIPS, 2672);
        assert_eq!(MANUALS | POWERSLIDES | BRAKE | SELF_BAIL, 960);
        let all = TURNS | BODY_SPIN | FLIPS | LATE_FLIPS | FINGERFLIPS | SELF_BAIL | BRAKE | POWERSLIDES | MANUALS | OFF_BOARD | PUSH | ADVANCED_FLIPS;
        assert_eq!(all | 0x4, 8191);
        let mut c = PlayerControls::default();
        c.restrict(8191);
        assert_eq!(c.actor_flags, all);
    }

    /// Bit 4 also blocks DarkCatch / NewDarkCatch (0x8259ae50); B still dismounts.
    #[test]
    fn late_flips_block_the_dark_catch() {
        let mut c = PlayerControls::default();
        tick(&mut c, false);
        assert!(tick(&mut c, true).contains(&"NewDarkCatch"), "B pressed, free");
        let mut c = PlayerControls::default();
        c.restrict(LATE_FLIPS);
        tick(&mut c, false);
        let held = tick(&mut c, true);
        assert!(!held.iter().any(|n| n.ends_with("DarkCatch")), "{held:?}");
        assert!(held.contains(&"NewDismount"), "{held:?}");
    }
}
