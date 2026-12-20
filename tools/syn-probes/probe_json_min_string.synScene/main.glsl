// Strobe probe: green at the slider's level. Original work, MIT.
vec4 renderMain(void) {
    return vec4(0.0, clamp(level, 0.0, 1.0), 0.0, 1.0);
}
