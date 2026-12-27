// Flat fragment inputs: their value is the primitive's provoking vertex's, which hosts choose differently.

/// Whether a specialized fragment stage has flat inputs (`[[user(locnN), flat, function_constant(..)]]`).
pub fn has_flat_inputs(msl: &str) -> bool {
    msl.match_indices("[[user(locn").any(|(i, _)| {
        let attribute = msl[i..].split("]]").next().unwrap_or("");
        attribute.split(',').any(|part| part.trim() == "flat")
    })
}

#[cfg(test)]
mod tests {
    use super::has_flat_inputs;

    #[test]
    fn finds_flat_inputs() {
        assert!(has_flat_inputs("    float4 loc3 [[user(locn3), flat, function_constant(in3_present)]];"));
        assert!(has_flat_inputs("    float4 loc3 [[user(locn3), flat]];"));
        assert!(!has_flat_inputs("    float4 loc0 [[user(locn0), function_constant(in0_present)]];\n    uint tk_iid [[user(tkiid), flat]];"));
        assert!(!has_flat_inputs("    float4 loc0 [[user(locn0), center_no_perspective, function_constant(in0_present)]];"));
    }
}
