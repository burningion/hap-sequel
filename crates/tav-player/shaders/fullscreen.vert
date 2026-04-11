#version 450

// Three-vertex triangle that covers the screen, no vertex buffer needed.
// UV (0,0) at top-left, (1,1) at bottom-right.
layout(location = 0) out vec2 v_uv;

void main() {
    v_uv = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2);
    gl_Position = vec4(v_uv * 2.0 - 1.0, 0.0, 1.0);
}
