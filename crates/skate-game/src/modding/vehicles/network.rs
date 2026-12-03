//! Owner-simulated vehicles, matching the native player's multiplayer ownership.
use super::*;
use serde::{Deserialize, Serialize};
use skate_vehicles::rapier3d::prelude::{RigidBodyType, Rotation, Vector};
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Car {
    pub definition: String,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    pub angular: [f32; 3],
    pub controls: Controls,
    pub occupied: bool,
    pub rider: Option<([f32; 3], [f32; 4])>,
    pub wheels: Vec<[f32; 3]>,
    /// Handling lean of a remote bike. Defaulted, so a peer on an older build
    /// replicates an upright bike rather than failing to parse.
    #[serde(default)]
    pub lean: f32,
}
pub(super) struct Target {
    state: Car,
    age: f32,
}
pub(crate) fn capture(world: &World) -> Vec<(String, String, Car)> {
    let v = world.resource::<Vehicles>();
    v.owned
        .iter()
        .filter(|(_, i)| !v.remote.contains_key(&i.id))
        .filter_map(|((owner, key), i)| {
            let car = v.simulation.vehicles.get(&i.id)?;
            let body = &v.simulation.world.bodies[car.body];
            Some((
                owner.clone(),
                key.clone(),
                Car {
                    definition: i.definition_path.clone(),
                    position: body.translation().to_array(),
                    rotation: body.rotation().to_array(),
                    velocity: body.linvel().to_array(),
                    angular: body.angvel().to_array(),
                    controls: car.controls,
                    rider: v
                        .network_pose
                        .as_ref()
                        .filter(|_| {
                            v.driver
                                .as_ref()
                                .is_some_and(|d| d.owner == *owner && d.key == *key)
                        })
                        .map(|pose| {
                            let body = Mat4::from_rotation_translation(
                                Quat::from_array(body.rotation().to_array()),
                                Vec3::from_array(body.translation().to_array()),
                            );
                            let t = Transform::from_matrix(
                                body.inverse() * crate::physics::network::matrix(pose.root),
                            );
                            (t.translation.to_array(), t.rotation.to_array())
                        }),
                    lean: v.simulation.bike_state(i.id).map_or(0., |b| b.lean),
                    occupied: v
                        .driver
                        .as_ref()
                        .is_some_and(|d| d.owner == *owner && d.key == *key),
                    wheels: car
                        .controller
                        .wheels()
                        .iter()
                        .map(|w| [w.steering, w.rotation, w.raycast_info().suspension_length])
                        .collect(),
                },
            ))
        })
        .collect()
}
pub(crate) fn receive(
    world: &mut World,
    root: &std::path::Path,
    owner: &str,
    key: &str,
    state: Car,
) -> Result<(), String> {
    if let Some((p, q)) = state.rider {
        let q = Quat::from_array(q);
        if p.iter().any(|x| !x.is_finite() || x.abs() > 20.)
            || !q.is_finite()
            || (q.length() - 1.).abs() > 0.02
        {
            return Err("Invalid rider pose".into());
        }
    }
    let spawn = Command::VehicleSpawn {
        key: key.into(),
        definition: state.definition.clone(),
        position: state.position,
        heading: 0.,
    };
    let q = Quat::from_array(state.rotation);
    if !spawn.validate()
        || !state.controls.valid()
        || !q.is_finite()
        || (q.length() - 1.).abs() > 0.02
        || state
            .velocity
            .iter()
            .chain(&state.angular)
            .any(|x| !x.is_finite() || x.abs() > 200.)
        || !state.lean.is_finite()
        || state.lean.abs() > 2.
        || state.wheels.len() > 16
        || state
            .wheels
            .iter()
            .flatten()
            .any(|x| !x.is_finite() || x.abs() > 100000.)
    {
        return Err("Invalid remote vehicle".into());
    }
    let owned = (owner.into(), key.into());
    let replace = world
        .resource::<Vehicles>()
        .owned
        .get(&owned)
        .is_some_and(|i| i.definition_path != state.definition);
    // Audit 11-24: a spawn reads and parses the car's files on this thread; records toggled (or keys rotated) made
    // every player do it 20 times a second. Kept per player and mod, not per key, so a new key each time doesn't get
    // round it.
    let wait = respawn_key(world, owner);
    let v = world.resource::<Vehicles>();
    if (replace || !v.owned.contains_key(&owned)) && v.respawn.get(&wait).is_some_and(|t| t.elapsed() < RESPAWN) {
        return Err("Remote vehicle respawned too soon".into());
    }
    if replace {
        gone(world, owner, key);
    }
    if !world.resource::<Vehicles>().owned.contains_key(&owned) {
        super::command(world, root, owner, spawn)?;
    }
    let mut v = world.resource_mut::<Vehicles>();
    let id = v.owned[&owned].id;
    let car = v.simulation.vehicles.get_mut(&id).unwrap();
    car.remote = true;
    car.controls = state.controls;
    let handle = car.body;
    let body = &mut v.simulation.world.bodies[handle];
    body.set_body_type(RigidBodyType::KinematicVelocityBased, true);
    if !v.remote.contains_key(&id) {
        let body = &mut v.simulation.world.bodies[handle];
        body.set_translation(Vector::from_array(state.position), true);
        body.set_rotation(
            Rotation::from_xyzw(
                state.rotation[0],
                state.rotation[1],
                state.rotation[2],
                state.rotation[3],
            ),
            true,
        );
    }
    v.simulation.set_occupied(id, state.occupied);
    v.remote.insert(id, Target { state, age: 0. });
    Ok(())
}
pub(crate) fn remove(world: &mut World, owner: &str, key: &str) {
    // Removal has no asset access or effects on the locally occupied vehicle.
    let _ = super::command(
        world,
        std::path::Path::new(""),
        owner,
        Command::VehicleRemove { key: key.into() },
    );
}
const RESPAWN: std::time::Duration = std::time::Duration::from_secs(5);
/// A remote car its owner took away: removed, and its player (in that mod) spawns none for [`RESPAWN`].
pub(crate) fn gone(world: &mut World, owner: &str, key: &str) {
    remove(world, owner, key);
    let wait = respawn_key(world, owner);
    let mut v = world.resource_mut::<Vehicles>();
    v.respawn.retain(|_, t| t.elapsed() < RESPAWN);
    v.respawn.insert(wait, std::time::Instant::now());
}
/// Whom the respawn wait holds: "<link id>:<mod>" for owner "@<actor>:<mod>", so a new actor id doesn't shed it.
fn respawn_key(world: &World, owner: &str) -> String {
    let Some((actor, module)) = owner.strip_prefix('@').and_then(|o| o.split_once(':')) else {
        return owner.into();
    };
    let actor = actor.parse::<u64>().unwrap_or(0);
    let session = world.get_resource::<crate::multiplayer::Multiplayer>().and_then(|m| m.session());
    let proven = session.map_or(actor, |s| crate::online_roster::proven_key(s, actor));
    format!("{proven}:{module}")
}
pub(super) fn advance(v: &mut Vehicles, dt: f32) {
    for (&id, target) in &mut v.remote {
        target.age += dt;
        let Some(car) = v.simulation.vehicles.get_mut(&id) else {
            continue;
        };
        let body = &mut v.simulation.world.bodies[car.body];
        let source = Vec3::from_array(target.state.position)
            + Vec3::from_array(target.state.velocity) * target.age.min(0.15);
        let mut error = source - Vec3::from_array(body.translation().to_array());
        if error.length() > 5. {
            body.set_translation(Vector::from_array(source.to_array()), true);
            error = Vec3::ZERO;
        }
        let velocity = if target.age < 0.15 {
            Vec3::from_array(target.state.velocity)
        } else {
            Vec3::ZERO
        };
        body.set_linvel(
            Vector::from_array(
                (velocity + (error * 10.).clamp_length_max(5.))
                    .clamp_length_max(100.)
                    .to_array(),
            ),
            true,
        );
        let current = Quat::from_array(body.rotation().to_array());
        let desired = Quat::from_array(target.state.rotation);
        let delta = (desired * current.inverse()).normalize();
        let delta = if delta.w < 0. { -delta } else { delta };
        let angular = if target.age < 0.15 {
            Vec3::from_array(target.state.angular)
        } else {
            Vec3::ZERO
        };
        body.set_angvel(
            Vector::from_array(
                (angular + delta.to_scaled_axis() * 10.)
                    .clamp_length_max(20.)
                    .to_array(),
            ),
            true,
        );
        car.controls = target.state.controls;
        car.controller.current_vehicle_speed = velocity.dot(current * Vec3::Z);
        for (wheel, values) in car
            .controller
            .wheels_mut()
            .iter_mut()
            .zip(&target.state.wheels)
        {
            wheel.steering = values[0];
            wheel.rotation = values[1];
        }
    }
}

