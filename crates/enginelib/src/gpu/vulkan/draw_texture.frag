#version 450
// nvnCommandBufferDrawTexture: level 0 of the texture, through its handle's sampler.

layout(set = 0, binding = 0) uniform texture2D tex;
layout(set = 0, binding = 1) uniform sampler smp;

layout(location = 0) in vec2 at;
layout(location = 0) out vec4 o;

void main() {
    o = textureLod(sampler2D(tex, smp), at / vec2(textureSize(sampler2D(tex, smp), 0)), 0.0);
}
