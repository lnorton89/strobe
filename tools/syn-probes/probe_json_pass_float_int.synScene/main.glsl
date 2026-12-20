// Strobe probe: 0.5 grey if the pass keeps 2.0, 0.25 if it clamps. Original work, MIT.
vec4 renderMain(void) {
    if (PASSINDEX == 0) {
        return vec4(2.0, 2.0, 2.0, 1.0);
    }
    vec3 stored = texture(buf, vec2(0.5)).rgb;
    return vec4(stored * 0.25, 1.0);
}
