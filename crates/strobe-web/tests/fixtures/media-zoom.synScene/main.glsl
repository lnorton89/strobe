// Tiles the scene's MEDIA picture: the repeat count only shows when a
// picture is there to repeat (D840).
vec4 renderMain(void) {
    vec2 uv = fract(_uv * 3.0);
    return vec4(texture(syn_Media, uv).rgb, 1.0);
}
