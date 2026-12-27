#version 450
// The outline of what the editor has selected, over the presented picture: its silhouette, at its own depth. The
// selected one's draws are repeated into a depth of their own (sel); the outline is the texels next to those it covers,
// where it does not, and stands at the depth of the covered neighbour: what the world's depth target (world) holds nearer
// there hides it, as it hides the selected one itself. Where the selected one goes on behind something in front, the
// texels there are its own and no outline is drawn across that.

layout(set = 0, binding = 0) uniform texture2D sel;
layout(set = 0, binding = 1) uniform texture2D world;
layout(set = 0, binding = 2) uniform sampler point;

layout(push_constant) uniform Params {
    // Where the picture is in the target (x, y, width, height, pixels), and the world's view in its depth target
    // (x, y, width, height, texels).
    vec4 picture;
    vec4 view;
    vec4 color;
    // The value sel was cleared to (the far value of the world's depth test); 1 when the depth target's rows run
    // bottom-up; how far a neighbour is (whole texels).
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

float sel_at(vec2 t) {
    return texelFetch(sampler2D(sel, point), texel(t), 0).r;
}

// Whether depth a is in front of depth b or at it, for the world's depth test (far 1: smaller is nearer).
bool not_behind(float a, float b) {
    return pc.far > 0.5 ? a <= b : a >= b;
}

// Whether the neighbour at n is the selected one's and stands in front of what the world shows at the outline texel.
bool edge(vec2 n, float shown) {
    float s = sel_at(n);
    return s != pc.far && not_behind(s, shown);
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
    if (sel_at(t) != pc.far) {
        discard;
    }
    float shown = texelFetch(sampler2D(world, point), texel(t), 0).r;
    int r = int(pc.reach);
    bool on = false;
    for (int y = -r; y <= r && !on; y++) {
        for (int x = -r; x <= r && !on; x++) {
            on = x * x + y * y <= r * r && edge(t + vec2(x, y), shown);
        }
    }
    if (!on) {
        discard;
    }
    o = pc.color;
}
