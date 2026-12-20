// Strobe probe: green if the toggle starts on, red if off. Original work, MIT.
vec4 renderMain(void) {
    return flag > 0.5 ? vec4(0.0, 1.0, 0.0, 1.0) : vec4(1.0, 0.0, 0.0, 1.0);
}
