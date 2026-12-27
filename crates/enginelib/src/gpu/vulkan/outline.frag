#version 450
// The outline of what the editor has selected, over the presented picture: a texel of the world's view is the
// selected one's where its own draws left a depth there (sel, drawn into a depth of their own) and that depth is the one
// the world's depth target holds (world): it is what is seen there. The outline is the texels it is not drawn in at all
// within a reach of those (what stands in front of it gets no line), as the Metal backend paints it.

layout(set = 0, binding = 0) uniform texture2D sel;
layout(set = 0, binding = 1) uniform texture2D world;
layout(set = 0, binding = 2) uniform sampler point;

layout(push_constant) uniform Params {
    // Where the picture is in the target (x, y, width, height, pixels), and the world's view in its depth target
    // (x, y, width, height, texels).
    vec4 picture;
    vec4 view;
    vec4 color;
    // The value sel was cleared to; 1 when the depth target's rows run bottom-up; the outline's width (whole texels).
    float far;
    float flip;
    float reach;
    float pad;
} pc;

layout(location = 0) out vec4 o;

ivec2 texel(vec2 t) {
    ivec2 lo = ivec2(pc.view.xy);
    ivec2 hi = ivec2(pc.view.xy + pc.view.zw) - ivec2(1);
    return clamp(ivec2(floor(t)), lo, hi);
}

bool drawn(vec2 t) {
    return texelFetch(sampler2D(sel, point), texel(t), 0).r != pc.far;
}

bool seen(vec2 t) {
    ivec2 i = texel(t);
    float s = texelFetch(sampler2D(sel, point), i, 0).r;
    return s != pc.far && s == texelFetch(sampler2D(world, point), i, 0).r;
}

void main() {
    vec2 uv = (gl_FragCoord.xy - pc.picture.xy) / pc.picture.zw;
    if (uv.x < 0.0 || uv.y < 0.0 || uv.x >= 1.0 || uv.y >= 1.0) {
        discard;
    }
    if (pc.flip > 0.5) {
        uv.y = 1.0 - uv.y;
    }
    vec2 t = pc.view.xy + uv * pc.view.zw;
    if (drawn(t)) {
        discard;
    }
    int r = int(pc.reach);
    bool on = false;
    for (int y = -r; y <= r && !on; y++) {
        for (int x = -r; x <= r && !on; x++) {
            on = x * x + y * y <= r * r && seen(t + vec2(x, y));
        }
    }
    if (!on) {
        discard;
    }
    o = pc.color;
}
