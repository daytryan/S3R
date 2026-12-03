//! TEST-ONLY oracle: Skate 1's own PowerPC code for the Hall of Meat's rules, run instruction by instruction in
//! skate-audio-core's interpreter beside this port on the same seeded inputs. Nothing here ships and no EA bytes are
//! in the repo: the code is `SKATE1_IMAGE`, the basefile tools/build_skate2_image.py builds from the player's own
//! Skate 1 default.xex. What the host answers instead of running:
//! - 0x82353598, the medical_bill vault row: {sprained 15, faceplant 15, ouch 15, broken 20, bruised 10} (research 4);
//! - 0x82876000 / 0x82874618, the row's release: nothing;
//! - 0x82417930 and the skater's block getter (vtable +0x24): a skater whose PhysOut block the test writes;
//! - 0x82386d28, the BE manager: one whose record (+0x60) is set;
//! - the commit's stat (0x8232F2E0), best (0x82330988), save (0x82331B90) and speech (0x822AB198) calls: recorded.
use super::*;
use skate_audio_core::ppc::{Cpu, Host, Interp};
use skate_audio_core::{Error, Guest, Result, Segment};

const IMAGE_BASE: u32 = 0x8200_0000;
const STACK_TOP: u32 = 0x7000_0000;
const STACK_BYTES: u32 = 0x0001_0000;
const HEAP: u32 = 0x6000_0000;
const HEAP_BYTES: u32 = 0x0010_0000;
/// Any unmapped address: the skater's block getter, reached through a vtable the test builds.
const BLOCK_GETTER: u32 = 0x6F00_0000;

const WEIGHT_FN: u32 = 0x8235_42F8;
const COUNT_FN: u32 = 0x8235_3F78;
const COST_FN: u32 = 0x8235_4198;
const COMMIT_FN: u32 = 0x8235_38C0;
const FE_COUNT_FN: u32 = 0x8231_F8B8;
const LEVELS_FN: u32 = 0x8266_C308;

const VAULT_ROW: u32 = 0x8235_3598;
const RELEASE: u32 = 0x8287_6000;
const FREE: u32 = 0x8287_4618;
const SKATER_PHYSICS: u32 = 0x8241_7930;
const STAT: u32 = 0x8232_F2E0;
const BEST: u32 = 0x8233_0988;
const SAVE: u32 = 0x8233_1B90;
const SPEECH: u32 = 0x822A_B198;
const BE_MANAGER: u32 = 0x8238_6D28;
/// *(0x831AB140) + 0xac: the skater; *(0x831AB150) + 0xc0 -> +4: the physics_collision row.
const SKATER: u32 = 0x831A_B140;
const TUNING: u32 = 0x831A_B150;
/// physics_collision's row as Skate 1's vault holds it (research 6): (offset, value).
const COLLISION_ROW: [(u32, f32); 7] =
    [(0x74, 9.0), (0x78, 10.0), (0x80, 8.0), (0x84, 1000.0), (0x88, 0.5), (0x94, 2.0), (0xb0, 4.5)];

#[derive(Default)]
struct Natives {
    row: u32,
    skater: u32,
    block_owner: u32,
    manager: u32,
    bests: Vec<(u32, f64)>,
    speech: Vec<u32>,
}

impl Host for Natives {
    fn hook(&mut self, cpu: &mut Cpu, g: &mut Guest, target: u32) -> Result<()> {
        match target {
            VAULT_ROW => {
                // The holder: no collection object (nothing to release), the row at +4.
                let holder = cpu.r[3] as u32;
                for (at, value) in [(0, 0), (4, self.row), (8, 0), (12, 0)] {
                    g.set_u32(holder + at, value)?;
                }
            }
            RELEASE | FREE | STAT | SAVE => {}
            SKATER_PHYSICS => cpu.r[3] = u64::from(self.skater),
            BLOCK_GETTER => cpu.r[3] = u64::from(self.block_owner),
            BE_MANAGER => cpu.r[3] = u64::from(self.manager),
            BEST => self.bests.push((cpu.r[4] as u32, cpu.f[1])),
            SPEECH => self.speech.push(cpu.r[5] as u32),
            _ => return Err(Error::new(target, "not faked; the oracle stops here")),
        }
        Ok(())
    }
}

