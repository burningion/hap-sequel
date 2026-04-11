#version 450

layout(location = 0) in vec2 v_uv;
layout(location = 0) out vec4 frag_color;

layout(set = 0, binding = 0) uniform sampler2D u_tex;

void main() {
    frag_color = texture(u_tex, v_uv);
}
