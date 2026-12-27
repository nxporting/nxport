#version 450
// nvnCommandBufferDrawTexture: the destination rectangle, with the source rectangle's texels at its corners.

layout(push_constant) uniform Params {
    // Window pixels (x0, y0, x1, y1); texels, likewise; the target's size.
    vec4 dst;
    vec4 src;
    vec2 target;
} pc;

layout(location = 0) out vec2 at;

void main() {
    vec2 t = vec2(float(gl_VertexIndex & 1), float(gl_VertexIndex >> 1));
    at = mix(pc.src.xy, pc.src.zw, t);
    gl_Position = vec4(mix(pc.dst.xy, pc.dst.zw, t) / pc.target * 2.0 - 1.0, 0.0, 1.0);
}