struct Oracle {
    g: Guest,
    cpu: Interp,
    host: Natives,
    next: u32,
    /// The PhysOut block the skater's getter hands out (its +0x30).
    block: u32,
}

/// The image, or None without `SKATE1_IMAGE` (the tests are #[ignore]d).
fn load() -> Option<Oracle> {
    let image = std::fs::read(std::env::var_os("SKATE1_IMAGE")?).expect("SKATE1_IMAGE unreadable");
    assert_eq!(&image[..2], b"MZ", "SKATE1_IMAGE has no PE header: build it with tools/build_skate2_image.py");
    let word = |a: u32| u32::from_be_bytes(image[(a - IMAGE_BASE) as usize..][..4].try_into().unwrap());
    assert_eq!(word(COMMIT_FN), 0x7D88_02A6, "0x823538C0 is not `mflr r12`: not Skate 1's default.xex");
    let mut g = Guest::from_segments(vec![Segment { base: IMAGE_BASE, bytes: image }]);
    g.put(STACK_TOP - STACK_BYTES, vec![0; STACK_BYTES as usize]);
    g.put(HEAP, vec![0; HEAP_BYTES as usize]);
    let mut cpu = Interp::new();
    for at in [VAULT_ROW, RELEASE, FREE, SKATER_PHYSICS, STAT, BEST, SAVE, SPEECH, BE_MANAGER, BLOCK_GETTER] {
        cpu.hooks.insert(at);
    }
    let mut o = Oracle { g, cpu, host: Natives::default(), next: HEAP, block: 0 };
    let row = o.alloc(0x20);
    for (i, cost) in [15, 15, 15, 20, 10].into_iter().enumerate() {
        o.set(row + 4 * i as u32, cost);
    }
    // The skater: +0xac -> B (+0x1cc -> an object whose vtable +0x24 is the block getter) -> D +0x18 -> E. B +0x78 points
    // at B itself: 0x8231F8B8 reaches +0x1cc through it, 0x823538C0 reads B +0x1cc directly.
    let (s, b, c, vtable, d, e) = (o.alloc(0x100), o.alloc(0x200), o.alloc(0x10), o.alloc(0x40), o.alloc(0x20), o.alloc(0x120));
    for (at, value) in [(SKATER, s), (s + 0xac, b), (b + 0x78, b), (b + 0x7c, 1), (b + 0x1cc, c), (c, vtable), (vtable + 0x24, BLOCK_GETTER), (d + 0x18, e)] {
        o.set(at, value);
    }
    let manager = o.alloc(0x70);
    o.set(manager + 0x60, 1);
    let tuning = (o.alloc(0x100), o.alloc(0x10), o.alloc(0xC0));
    o.set(TUNING, tuning.0);
    o.set(tuning.0 + 0xc0, tuning.1);
    o.set(tuning.1 + 4, tuning.2);
    for (at, value) in COLLISION_ROW {
        o.set(tuning.2 + at, value.to_bits());
    }
    o.host = Natives { row, skater: b, block_owner: d, manager, ..Natives::default() };
    o.block = e + 0x30;
    Some(o)
}

impl Oracle {
    fn alloc(&mut self, bytes: u32) -> u32 {
        let at = self.next;
        self.next = (at + bytes + 15) & !15;
        assert!(self.next <= HEAP + HEAP_BYTES, "oracle heap exhausted");
        at
    }
    fn set(&mut self, at: u32, value: u32) {
        self.g.set_u32(at, value).unwrap();
    }
    fn get(&self, at: u32) -> u32 {
        self.g.u32(at).unwrap()
    }
    fn set_byte(&mut self, at: u32, value: bool) {
        self.g.set_u8(at, u8::from(value)).unwrap();
    }
    fn byte(&self, at: u32) -> bool {
        self.g.u8(at).unwrap() != 0
    }
    fn set_v4(&mut self, at: u32, v: [f32; 4]) {
        for (i, x) in v.into_iter().enumerate() {
            self.set(at + 4 * i as u32, x.to_bits());
        }
    }
    fn call(&mut self, target: u32, args: &[u32]) -> u32 {
        self.cpu.cpu.r[1] = u64::from(STACK_TOP - 0x100);
        let args: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        match self.cpu.call(&mut self.g, &mut self.host, target, &args) {
            Ok(r3) => r3 as u32,
            Err(e) => panic!("Skate 1 {target:08X} stopped at {:08X}: {}", e.address, e.message),
        }
    }
    /// `block` as the PhysOut block the skater hands out.
    fn write_block(&mut self, block: &Block) {
        let at = self.block;
        for g in 0..8 {
            self.set_byte(at + 0x6c + g, block.group_broke[g as usize]);
        }
        self.set_byte(at + 0x80, block.ouch);
        self.set_byte(at + 0x81, block.faceplant);
        for p in 0..PARTS as u32 {
            self.set(at + 0x84 + 4 * p, u32::from(block.levels[p as usize]));
        }
    }
}