pub(crate) fn attached_root(v: &Vehicles, peer: u64) -> Option<Transform> {
    let prefix = format!("@{peer}:");
    v.owned
        .iter()
        .filter(|((owner, _), _)| owner.starts_with(&prefix))
        .find_map(|(_, i)| {
            let target = v.remote.get(&i.id)?;
            if !target.state.occupied {
                return None;
            }
            let (p, q) = target.state.rider?;
            // The leaned frame, like the local rider: a remote bike's lean is
            // handling state its body never took, so the rider has to ride the
            // same frame the model is drawn in or they come apart in a corner.
            let body = v.rendered_motion.get(&i.id)?.leaned();
            Some(Transform::from_matrix(
                body.to_matrix()
                    * Mat4::from_rotation_translation(Quat::from_array(q), Vec3::from_array(p)),
            ))
        })
}

pub(crate) struct CollisionShape {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    pub angular: [f32; 3],
    pub half: [f32; 3],
    pub offset: [f32; 3],
    pub rounding: f32,
    pub mass: f32,
}
/// The cars our skater's solve meets: ours, and another player's while `meets` that player (online safety 10-26: the
/// host lets players collide, and they are drawn, not blocked or hidden; invisible, they could still ram us).
pub(crate) fn collision_shapes(v: &Vehicles, meets: impl Fn(u64) -> bool) -> Vec<CollisionShape> {
    // A remote car's owner is "@<actor>:<key>" (attached_root).
    let owner = |id: u64| {
        let ((owner, _), _) = v.owned.iter().find(|(_, i)| i.id == id)?;
        owner.strip_prefix('@')?.split_once(':')?.0.parse::<u64>().ok()
    };
    v.simulation
        .vehicles
        .iter()
        .filter(|&(&id, car)| !car.remote || owner(id).is_some_and(&meets))
        .map(|(_, car)| {
            let b = &v.simulation.world.bodies[car.body];
            let d = &car.definition;
            CollisionShape {
                position: b.translation().to_array(),
                rotation: b.rotation().to_array(),
                velocity: b.linvel().to_array(),
                angular: b.angvel().to_array(),
                half: d.half_extents,
                offset: d.collider_offset,
                rounding: d.collider_rounding,
                mass: d.mass,
            }
        })
        .collect()
}
pub(super) fn skater_proxies(world: &World, v: &mut Vehicles) {
    use skate_vehicles::rapier3d::prelude::{ColliderBuilder, RigidBodyBuilder};
    let mut frames = world
        .resource::<crate::multiplayer::Multiplayer>()
        .collision_players();
    // Online safety 10-26: other players' skaters only while the host lets players collide, and never one blocked or
    // hidden (not drawn): an invisible skater would still stop our car.
    let collide = world.get_resource::<crate::online_roster::OnlineRoster>().is_some_and(|r| r.state.collisions);
    frames.retain(|(peer, _)| collide && !crate::player_list::ghost(*peer));
    if !v.occupied() {
        frames.push((
            0,
            crate::physics::network::capture_body(
                world.resource::<crate::physics::GamePhysics>(),
                world.resource::<crate::physics::SkaterRuntime>(),
            ),
        ));
    }
    let mut live = std::collections::BTreeSet::new();
    for (peer, frame) in frames {
        for (index, body) in frame.bodies.iter().enumerate() {
            if frame.enabled & (1u64 << index) == 0 {
                continue;
            }
            // Only near a car: bounded spheres approximate the native articulated collision parts.
            if !v.simulation.vehicles.values().any(|c| {
                Vec3::from_array(v.simulation.world.bodies[c.body].translation().to_array())
                    .distance_squared(Vec3::from_array(body.pose.p))
                    < 100.
            }) {
                continue;
            }
            let key = (peer, index);
            live.insert(key);
            let handle = *v.skaters.entry(key).or_insert_with(|| {
                v.simulation
                    .world
                    .insert(
                        RigidBodyBuilder::kinematic_velocity_based(),
                        ColliderBuilder::ball(if index < 7 { 0.08 } else { 0.14 }).friction(0.3),
                    )
                    .0
            });
            let proxy = &mut v.simulation.world.bodies[handle];
            proxy.set_translation(Vector::from_array(body.pose.p), true);
            proxy.set_linvel(Vector::from_array(proxy_velocity(body.velocity)), true);
        }
    }
    let removed: Vec<_> = v
        .skaters
        .keys()
        .filter(|key| !live.contains(key))
        .copied()
        .collect();
    for key in removed {
        if let Some(body) = v.skaters.remove(&key) {
            v.simulation.world.remove_body(body);
        }
    }
}
/// The velocity a skater's collision sphere in the vehicle world moves at.
fn proxy_velocity(velocity: [f32; 3]) -> [f32; 3] {
    // Audit 11-24: the skater physics' limit for remote bodies; a modified build sent 250 m/s to ram our car.
    Vec3::from_array(velocity).clamp_length_max(crate::physics::network::PROXY_SPEED).to_array()
}

