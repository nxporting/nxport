// INC / DEC of atomic instructions wrap at the operand: compare-and-swap loops, not an add of one.

use sass2spv::{translate_stage_to, Target};

const PT: u64 = 7 << 16;

fn mov32i(rd: u64, imm: u32) -> u64 {
    (0x010 << 52) | ((imm as u64) << 20) | (0xF << 12) | PT | rd
}

fn exit() -> u64 {
    (0xE30 << 52) | PT | 0xF
}

/// SUATOM.<op>.D on the first image unit: Rd = old value, [image(Ra, Ra+1)], Rb.
fn suatom(op: u64, rd: u64, ra: u64, rb: u64) -> u64 {
    (0xEA << 56) | (6 << 51) | (0x48 << 36) | (3 << 33) | (op << 29) | (rb << 20) | PT | (ra << 8) | rd
}

/// ATOMS.<op> Rd, [Ra], Rb.
fn atoms(op: u64, rd: u64, ra: u64, rb: u64) -> u64 {
    (0xEC << 56) | (op << 52) | (rb << 20) | PT | (ra << 8) | rd
}

fn compute(code: &[u64]) -> Vec<u8> {
    let mut out = vec![0u8; 0x100];
    out[..4].copy_from_slice(&0x1234_5679u32.to_le_bytes());
    for group in code.chunks(3) {
        out.extend_from_slice(&0u64.to_le_bytes());
        for i in 0..3 {
            out.extend_from_slice(&group.get(i).copied().unwrap_or(0).to_le_bytes());
        }
    }
    out.resize(out.len() + 0x80, 0);
    out
}

fn translate(code: &[u64], target: &Target) -> sass2spv::ShaderProgram {
    translate_stage_to(&compute(code), 3, -1, Some([8, 1, 1, 0]), target).expect("translates")
}

fn words(spv: &[u8]) -> Vec<u32> {
    spv.chunks_exact(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect()
}

/// The opcodes of a SPIR-V module (after the five word header).
fn opcodes(spv: &[u8]) -> Vec<u32> {
    let w = words(spv);
    let (mut i, mut ops) = (5, Vec::new());
    while i < w.len() {
        let n = (w[i] >> 16) as usize;
        ops.push(w[i] & 0xFFFF);
        i += n.max(1);
    }
    ops
}

const ATOMIC_COMPARE_EXCHANGE: u32 = 230;
const ATOMIC_I_INCREMENT: u32 = 232;
const ATOMIC_I_DECREMENT: u32 = 233;
const ATOMIC_I_SUB: u32 = 235;

#[test]
fn image_inc_dec_loop_on_both_backends() {
    for op in [3, 4] {
        let code = [mov32i(0, 1), mov32i(1, 3), mov32i(2, 9), suatom(op, 3, 0, 2), exit()];
        let msl = translate(&code, &Target::Msl("main0".into())).msl;
        assert!(msl.contains("atomic_compare_exchange_weak"), "{msl}");
        assert!(!msl.contains("atomic_fetch_sub"), "{msl}");
        // The value is read with an add of zero, then exchanged against what was read.
        assert!(msl.contains("atomic_fetch_add(") && msl.contains("int4(0)"), "{msl}");
        let spv = opcodes(&translate(&code, &Target::Spirv).binary_code);
        assert!(spv.contains(&ATOMIC_COMPARE_EXCHANGE));
        for plain in [ATOMIC_I_INCREMENT, ATOMIC_I_DECREMENT, ATOMIC_I_SUB] {
            assert!(!spv.contains(&plain), "plain atomic {plain}");
        }
    }
}

#[test]
fn shared_inc_dec_loop() {
    for op in [3, 4] {
        let code = [mov32i(0, 4), mov32i(2, 9), atoms(op, 3, 0, 2), exit()];
        let msl = translate(&code, &Target::Msl("main0".into())).msl;
        assert!(msl.contains("compare_exchange"), "{msl}");
        let spv = opcodes(&translate(&code, &Target::Spirv).binary_code);
        assert!(spv.contains(&ATOMIC_COMPARE_EXCHANGE));
        assert!(!spv.contains(&ATOMIC_I_INCREMENT) && !spv.contains(&ATOMIC_I_DECREMENT));
    }
}
