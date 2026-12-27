#version 450
// The clear value, its words' bits as int, for whichever target the pipeline writes.

layout(push_constant) uniform Params {
    uvec4 color;
    float depth;
} pc;

layout(location = 0) out ivec4 o0;
layout(location = 1) out ivec4 o1;
layout(location = 2) out ivec4 o2;
layout(location = 3) out ivec4 o3;
layout(location = 4) out ivec4 o4;
layout(location = 5) out ivec4 o5;
layout(location = 6) out ivec4 o6;
layout(location = 7) out ivec4 o7;

void main() {
    ivec4 c = ivec4(pc.color);
    o0 = c;
    o1 = c;
    o2 = c;
    o3 = c;
    o4 = c;
    o5 = c;
    o6 = c;
    o7 = c;
}
