// NVN state no backend can draw. Each is reported once, with why, when a game uses it.

use std::sync::Mutex;

fn once(key: &'static str, msg: &str) {
    static SEEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut s = SEEN.lock().unwrap();
    if !s.contains(&key) {
        s.push(key);
        println!("[!] NVN: {msg}");
    }
}

/// Generically recorded commands (record_generic) with a use no backend draws.
pub(super) unsafe fn call(name: &str, a1: u64, a2: u64, a3: u64) {
    match name {
        "nvnCommandBufferSetViewportSwizzles" => {
            let (count, p) = (a2 as usize, a3 as *const i32);
            // The default selects x, y, z, w of the position unchanged.
            if !p.is_null() && (0..count.min(16) * 4).any(|i| *p.add(i) != [0, 2, 4, 6][i % 4]) {
                once(
                    "viewport-swizzle",
                    "viewport swizzles other than the default are not applied (Metal has no viewport swizzle; Vulkan has it only in an NVIDIA extension)",
                );
            }
        }
        "nvnCommandBufferSetConservativeRasterEnable" => {
            if a1 as u8 != 0 {
                once(
                    "conservative-raster",
                    "conservative rasterization is not applied (Metal has none; Vulkan's extension is not enabled by this engine)",
                );
            }
        }
        "nvnCommandBufferSetSubpixelPrecisionBias" => {
            if a1 as i32 != 0 || a2 as i32 != 0 {
                once("subpixel-bias", "subpixel precision bias is not applied (neither Metal nor Vulkan can change the rasterizer's precision)");
            }
        }
        "nvnCommandBufferBeginTransformFeedback" | "nvnCommandBufferDrawTransformFeedback" => {
            once(
                "transform-feedback",
                "transform feedback is not applied: nothing is captured, and draws that read a capture's vertex count draw nothing (Metal has no transform feedback; MoltenVK has no VK_EXT_transform_feedback)",
            );
        }
        // Decompresses depth for changed sample locations; neither backend keeps depth in a sample-location dependent form,
        // so there is nothing to resolve.
        "nvnCommandBufferResolveDepthBuffer" => {}
        "nvnCommandBufferBindCoverageModulationTable" => {
            once("coverage-modulation-table", "coverage modulation tables are not applied (neither backend has coverage modulation)");
        }
        _ => {}
    }
}

/// A blend state with an advanced mode (bits 36..42; 0 is none).
pub(crate) fn blend(bits: u64) {
    if (bits >> 36) & 0x3F != 0 {
        once(
            "advanced-blend",
            "advanced blend modes are not applied (Metal has none; Vulkan's VK_EXT_blend_operation_advanced is not enabled by this engine)",
        );
    }
}

/// A multisample state with coverage modulation (bits 13..16), coverage to colour (bit 16) or custom sample locations (bit 20).
pub(crate) fn multisample(bits: u64) {
    if (bits >> 13) & 7 != 0 {
        once("coverage-modulation", "coverage modulation is not applied (Metal and MoltenVK have none)");
    }
    if (bits >> 16) & 1 != 0 {
        once("coverage-to-color", "coverage to colour is not applied (Metal and MoltenVK have none)");
    }
    if (bits >> 20) & 1 != 0 {
        once("sample-locations", "custom sample locations are not applied (the backends use the standard locations)");
    }
}
