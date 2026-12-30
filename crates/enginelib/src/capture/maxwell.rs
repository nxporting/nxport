// A few Maxwell instructions and shader headers, enough for the synthetic capture scenarios' shaders. The encodings are
// sass2spv's decoder tables (from Ryujinx's); a shader binary is laid out as the game's are: a 0x30-byte preamble
// (magic 0x12345678), the 0x50-byte shader program header, then the code in groups of a scheduling word and three
// instructions.

const RZ: u64 = 255;
/// Predicate PT (always) in the instruction predicate field.
const PT: u64 = 7 << 16;

/// Generic attribute N's offset in the attribute space (vertex inputs and outputs, fragment inputs).
pub const fn attr(n: u64) -> u64 {
    0x80 + n * 0x10
}
/// The position output.
pub const POSITION: u64 = 0x70;
/// The vertex index input.
pub const VERTEX_ID: u64 = 0x2FC;
/// The register that reads zero.
pub const ZERO: u64 = RZ;

/// ALD.{32,64,96,128} Rd, a[offset]: loads `words` consecutive input attribute words into Rd..
pub fn ald(rd: u64, offset: u64, words: u64) -> u64 {
    (0x1DFB << 51) | ((words - 1) << 47) | (RZ << 39) | (offset << 20) | PT | (RZ << 8) | rd
}

/// AST.{32,64,96,128} a[offset], Rs: stores `words` consecutive registers from Rs to output attributes.
pub fn ast(offset: u64, rs: u64, words: u64) -> u64 {
    (0x1DFE << 51) | ((words - 1) << 47) | (RZ << 39) | (offset << 20) | PT | (RZ << 8) | rs
}

/// ALD Rd, a[offset][Rv]: of vertex Rv of a geometry stage's input primitive.
pub fn ald_of(rd: u64, offset: u64, rv: u64, words: u64) -> u64 {
    (ald(rd, offset, words) & !(RZ << 39)) | (rv << 39)
}

/// OUT.EMIT / OUT.EMIT_THEN_CUT: a geometry stage's vertex from the outputs stored; `cut`: its strip ends with it.
pub fn out_emit(cut: bool) -> u64 {
    (0b11111011111000 << 50) | ((1 | (cut as u64) << 1) << 39) | (RZ << 20) | PT | (RZ << 8) | RZ
}

/// IPA.PASS Rd, a[offset]: an interpolated fragment input (as the header's imap interpolates it).
pub fn ipa(rd: u64, offset: u64) -> u64 {
    (0xE0 << 56) | (7 << 47) | (RZ << 39) | (offset << 28) | (RZ << 20) | PT | (RZ << 8) | rd
}

/// MOV32I Rd, imm.
pub fn mov32i(rd: u64, imm: u32) -> u64 {
    (0x010 << 52) | ((imm as u64) << 20) | (0xF << 12) | PT | rd
}

/// MOV32I Rd, f: a float constant.
pub fn movf(rd: u64, f: f32) -> u64 {
    mov32i(rd, f.to_bits())
}

/// TEXS Rd, Ra, Rb, tex[handle]: a 2D sample at (Ra, Rb), RGBA into Rd, Rd+1 and Rd2, Rd2+1. `handle` is the texture
/// handle's word offset in the bound texture bank (slot k: 8 + 2k).
pub fn texs_2d(rd: u64, rd2: u64, ra: u64, rb: u64, handle: u64) -> u64 {
    // Target 1 (2D), write mask 4 (RGBA with Rd2).
    (0b1101100 << 57) | (1 << 53) | (4 << 50) | (handle << 36) | (rd2 << 28) | (rb << 20) | PT | (ra << 8) | rd
}

