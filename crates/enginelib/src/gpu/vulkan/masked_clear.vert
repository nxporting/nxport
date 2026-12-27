#version 450
// A triangle over the whole target, at the depth a clear writes.

layout(push_constant) uniform Params {
    uvec4 color;
    float depth;
} pc;

void main() {
    vec2 p = vec2(float((gl_VertexIndex << 1) & 2), float(gl_VertexIndex & 2));
    gl_Position = vec4(p * 2.0 - 1.0, pc.depth, 1.0);
}
