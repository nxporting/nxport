// A fragment stage reading a varying by a computed index (IPA.IDX): the MSL declares the header's inputs, each with its
// own interpolation, and indexes an array of them.

use sass2spv::{translate_stage_to, Target};

const PT: u64 = 7 << 16;

fn mov32i(rd: u64, imm: u32) -> u64 {
    (0x010 << 52) | ((imm as u64) << 20) | (0xF << 12) | PT | rd
}

fn exit() -> u64 {
    (0xE30 << 52) | PT | 0xF
}

/// IPA.IDX.MUL Rd, a[Ra], Rb.
fn ipa_idx_mul(rd: u64, ra: u64, rb: u64) -> u64 {
    (0xE0 << 56) | (1 << 54) | (7 << 47) | (1 << 38) | (rb << 20) | PT | (ra << 8) | rd
}

/// A fragment stage: location 0 perspective, location 1 flat, location 2 screen linear; one colour target.
fn stage(code: &[u64]) -> Vec<u8> {
    let mut h = [0u32; 20];
    h[0] = 2 | (3 << 5) | (5 << 10) | (1 << 14);
    h[6] = 0b10_10_10_10 | (0b01_01_01_01 << 8) | (0b11_11_11_11 << 16);
    h[18] = 0xF;
    let mut out = vec![0u8; 0x30];
    out[..4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    for w in h {
        out.extend_from_slice(&w.to_le_bytes());
    }
    for group in code.chunks(3) {
        out.extend_from_slice(&0u64.to_le_bytes());
        for i in 0..3 {
            out.extend_from_slice(&group.get(i).copied().unwrap_or(0).to_le_bytes());
        }
    }
    out.resize(out.len() + 0x80, 0);
    out
}

fn code() -> [u64; 4] {
    [mov32i(2, 0x84), mov32i(3, 0x3f80_0000), ipa_idx_mul(0, 2, 3), exit()]
}

#[test]
fn msl_declares_the_headers_inputs_and_indexes_them() {
    let m = translate_stage_to(&stage(&code()), 1, -1, None, &Target::Msl("main0".into())).expect("translates").msl;
    assert!(m.contains("float4 loc0 [[user(locn0)]];"), "{m}");
    assert!(m.contains("float4 loc1 [[user(locn1), flat]];"), "{m}");
    assert!(m.contains("float4 loc2 [[user(locn2), center_no_perspective]];"), "{m}");
    assert!(!m.contains("loc3"), "{m}");
    assert!(m.contains("in_attrs[0] = in.loc0 * gl_FragCoord.w;"), "{m}");
    assert!(m.contains("in_attrs[1] = in.loc1;"), "{m}");
    assert!(m.contains("in_attrs[2] = in.loc2;"), "{m}");
    assert!(m.contains("float4 gl_FragCoord [[position]]"), "{m}");
}

#[test]
fn spirv_still_translates() {
    let p = translate_stage_to(&stage(&code()), 1, -1, None, &Target::Spirv).expect("translates");
    assert!(!p.binary_code.is_empty());
}