/// TLDS Rd, Rd2, Ra, tex[handle]: a 1D texel fetch at the integer in Ra, level 0, RGBA into Rd, Rd+1 and Rd2, Rd2+1.
pub fn tlds_1d(rd: u64, rd2: u64, ra: u64, handle: u64) -> u64 {
    (0b1101101 << 57) | (4 << 50) | (handle << 36) | (rd2 << 28) | (RZ << 20) | PT | (ra << 8) | rd
}

/// I2F.F32.U32 Rd, Rb.
pub fn u2f(rd: u64, rb: u64) -> u64 {
    (0b0101110010111 << 51) | (rb << 20) | PT | (2 << 10) | (2 << 8) | rd
}

/// Load / store sizes (LsSize): 32 and 64 bits.
pub const B32: u64 = 4;
pub const B64: u64 = 5;

/// LDC Rd, c[slot][offset]: `size` bits of a constant buffer (B64 fills Rd, Rd+1).
pub fn ldc(rd: u64, slot: u64, offset: u64, size: u64) -> u64 {
    (0b1110111110010 << 51) | (size << 48) | (slot << 36) | (offset << 20) | PT | (RZ << 8) | rd
}

/// LDG.E Rd, [Ra + imm]: a global load through the 64-bit address in Ra, Ra+1.
pub fn ldg(rd: u64, ra: u64, imm: u64, size: u64) -> u64 {
    (0b1110111011010 << 51) | (size << 48) | (1 << 45) | (imm << 20) | PT | (ra << 8) | rd
}

/// STG.E [Ra + imm], Rs: a global store through the 64-bit address in Ra, Ra+1.
pub fn stg(rs: u64, ra: u64, imm: u64, size: u64) -> u64 {
    (0b1110111011011 << 51) | (size << 48) | (1 << 45) | (imm << 20) | PT | (ra << 8) | rs
}

/// ISCADD Rd, Ra, Rb, shift: (Ra << shift) + Rb.
pub fn iscadd(rd: u64, ra: u64, rb: u64, shift: u64) -> u64 {
    (0x5C18 << 48) | (shift << 39) | (rb << 20) | PT | (ra << 8) | rd
}

/// Rd, Rd+1 = Ra, Ra+1 + Rb (unsigned): IADD.CC, then IADD.X with RZ.
pub fn iadd_wide(rd: u64, ra: u64, rb: u64) -> [u64; 2] {
    let iadd = |rd: u64, ra: u64, rb: u64| (0x5C10 << 48) | (rb << 20) | PT | (ra << 8) | rd;
    [iadd(rd, ra, rb) | (1 << 47), iadd(rd + 1, ra + 1, RZ) | (1 << 43)]
}

/// The driver cbuf offset of storage buffer `i`'s descriptor for graphics stage `stage` (vertex 0, fragment 4): the
/// address the shader loads to reach the buffer, as NVN's compiler emits it.
pub const fn sb_desc(stage: u64, i: u64) -> u64 {
    0x110 + 0x100 * stage + 0x10 * i
}

/// EXIT.
pub fn exit() -> u64 {
    (0xE30 << 52) | PT | 0xF
}

/// Special registers read by S2R.
pub const SR_TID_X: u64 = 0x21;
pub const SR_TID_Y: u64 = 0x22;

/// S2R Rd, SR.
pub fn s2r(rd: u64, sreg: u64) -> u64 {
    (0x1E19 << 51) | (sreg << 20) | PT | rd
}

/// FMUL32I Rd, Ra, f.
pub fn fmul32i(rd: u64, ra: u64, f: f32) -> u64 {
    (0x1E << 56) | ((f.to_bits() as u64) << 20) | PT | (ra << 8) | rd
}

/// Atomic operations of SUATOM.
pub const ATOM_ADD: u64 = 0;
pub const ATOM_MIN: u64 = 1;
pub const ATOM_MAX: u64 = 2;
pub const ATOM_INC: u64 = 3;
pub const ATOM_DEC: u64 = 4;
pub const ATOM_AND: u64 = 5;
pub const ATOM_OR: u64 = 6;
pub const ATOM_XOR: u64 = 7;
pub const ATOM_EXCH: u64 = 8;

