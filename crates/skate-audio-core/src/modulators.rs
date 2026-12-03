//! The environment network's parameter modulators: the scheduler bucket-0 task
//! `sub_82490B60(context, delta)` that `sub_824907D8` registers on the bus manager (`context` is the
//! manager's `+0x184`). Ported from the disassembly; no reference port exists. Checked against the
//! original by [`crate::shadow`].
//!
//! Fourteen 32-byte records from `context + 0xC`: `-4` the period, `+0` the phase, `+4` and `+0xC`
//! the depth's two factors, `+8` the centre, `+0x10` the value, `+0x14`/`+0x18` the target and its
//! parameter id. Each block the phase advances by `delta` modulo the period (a VMX reciprocal with
//! two Newton steps, a truncate and a multiply-subtract), the value becomes `centre + depth *
//! sin(2 pi phase / period)`, and a command `{0x82B463A8, target, id, value}` goes into the target's
//! command ring.

use std::arch::x86_64::{__m128, _mm_cvtss_f32, _mm_set1_ps};

use crate::mathlib::Trig;
use crate::vmx::{self, Fpscr};
use crate::{Error, Guest, Result, fp};

/// `li r29,14`: the records the task advances (the build makes sixteen).
pub const RECORDS: u32 = 14;
const FIRST: u32 = 0xC;
const STRIDE: u32 = 0x20;
/// `lis r30,-0x7df5 ; lfs f13,0x411c(r30)`: 2 pi as a single.
const TWO_PI: u32 = 0x820B_0000 + 0x411C;
/// `lis r8,-0x7d4c ; addi r7,r8,0x63a8`: the command each value is published with.
const PUBLISH: u32 = 0x82B4_0000 + 0x63A8;
/// The target's command ring: `[target+8]` holds the ring base at `+0x30` and the write offset at
/// `+0xCC`; each command is 16 bytes.
const TARGET_RING: u32 = 8;
const RING_BASE: u32 = 0x30;
const RING_OFFSET: u32 = 0xCC;
const COMMAND_BYTES: u32 = 0x10;
/// `lwz r11,4(r3) ; bctrl` when non-zero: the target's notifier.
const TARGET_NOTIFY: u32 = 4;

/// `sub_82490B60(context, delta)`.
pub fn modulate<T: Trig + ?Sized>(g: &mut Guest, trig: &mut T, context: u32, delta: f32) -> Result<()> {
    let mut fpscr = Fpscr::capture();
    let one = 1.0f32; // vspltisw128 v63,1 ; vcsxwfp128 v127,v63,0
    let delta = f64::from(delta); // fmr f31,f1
    for k in 0..RECORDS {
        let record = context.wrapping_add(FIRST + STRIDE * k);
        fpscr.disable_flush_mode_unconditional();
        let phase = fp::load_single(g, record)?; // lfs f0,0(r31)
        let advanced = fp::add_single(phase, delta); // fadds f13,f0,f31 ; stfs f13,0x50(r1)
        let period_bits = g.u32(record.wrapping_sub(4))?; // lvlx128 v61,r0,r11 ; vspltw128 v13,v61,0
        let period = fp::load_single(g, record.wrapping_sub(4))?; // lfs f12,-4(r31)
        let two_pi = fp::load_single(g, TWO_PI)?; // lfs f13,0x411c(r30)
        fpscr.enable_flush_mode_unconditional();
        // SAFETY: SSE4.1 is what every port in the crate already requires (`vmx::supported`).
        let wrapped = unsafe { wrap(advanced as f32, f32::from_bits(period_bits), one) };
        fpscr.disable_flush_mode_unconditional();
        let wrapped = f64::from(wrapped); // stvx128 v12,r0,r9 ; lfs f0,0x60(r1)
        let ratio = fp::div_single(wrapped, period); // fdivs f11,f0,f12
        fp::store_single(g, record, wrapped)?; // stfs f0,0(r31)
        let angle = fp::mul_single(ratio, two_pi); // fmuls f1,f11,f13
        let sine = fp::frsp(trig.sine(g, angle)?); // bl 0x82f4ded0 ; frsp f8,f1
        fpscr.disable_flush_mode_unconditional();
        let depth = fp::mul_single(fp::load_single(g, record + 0xC)?, fp::load_single(g, record + 4)?); // fmuls f7,f10,f9
        let target = g.u32(record + 0x14)?;
        let centre = fp::load_single(g, record + 8)?;
        let id = g.u32(record + 0x18)?;
        let value = fp::fmadd_single(depth, sine, centre); // fmadds f1,f7,f8,f6
        fp::store_single(g, record + 0x10, value)?;
        let ring = g.u32(target.wrapping_add(TARGET_RING))?;
        let base = g.u32(ring.wrapping_add(RING_BASE))?;
        let offset = g.u32(ring.wrapping_add(RING_OFFSET))?;
        g.set_u32(ring.wrapping_add(RING_OFFSET), offset.wrapping_add(COMMAND_BYTES))?;
        let command = base.wrapping_add(offset);
        fp::store_single(g, command + 0xC, value)?;
        g.set_u32(command, PUBLISH)?;
        g.set_u32(command + 4, target)?;
        g.set_u32(command + 8, id)?;
        let notify = g.u32(target.wrapping_add(TARGET_NOTIFY))?;
        if notify != 0 {
            return Err(Error::new(notify, "a modulator target's notifier has no port"));
        }
    }
    Ok(())
}

/// The VMX block: `advanced` modulo `period`, every lane the same, in the original's order and
/// operands (`vrefp`, two Newton steps, `vmulfp128`, `vrfiz128`, `vnmsubfp`).
#[target_feature(enable = "sse4.1")]
unsafe fn wrap(advanced: f32, period: f32, one: f32) -> f32 {
    unsafe {
        let (x, p, one): (__m128, __m128, __m128) = (_mm_set1_ps(advanced), _mm_set1_ps(period), _mm_set1_ps(one));
        let estimate = vmx::vrefp(p); // vrefp v0,v13
        let error = vmx::vnmsubfp(estimate, p, one); // vnmsubfp128 v8,v11,v10: 1 - e*p
        let refined = vmx::vmaddfp(estimate, error, estimate); // vmaddfp v11,v0,v8,v0
        let error = vmx::vnmsubfp(refined, p, one); // vnmsubfp128 v10,v0,v12
        let reciprocal = vmx::vmaddfp(refined, error, refined); // vmaddfp v0,v11,v10,v11
        let cycles = vmx::vmulfp(reciprocal, x); // vmulfp128 v60,v0,v9
        let whole = vmx::vrfiz(cycles); // vrfiz128 v0,v60
        _mm_cvtss_f32(vmx::vnmsubfp(whole, p, x)) // vnmsubfp v12,v0,v13,v9: x - whole*p
    }
}
