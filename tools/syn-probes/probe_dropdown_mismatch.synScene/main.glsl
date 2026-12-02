// Strobe probe: shows a dropdown's value as grey value / 4. Original work, MIT.
vec4 renderMain(void) {
    float v = float(pick);
    bool known = abs(v - 1.0) < 0.01 || abs(v - 2.0) < 0.01;
    vec3 c = known ? vec3(v / 4.0) : vec3(1.0, 0.0, 1.0);
    // The raw value as a bar along the bottom, 0..4 across the width.
    vec2 uv = gl_FragCoord.xy / RENDERSIZE;
    if (uv.y < 0.1) c = uv.x * 4.0 < v ? vec3(1.0) : vec3(0.0);
    return vec4(c, 1.0);
}
