// SOURCE_HASH: FNV-1a 64 over this crate's sources (comments and line ends ignored, as sass2spv's), so caches of the
// shaders it specializes know when it changed.

include!("../sass2spv/src/source_text.rs");

fn visit(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            visit(&p, files);
        } else if p.extension().is_some_and(|x| x == "rs" || x == "metal") {
            files.push(p);
        }
    }
}

fn main() {
    let mut files = Vec::new();
    visit(std::path::Path::new("src"), &mut files);
    files.sort();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for f in &files {
        let path = f.to_string_lossy().replace('\\', "/");
        let raw = std::fs::read(f).unwrap();
        let text = if f.extension().is_some_and(|x| x == "rs") { code_only(&raw) } else { raw };
        for b in path.bytes().chain(text) {
            h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    println!("cargo:rustc-env=METALSHADERLIB_SOURCE_HASH={h:016x}");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=../sass2spv/src/source_text.rs");
}
