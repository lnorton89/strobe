// Strobe probe scene: a strip chart of per-frame values for reading back
// from a window capture (tools/syn-probes/README.md). Original work, MIT.
//
// Pass 0 keeps a 256 x 10 history in `hist`: each frame every column takes
// its right neighbour and the last column takes this frame's values, unless
// `freeze` is on. The final pass draws row r as band r from the top and
// column c across x, nearest, so each frame is one column. Magenta marks a
// value that is not defined.

const int COLS = 256;
const int ROWS = 10;

vec3 rowValue(int r) {
    float v = 0.0;
    if (r == 0) v = hard;
    else if (r == 1) v = s0;
    else if (r == 2) v = s1;
    else if (r == 3) v = s2;
    else if (r == 4) v = s3;
    else if (r == 5) v = t0;
    else if (r == 6) v = t1;
    else if (r == 7) v = fract(TIME);
    else if (r == 8) v = fract(TIME / 16.0);
    else v = 1.0;
    return vec3(v);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) {
        ivec2 p = ivec2(gl_FragCoord.xy);
        if (freeze > 0.5) {
            return texelFetch(hist, p, 0);
        }
        if (p.x < COLS - 1) {
            return texelFetch(hist, p + ivec2(1, 0), 0);
        }
        return vec4(rowValue(p.y), 1.0);
    }
    vec2 uv = gl_FragCoord.xy / RENDERSIZE;
    float fr = (1.0 - uv.y) * float(ROWS);
    int band = clamp(int(floor(fr)), 0, ROWS - 1);
    int col = clamp(int(floor(uv.x * float(COLS))), 0, COLS - 1);
    vec3 c = texelFetch(hist, ivec2(col, band), 0).rgb;
    // A thin black rule between bands, for the eye; the reader samples
    // band centres.
    float edge = abs(fract(fr) - 0.5);
    c *= step(edge, 0.47);
    return vec4(c, 1.0);
}