pub(super) fn occupied(v: &Vehicles, id: u64) -> bool {
    v.remote.get(&id).map_or_else(
        || {
            v.driver
                .as_ref()
                .and_then(|d| v.owned.get(&(d.owner.clone(), d.key.clone())))
                .is_some_and(|i| i.id == id)
        },
        |t| t.state.occupied,
    )
}

pub(super) fn motion(v: &Vehicles, id: u64) -> Option<interpolation::Motion> {
    let mut m = interpolation::Motion::capture(&v.simulation, id)?;
    if let Some(target) = v.remote.get(&id) {
        let d = &v.simulation.vehicles[&id].definition;
        for (wheel, values) in m.wheels.iter_mut().zip(&target.state.wheels) {
            wheel.translation.y = (d.suspension_length - values[2]) / d.model_scale;
        }
        // A remote bike is a kinematic body, so its own `bike` state never
        // runs. Its lean comes over the wire with the rest of its pose.
        m.lean = target.state.lean;
    }
    Some(m)
}

#[cfg(test)]
pub(crate) fn car_for_test(occupied: bool) -> Car {
    Car {
        definition: "vehicle.json".into(),
        position: [0.; 3],
        rotation: [0., 0., 0., 1.],
        velocity: [0.; 3],
        angular: [0.; 3],
        controls: Controls::default(),
        occupied,
        rider: None,
        wheels: vec![],
        lean: 0.,
    }
}
/// A spawned stock kart under `owner` ("@<peer>:<mod>" for another player's, with its network state; else ours, in its
/// seat if `occupied`).
#[cfg(test)]
pub(super) fn vehicle_for_test(v: &mut Vehicles, owner: &str, key: &str, occupied: bool) -> u64 {
    let definition = serde_json::from_str(include_str!("../../../../../sdk/examples/mario-kart/vehicle.json")).unwrap();
    let id = v.simulation.spawn(definition, [0.; 3], 0.).unwrap();
    v.owned.insert(
        (owner.into(), key.into()),
        Instance {
            id,
            entity: Entity::PLACEHOLDER,
            scene: Handle::default(),
            clips: Default::default(),
            last_control: 0.,
            definition_path: "vehicle.json".into(),
        },
    );
    if owner.starts_with('@') {
        v.simulation.set_occupied(id, occupied);
        v.remote.insert(id, Target { state: car_for_test(occupied), age: 0. });
    } else if occupied {
        v.driver = Some(Driver {
            owner: owner.into(),
            key: key.into(),
            phase: "driving",
            time: 0.,
            return_position: [0.; 3],
            return_heading: 0.,
        });
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A remote car removed and sent again at once (records toggled, or under a new key) is refused for a few seconds
    /// before any of its files are read; another player's first car still spawns at once (it reaches the file read).
    #[test]
    fn a_remote_vehicle_sent_again_right_after_removal_is_refused() {
        let mut world = World::new();
        world.init_resource::<Vehicles>();
        vehicle_for_test(&mut world.resource_mut::<Vehicles>(), "@7:kart", "kart", false);
        gone(&mut world, "@7:kart", "kart");
        assert!(world.resource::<Vehicles>().owned.is_empty());
        let missing = std::path::Path::new("no-such-mod-folder");
        let again = receive(&mut world, missing, "@7:kart", "kart", car_for_test(false));
        assert_eq!(again.unwrap_err(), "Remote vehicle respawned too soon");
        let rotated = receive(&mut world, missing, "@7:kart", "other", car_for_test(false));
        assert_eq!(rotated.unwrap_err(), "Remote vehicle respawned too soon");
        let first = receive(&mut world, missing, "@8:kart", "kart", car_for_test(false));
        assert_ne!(first.unwrap_err(), "Remote vehicle respawned too soon");
    }

    /// A car we dropped because its player was hidden or blocked (not taken away by its owner) comes back at once when
    /// the player is shown again: it reaches the file read rather than the respawn wait.
    #[test]
    fn a_car_dropped_while_its_player_was_hidden_comes_back_at_once() {
        let mut world = World::new();
        world.init_resource::<Vehicles>();
        vehicle_for_test(&mut world.resource_mut::<Vehicles>(), "@7:kart", "kart", false);
        remove(&mut world, "@7:kart", "kart");
        assert!(world.resource::<Vehicles>().owned.is_empty());
        let back = receive(&mut world, std::path::Path::new("no-such-mod-folder"), "@7:kart", "kart", car_for_test(false));
        assert_ne!(back.unwrap_err(), "Remote vehicle respawned too soon");
    }

    /// Another player's skater meets our car no faster than the skater physics lets a remote body move (60 m/s), in
    /// the direction it was going; an honest speed is untouched.
    #[test]
    fn a_remote_skaters_collision_sphere_is_held_to_the_proxy_speed() {
        let fast = proxy_velocity([250., 0., 0.]);
        assert!((Vec3::from_array(fast).length() - 60.).abs() < 1e-3, "{fast:?}");
        assert!(fast[0] > 0.);
        assert_eq!(proxy_velocity([12., -3., 4.]), [12., -3., 4.]);
    }
}
