#version 450
// The clear value, its words' bits as uint, for whichever target the pipeline writes.

layout(push_constant) uniform Params {
    uvec4 color;
    float depth;
} pc;

layout(location = 0) out uvec4 o0;
layout(location = 1) out uvec4 o1;
layout(location = 2) out uvec4 o2;
layout(location = 3) out uvec4 o3;
layout(location = 4) out uvec4 o4;
layout(location = 5) out uvec4 o5;
layout(location = 6) out uvec4 o6;
layout(location = 7) out uvec4 o7;

void main() {
    uvec4 c = pc.color;
    o0 = c;
    o1 = c;
    o2 = c;
    o3 = c;
    o4 = c;
    o5 = c;
    o6 = c;
    o7 = c;
}
