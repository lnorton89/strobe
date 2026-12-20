// Strobe probe: grey at the picked value / 4, magenta otherwise. Original work, MIT.
vec4 renderMain(void) {
    float v = float(pick);
    bool known = abs(v - 1.0) < 0.01 || abs(v - 2.0) < 0.01 || abs(v - 4.0) < 0.01;
    return known ? vec4(vec3(v / 4.0), 1.0) : vec4(1.0, 0.0, 1.0, 1.0);
}
