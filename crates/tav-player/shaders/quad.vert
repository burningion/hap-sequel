#version 450

// Six-vertex quad (two triangles), positioned by push constant NDC rect.
// UV output matches fullscreen.frag (location 0, [0..1] range).

layout(push_constant) uniform PushConstants {
    vec4 rect; // (x, y, width, height) in NDC
} pc;

layout(location = 0) out vec2 v_uv;

void main() {
    vec2 pos[6] = vec2[](
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0)
    );
    vec2 p = pos[gl_VertexIndex];
    v_uv = p;
    gl_Position = vec4(pc.rect.xy + p * pc.rect.zw, 0.0, 1.0);
}