/// The first image unit's handle index in the bound texture bank: image unit k is at `IMAGE_HANDLE + 2k`.
pub const IMAGE_HANDLE: u64 = 0x48;
const DIM_2D: u64 = 3;
/// SUATOM.<op>.D (32-bit, the image's own format) Rd, [image(Ra, Ra+1)], Rb: the old value into Rd.
pub fn suatom_2d(op: u64, rd: u64, ra: u64, rb: u64, handle: u64) -> u64 {
    (0xEA << 56) | (6 << 51) | (handle << 36) | (DIM_2D << 33) | (op << 29) | (rb << 20) | PT | (ra << 8) | rd
}

/// SUATOM.CAS.D Rd, [image(Ra, Ra+1)], Rb (comparator), Rb+1 (new value): the old value into Rd.
pub fn suatom_cas_2d(rd: u64, ra: u64, rb: u64, handle: u64) -> u64 {
    (0xEA << 56) | (3 << 54) | (6 << 51) | (handle << 36) | (DIM_2D << 33) | (7 << 30) | (rb << 20) | PT | (ra << 8) | rd
}

/// ATOMS.<op> Rd, [Ra], Rb (32-bit, shared memory): the old value into Rd.
pub fn atoms(op: u64, rd: u64, ra: u64, rb: u64) -> u64 {
    (0xEC << 56) | (op << 52) | (rb << 20) | PT | (ra << 8) | rd
}

/// SUST.P.2D image(Ra, Ra+1) = Rs.. (the components of `mask`, one register each).
pub fn sust_2d(rs: u64, ra: u64, mask: u64, handle: u64) -> u64 {
    (0x1D65 << 51) | (handle << 36) | (DIM_2D << 33) | (mask << 20) | PT | (ra << 8) | rs
}

const DIM_BUFFER: u64 = 1;

/// SUST.P.BUFFER image(Ra) = Rs.. (the components of `mask`, one register each).
pub fn sust_buffer(rs: u64, ra: u64, mask: u64, handle: u64) -> u64 {
    (0x1D65 << 51) | (handle << 36) | (DIM_BUFFER << 33) | (mask << 20) | PT | (ra << 8) | rs
}

/// SULD.P.BUFFER Rd.. = image(Ra) (the components of `mask`, one register each).
pub fn suld_buffer(rd: u64, ra: u64, mask: u64, handle: u64) -> u64 {
    (0b11101011000010 << 50) | (handle << 36) | (DIM_BUFFER << 33) | (mask << 20) | PT | (ra << 8) | rd
}

/// SUATOM.<op>.D (32-bit, the image's own format) Rd, [image(Ra)], Rb on a buffer image: the old value into Rd.
pub fn suatom_buffer(op: u64, rd: u64, ra: u64, rb: u64, handle: u64) -> u64 {
    (0xEA << 56) | (6 << 51) | (handle << 36) | (DIM_BUFFER << 33) | (op << 29) | (rb << 20) | PT | (ra << 8) | rd
}

/// A compute shader binary: the 0x100-byte header, then the code.
pub fn compute(code: &[u64]) -> Vec<u8> {
    let mut out = vec![0u8; 0x100];
    out[..4].copy_from_slice(&0x1234_5679u32.to_le_bytes());
    out.extend_from_slice(&binary(&[0; 20], code)[0x30 + 80..]);
    out
}