/// xorshift64, seeded: the same cases every run.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    /// Uniform in [-scale, scale).
    fn signed(&mut self, scale: f32) -> f32 {
        ((self.next() >> 40) as f32 / (1u64 << 24) as f32).mul_add(2. * scale, -scale)
    }
    /// A level, mostly none.
    fn level(&mut self) -> u8 {
        if self.chance(60) { 0 } else { self.below(4) as u8 }
    }
    fn block(&mut self) -> Block {
        let mut b = Block { ouch: self.chance(50), faceplant: self.chance(50), ..Block::default() };
        b.levels = std::array::from_fn(|_| self.level());
        b.group_broke = std::array::from_fn(|_| self.chance(20));
        b
    }
}

#[test]
#[ignore = "requires SKATE1_IMAGE"]
fn s1_oracle_weight() {
    let mut o = load().expect("SKATE1_IMAGE");
    for p in -2i32..30 {
        let want = usize::try_from(p).ok().and_then(|p| WEIGHT.get(p)).copied().unwrap_or(0);
        assert_eq!(o.call(WEIGHT_FN, &[0, p as u32]), want, "part {p}");
    }
}

#[test]
#[ignore = "requires SKATE1_IMAGE"]
fn s1_oracle_injury_count_and_cost() {
    let mut o = load().expect("SKATE1_IMAGE");
    let mut rng = Rng(0x5EED_0001);
    let record = o.alloc(0xA0);
    for case in 0..2000 {
        let r = Record { levels: std::array::from_fn(|_| rng.level()), ..Record::default() };
        for p in 0..PARTS as u32 {
            o.set(record + 0x34 + 4 * p, u32::from(r.levels[p as usize]));
        }
        for level in 0..=4u8 {
            assert_eq!(o.call(COUNT_FN, &[record, level.into()]), r.count(level), "case {case}: count {level}");
            assert_eq!(o.call(COST_FN, &[record, level.into()]), r.cost(level), "case {case}: cost {level}");
        }
    }
}

#[test]
#[ignore = "requires SKATE1_IMAGE"]
fn s1_oracle_commit() {
    let mut o = load().expect("SKATE1_IMAGE");
    let mut rng = Rng(0x5EED_0002);
    let record = o.alloc(0xA0);
    for case in 0..2000 {
        let block = rng.block();
        o.write_block(&block);
        o.g.fill(record, 0, 0xA0).unwrap(); // Enter 0x82353778 clears it
        o.call(COMMIT_FN, &[record]);
        let port = Record::commit(&block, 0, false);
        let levels: [u8; PARTS] = std::array::from_fn(|p| o.get(record + 0x34 + 4 * p as u32) as u8);
        assert_eq!(levels, port.levels, "case {case}: levels");
        assert_eq!((o.byte(record + 0x99), o.byte(record + 0x9a)), (port.faceplant, port.ouch), "case {case}: flags");
        assert_eq!(o.host.speech.pop(), Some(port.speech() as u32), "case {case}: line");
        assert_eq!(o.host.bests.pop(), Some((15, f64::from(port.count(3) as f32))), "case {case}: best 15");
    }
}

#[test]
#[ignore = "requires SKATE1_IMAGE"]
fn s1_oracle_fe_count() {
    let mut o = load().expect("SKATE1_IMAGE");
    let mut rng = Rng(0x5EED_0003);
    for case in 0..2000 {
        let block = rng.block();
        o.write_block(&block);
        assert_eq!(i64::from(o.call(FE_COUNT_FN, &[]) as i32), block.fe_count(), "case {case}");
    }
}

/// 0x8266C308 on a skeleton object: per group its part (+0x4f0, -1 none), normal (+0x450) and force (+0x410), the
/// bodies' velocity changes ([+0x5e0] + 0xF10) and the latched levels (+0x518) and group bytes (+0x510).
#[test]
#[ignore = "requires SKATE1_IMAGE"]
fn s1_oracle_levels() {
    let mut o = load().expect("SKATE1_IMAGE");
    let mut rng = Rng(0x5EED_0004);
    let (skeleton, bodies, out) = (o.alloc(0x620), o.alloc(0x1200), o.alloc(0x20));
    o.set(skeleton + 0x5e0, bodies);
    o.set(out + 0x18, o.block - 0x30);
    for case in 0..2000 {
        let mut injury = Injury {
            levels: std::array::from_fn(|_| rng.level()),
            group_broke: std::array::from_fn(|_| rng.chance(20)),
            zones: [rng.chance(50), rng.chance(50)],
            block: Block::default(),
        };
        let mut groups = [None; 8];
        let mut dv = [[0.; 4]; PARTS];
        for (p, v) in dv.iter_mut().enumerate() {
            *v = std::array::from_fn(|_| rng.signed(12.));
            o.set_v4(bodies + 0xF10 + 16 * p as u32, *v);
            o.set(bodies + 0x10D0 + 4 * p as u32, rng.signed(1.).abs().to_bits());
        }
        for (g, group) in groups.iter_mut().enumerate() {
            let g = g as u32;
            let part = rng.below(26) as i32 - 2; // -1 (and -2) none, 0..=23
            let normal: [f32; 4] = std::array::from_fn(|_| rng.signed(1.));
            // Some contacts sit exactly on a limit: |Δv · n| = scale x limit must not pass it.
            if part >= 0 && rng.chance(10) {
                let p = part as usize;
                let limit = THRESHOLD[p] * [BROKEN, SPRAINED, BRUISED][rng.below(3) as usize];
                dv[p] = [0., limit, 0., 0.];
                o.set_v4(bodies + 0xF10 + 16 * p as u32, dv[p]);
                o.set_v4(skeleton + 0x450 + 16 * g, [0., 1., 0., 0.]);
                *group = Some((p, [0., 1., 0., 0.]));
            } else {
                o.set_v4(skeleton + 0x450 + 16 * g, normal);
                *group = usize::try_from(part).ok().map(|p| (p, normal));
            }
            o.set(skeleton + 0x4f0 + 4 * g, part.max(-1) as u32);
            o.set(skeleton + 0x410 + 4 * g, rng.signed(2.).abs().to_bits());
            o.set_byte(skeleton + 0x510 + g, injury.group_broke[g as usize]);
        }
        for p in 0..PARTS as u32 {
            o.set(skeleton + 0x518 + 4 * p, u32::from(injury.levels[p as usize]));
        }
        o.set_byte(skeleton + 0x5da, injury.zones[0]);
        o.set_byte(skeleton + 0x5db, injury.zones[1]);
        o.call(LEVELS_FN, &[skeleton, out]);
        injury.output(&groups, &dv);
        let levels: [u8; PARTS] = std::array::from_fn(|p| o.get(skeleton + 0x518 + 4 * p as u32) as u8);
        let group_broke: [bool; 8] = std::array::from_fn(|g| o.byte(skeleton + 0x510 + g as u32));
        assert_eq!((levels, group_broke), (injury.levels, injury.group_broke), "case {case}: the skeleton");
        let at = o.block;
        let block = Block {
            levels: std::array::from_fn(|p| o.get(at + 0x84 + 4 * p as u32) as u8),
            group_broke: std::array::from_fn(|g| o.byte(at + 0x6c + g as u32)),
            ouch: o.byte(at + 0x80),
            faceplant: o.byte(at + 0x81),
        };
        assert_eq!(block, injury.block, "case {case}: the block");
    }
}