/// The control section of a compute program with workgroups of `local` invocations.
pub fn compute_control(local: [u32; 3]) -> Vec<u8> {
    let mut out = vec![0u8; 0x800];
    let mut put = |at: usize, v: u32| out[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(0, 0x9876_1234);
    put(0x20, 0x800);
    for (i, l) in local.iter().enumerate() {
        put(0x748 + 4 * i, *l);
    }
    out
}

/// Discards the fragment.
pub fn kil() -> u64 {
    (0xE33 << 52) | PT | 0xF
}

/// Fragment input interpolation (header imap) per component: 2 bits each.
pub const IMAP_PERSPECTIVE: u8 = 0b10_10_10_10;
/// Flat: the provoking vertex's value.
pub const IMAP_CONSTANT: u8 = 0b01_01_01_01;

/// A vertex shader binary from its code.
pub fn vertex(code: &[u64]) -> Vec<u8> {
    let mut h = [0u32; 20];
    h[0] = 1 | (3 << 5) | (1 << 10);
    binary(&h, code)
}

/// A geometry shader binary from its code: triangle strips of at most `vertices` vertices in all, run once per primitive.
pub fn geometry(code: &[u64], vertices: u32) -> Vec<u8> {
    const TRIANGLE_STRIP: u32 = 7;
    let mut h = [0u32; 20];
    h[0] = 1 | (3 << 5) | (4 << 10);
    h[2] = 1 << 24;
    h[3] = TRIANGLE_STRIP << 24;
    h[4] = vertices;
    binary(&h, code)
}

/// A fragment shader binary: generic inputs `inputs` interpolated as `imap`, color targets per bit of `targets` (four
/// components each) written from R0.. at EXIT.
pub fn fragment(code: &[u64], inputs: &[(usize, u8)], targets: u32) -> Vec<u8> {
    let mut h = [0u32; 20];
    h[0] = 2 | (3 << 5) | (5 << 10) | (1 << 14);
    for &(i, imap) in inputs {
        h[6 + i / 4] |= (imap as u32) << ((i % 4) * 8);
    }
    h[18] = targets;
    binary(&h, code)
}

fn binary(header: &[u32; 20], code: &[u64]) -> Vec<u8> {
    let mut out = vec![0u8; 0x30];
    out[..4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    for w in header {
        out.extend_from_slice(&w.to_le_bytes());
    }
    for group in code.chunks(3) {
        out.extend_from_slice(&0u64.to_le_bytes());
        for i in 0..3 {
            out.extend_from_slice(&group.get(i).copied().unwrap_or(0).to_le_bytes());
        }
    }
    // Room past the end: the decoder may read the next group.
    out.resize(out.len() + 0x80, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msl(bin: &[u8], hint: i32) -> String {
        let target = sass2spv::Target::Msl("main0".into());
        sass2spv::translate_stage_to(bin, hint, -1, None, &target).expect("translates").msl
    }

    #[test]
    fn passthrough_vertex() {
        let v = vertex(&[ald(0, attr(0), 4), ald(4, attr(1), 4), ast(POSITION, 0, 4), ast(attr(0), 4, 4), exit()]);
        let m = msl(&v, 2);
        println!("{m}");
        assert!(m.contains("vertex"), "{m}");
        assert!(m.contains("[[position"), "{m}");
        assert!(m.contains("[[attribute(1)]]"), "{m}");
    }

    #[test]
    fn varying_fragment() {
        let f = fragment(&[ipa(0, attr(0)), ipa(1, attr(0) + 4), ipa(2, attr(0) + 8), ipa(3, attr(0) + 12), exit()], &[(0, IMAP_PERSPECTIVE)], 0xF);
        let m = msl(&f, 1);
        println!("{m}");
        assert!(m.contains("fragment"), "{m}");
        assert!(m.contains("[[color(0)]]"), "{m}");
    }

    #[test]
    fn storage_store_and_load() {
        // Vertex: store 1.0 into storage buffer 0; fragment: read it back as red.
        let v = vertex(&[ldc(2, 0, sb_desc(0, 0), B64), movf(0, 1.0), stg(0, 2, 0, B32), ast(POSITION, 4, 4), exit()]);
        let m = msl(&v, 2);
        println!("{m}");
        assert!(m.contains("device"), "{m}");
        let f = fragment(&[ldc(2, 0, sb_desc(4, 0), B64), ldg(0, 2, 0, B32), movf(1, 0.0), movf(2, 0.0), movf(3, 1.0), exit()], &[], 0xF);
        let m = msl(&f, 1);
        println!("{m}");
        assert!(m.contains("device") || m.contains("_s0"), "{m}");
    }


    fn compute_msl(code: &[u64]) -> String {
        let target = sass2spv::Target::Msl("main0".into());
        sass2spv::translate_stage_to(&compute(code), 3, -1, Some([8, 1, 1, 0]), &target).expect("translates").msl
    }

    #[test]
    fn image_atomics_in_a_compute_stage() {
        let image = IMAGE_HANDLE;
        for (op, call) in [
            (ATOM_ADD, "atomic_fetch_add"),
            (ATOM_MIN, "atomic_fetch_min"),
            (ATOM_MAX, "atomic_fetch_max"),
            (ATOM_AND, "atomic_fetch_and"),
            (ATOM_OR, "atomic_fetch_or"),
            (ATOM_XOR, "atomic_fetch_xor"),
            (ATOM_EXCH, "atomic_exchange"),
        ] {
            let m = compute_msl(&[s2r(0, SR_TID_X), mov32i(1, 3), mov32i(2, 5), suatom_2d(op, 3, 0, 2, image), u2f(4, 3), fmul32i(4, 4, 0.03125), sust_2d(4, 0, 1, image + 2), exit()]);
            assert!(m.contains("texture2d<int, access::read_write>"), "{m}");
            assert!(m.contains(&format!(".{call}(")), "{m}");
        }
        let m = compute_msl(&[s2r(0, SR_TID_X), mov32i(1, 3), mov32i(2, 6), mov32i(3, 30), suatom_cas_2d(4, 0, 2, image), exit()]);
        assert!(m.contains("atomic_compare_exchange_weak"), "{m}");
    }

    #[test]
    fn wrapping_increment_and_decrement() {
        let image = IMAGE_HANDLE;
        for op in [ATOM_INC, ATOM_DEC] {
            let code = [s2r(0, SR_TID_X), mov32i(1, 3), mov32i(2, 9), suatom_2d(op, 3, 0, 2, image), exit()];
            let m = compute_msl(&code);
            assert!(m.contains("atomic_compare_exchange_weak"), "{m}");
            // Adding zero is the loop's read of the value; nothing else is added outside the exchange.
            assert!(m.lines().filter(|l| l.contains("atomic_fetch_add")).all(|l| l.contains("int4(0)")), "{m}");
            assert!(!m.contains("atomic_fetch_sub"), "{m}");
            // The loop keeps retrying while the exchange saw another value, and the limit is compared unsigned.
            assert!(m.contains("do {") || m.contains("while"), "{m}");
            let spv = sass2spv::translate_stage_to(&compute(&code), 3, -1, Some([8, 1, 1, 0]), &sass2spv::Target::Spirv).expect("translates").binary_code;
            let has = |opcode: u32| spv.chunks_exact(4).skip(5).any(|w| u32::from_le_bytes(w.try_into().unwrap()) & 0xFFFF == opcode);
            assert!(has(230), "OpAtomicCompareExchange"); // 230
            assert!(!has(232) && !has(233), "no plain increment / decrement");
            let shared = compute_msl(&[s2r(0, SR_TID_X), mov32i(2, 9), atoms(op, 3, 0, 2), exit()]);
            assert!(shared.contains("compare_exchange"), "{shared}");
        }
    }

    #[test]
    fn constant_fragment() {
        let f = fragment(&[movf(0, 1.0), movf(1, 0.5), movf(2, 0.25), movf(3, 1.0), exit()], &[], 0xF);
        let m = msl(&f, 1);
        println!("{m}");
        assert!(m.contains(&format!("{}u", 0.5f32.to_bits())), "{m}");
    }
}
