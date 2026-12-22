// Cymatic Macro: water shaken into a standing wave under diffracted light,
// filmed in slow-motion macro.
//
// READING. The liquid is a glossy black mirror and almost all of the frame is
// that black. Colour is only ever light bent by the water's slope: where a
// ridge, a ring or a cell wall tilts into the key light it throws a thick,
// smooth, banded stroke that follows the ridge line, saturated and in spectral
// order (red outside, then orange, yellow, green, cyan, blue inside) and
// melting into soft blobs and round bokeh where the lens is out of focus. Crisp
// small white glints sit on the black and on droplets. The footage shows five
// looks, all of which are here, and `look` picks one or cycles them every few
// bars with a slow crossfade:
//   ripples  a field of horizontal ridges, thin sharp band, bokeh either side;
//   rings    concentric rainbow rings round a dark well, seen from above;
//   cells    a honeycomb of rainbow-filled cells with dark seams;
//   bands    light flooding the frame in fat red and yellow bands, black islands;
//   streaks  tall vertical rainbow streaks over a row of small glints.
// A droplet (the `splash` bang) rises on a stalk as a glass sphere with a sharp
// specular and a bright rim, and its rings spread round the foot.
// Stroke measure: 0.02-0.06 frame heights across a ripple stroke, 0.05-0.1 for a
// band. Palette by area: black 60-80% in the ripple and ring looks, red and
// yellow ahead of green, cyan and blue; cells and bands are mostly colour.
//
// ARCHETYPE. Field, shaded as a surface: ripples, rings, cells and streaks are
// analytic heightfields (cosine wave trains plus stretched noise, radial rings,
// Voronoi domes, stretched near-vertical trains) turned into a slope, and one
// `liquid` model shades them: black glossy
// liquid with a grey sheen from a reflected window and lamp, a Fresnel rim and
// sharp speculars, with the rainbow only in a narrow band of slope facing the key
// light, so it runs across each thin ridge band (`fringe`). Bands is a field mapped
// straight onto the ramp. Depth of field is analytic, with no
// blur taps:
// a blur radius from the focal band removes the fine wave trains and widens the
// ramp, and a sparse layer
// of discs gives crisp glints when sharp and bokeh when not. The droplet is a
// hand-placed hero in screen space.
//
// MOTION. The standing wave breathes and drifts like slow motion. Kicks push the
// wave phase clock, bass raises the crests, mids turn the pattern, highs
// sparkle the glints. The look clock counts beats.

const float TAU = 6.2831853;
const vec2 LIGHT = vec2(-0.447, 0.894);

float bangPulse(float counter) {
    float f = counter - floor(counter + 0.05);
    return f > 0.0 ? 1.0 - smoothstep(0.0, 0.95, f) : 0.0;
}

float stepDt(float prevTime) {
    float d = TIME - prevTime;
    return (d > 0.0 && d < 0.2) ? d : 1.0 / 60.0;
}

float kickLevel() {
    return clamp(syn_BassHits, 0.0, 1.0) * reactivity;
}

// Texel 0 - x: scene time, y: flow time, z: wave phase, w: pattern turn.
// Texel 1 - x: crown spring position, y: velocity, z: last bang pulse.
// Texel 2 - x: the look clock, in looks (one per `cycle` bars).
// Texels 3 to 6 - the ripples' four wave trains, the same for every pixel of a
// frame (D1151): xy: direction, z: pitch over k0, w: how high it stands now.
vec4 trainTexel(float fi, float ph, float turn) {
    float aC = 1.5708 + 1.0 * sin(fi * 2.399 + 0.5 + 0.15 * turn);
    float aH = turn * 0.2 + fi * 1.0471976;
    float a = mix(aC, aH, lattice);
    float wgt = mix(1.0 - 0.1 * fi, fi < 2.5 ? 1.0 : 0.0, lattice);
    float kk = 1.0 + (1.0 - lattice) * 0.4 * sin(fi * 2.7 + 0.8);
    float m = 0.55 + 0.45 * cos(ph * (1.0 + 0.21 * fi) + fi * 2.1);
    return vec4(cos(a), sin(a), kk, wgt * m);
}

vec4 clockPass() {
    vec4 prev0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 prev1 = texelFetch(clock, ivec2(1, 0), 0);
    vec4 prev2 = texelFetch(clock, ivec2(2, 0), 0);
    float kick = kickLevel();
    float mid = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    bool fresh = prev0.x <= 0.0;
    float dt = stepDt(prev0.x);
    float om = speed * (0.9 + 2.4 * kick);
    vec4 now0 = fresh ? vec4(TIME, TIME * speed, mod(TIME * speed * 0.9, TAU), 0.0)
                      : vec4(TIME, prev0.y + dt * speed,
                             mod(prev0.z + dt * om, TAU),
                             mod(prev0.w + dt * speed * (0.05 + 0.6 * mid), TAU));
    if (_xy.x < 1.0) { return now0; }
    if (_xy.x >= 3.0) { return trainTexel(floor(_xy.x) - 3.0, now0.z, now0.w); }
    if (_xy.x < 2.0) {
        if (fresh) { return vec4(0.0); }
        float bp = bangPulse(splash);
        float imp = max(bp - prev1.z, 0.0);
        float vel = prev1.y + imp * 4.0;
        vel += dt * (55.0 * (0.95 * bp - prev1.x) - 6.5 * vel);
        float pos = clamp(prev1.x + vel * dt, -0.2, 1.25);
        return vec4(pos, vel, bp, 0.0);
    }
    if (fresh) { return vec4(0.0); }
    float bpm = clamp(syn_BPM, 70.0, 180.0);
    return vec4(prev2.x + dt * bpm / 60.0 / (4.0 * max(cycle, 1.0)), 0.0, 0.0, 0.0);
}

mat2 rot(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
}

vec3 vnoiseD(vec2 x) {
    vec2 i = floor(x);
    vec2 f = x - i;
    vec2 u = f * f * (3.0 - 2.0 * f);
    vec2 du = 6.0 * f * (1.0 - f);
    float a = _hash12(i);
    float b = _hash12(i + vec2(1.0, 0.0));
    float c = _hash12(i + vec2(0.0, 1.0));
    float d = _hash12(i + vec2(1.0, 1.0));
    float k = a - b - c + d;
    return vec3(a + (b - a) * u.x + (c - a) * u.y + k * u.x * u.y,
                du * vec2(b - a + k * u.y, c - a + k * u.x));
}

float vnoise(vec2 x) {
    return vnoiseD(x).x;
}

float sdTaper(vec2 p, vec2 a, vec2 b, float w0, float w1) {
    vec2 pa = p - a;
    vec2 ba = b - a;
    float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-8), 0.0, 1.0);
    return length(pa - ba * h) - mix(w0, w1, h);
}

float smin(float a, float b, float k) {
    float h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

vec3 shoulder(vec3 c) {
    const float knee = 0.82;
    if (max(c.r, max(c.g, c.b)) < knee) { return c; }
    vec3 over = knee + (1.0 - knee) * (1.0 - exp(-(c - knee) / (1.0 - knee)));
    return mix(c, over, step(knee, c));
}

vec3 spectrum(float h) {
    return clamp(abs(fract(vec3(h) + vec3(0.0, 0.6666667, 0.3333333)) * 6.0 - 3.0) - 1.0, 0.0, 1.0);
}

// Rotates a colour round the grey axis (the `hue` control).
vec3 hueTurn(vec3 c, float a) {
    float ca = cos(a);
    float sa = sin(a);
    vec3 k = vec3(0.57735);
    return c * ca + cross(k, c) * sa + k * dot(k, c) * (1.0 - ca);
}

// The footage's fringe, black to black: deep red, red, orange, yellow, green,
// cyan, blue, then back down to dark violet. t runs 0..1 across one stroke.
// Pass 1 draws it once a frame into a strip, which the looks read (D1151).
const float RAMP = 1024.0;

vec3 fringeDrawn(float t) {
    vec3 c = vec3(0.0);
    c = mix(c, vec3(0.75, 0.0, 0.0), smoothstep(0.0, 0.07, t));
    c = mix(c, vec3(1.0, 0.1, 0.0), smoothstep(0.07, 0.2, t));
    c = mix(c, vec3(1.0, 0.62, 0.0), smoothstep(0.2, 0.29, t));
    c = mix(c, vec3(1.0, 0.95, 0.1), smoothstep(0.29, 0.38, t));
    c = mix(c, vec3(0.2, 0.95, 0.15), smoothstep(0.4, 0.46, t));
    c = mix(c, vec3(0.0, 0.88, 0.95), smoothstep(0.46, 0.54, t));
    c = mix(c, vec3(0.04, 0.25, 1.0), smoothstep(0.62, 0.74, t));
    c = mix(c, vec3(0.1, 0.0, 0.45), smoothstep(0.78, 0.9, t));
    c = mix(c, vec3(0.0), smoothstep(0.9, 1.0, t));
    return c;
}

// The strip's first texel is t = 0 and its last t = 1, both black, and it
// clamps, so a stroke is black outside 0..1.
vec3 fringe(float t) {
    return textureLod(ramp, vec2((t * (RAMP - 1.0) + 0.5) / RAMP, 0.5), 0.0).rgb;
}

// ------------------------------------------------------------- the lens

// Blur radius at p, in 0..1.9: zero in the focal band, growing away from it.
float cocAt(vec2 p) {
    return dof * 1.9 * smoothstep(0.05, 0.5, abs(p.y - focus)) / max(dof, 1.0);
}

// A sparse layer of discs on a jittered grid: small crisp glints when the lens
// is sharp, soft round bokeh when it is not. One lookup, so no seams.
vec3 discLayer(vec2 p, float cell, float r0, float coc, float seed, float dens, float high, float T) {
    vec2 id = floor(p / cell);
    vec2 f = p / cell - id;
    float h = _hash12(id + seed);
    if (h > dens) { return vec3(0.0); }
    vec2 c = vec2(0.32 + 0.36 * _hash12(id + seed + 1.7), 0.32 + 0.36 * _hash12(id + seed + 5.1));
    vec2 d = (f - c) * cell;
    d.x *= 0.7;
    float r = min(r0 * (0.6 + 0.8 * _hash12(id + seed + 9.0)) + coc * 0.016, 0.28 * cell);
    float soft = 0.12 + 0.3 * smoothstep(0.1, 1.2, coc);
    float ld = length(d) / r;
    float disc = (1.0 - smoothstep(1.0 - soft, 1.0, ld)) * (0.55 + 0.6 * smoothstep(0.55, 1.0 - soft * 0.5, ld) * smoothstep(0.3, 1.0, coc));
    float kind = _hash12(id + seed + 3.3);
    vec3 cl = mix(vec3(0.85, 0.88, 1.0), dome_color, 0.25);
    float tw = 0.6 + 0.4 * sin(T * (1.0 + 3.0 * h) + h * 30.0);
    float lvl = (kind < 0.45 ? 1.6 : 0.8) / (1.0 + coc * 0.5) * tw * (1.0 + high * 1.5 * step(0.6, kind));
    if (kind < 0.45) { lvl *= mix(1.0, 0.3, smoothstep(0.3, 1.2, coc)); }
    else { lvl *= smoothstep(0.25, 0.9, coc) * 0.7; }
    return cl * disc * lvl;
}

// ------------------------------------------------------------- ripples

// Six wave trains, near vertical so the ridges run sideways, each swelling and
// falling at its own rate. `lattice` moves them toward three trains at 60 deg.
// x: height, yz: gradient divided by k0. `att` is how much of the fine trains a
// lens blur of `sig` leaves.
vec3 trains(vec2 xin, float ph, float T, float turn, float k0, float sig, out float amp2) {
    vec3 n2 = vnoiseD(xin * 2.2 + 21.3);
    float pw = warp * 5.0 * (n2.x - 0.5);
    vec2 dpw = warp * 5.0 * n2.yz * 2.2 / k0;
    // Every train leans by the same small angle here: turn them together.
    float lean = 0.35 * (n2.x - 0.5) * (1.0 - lattice);
    float cl = cos(lean);
    float sl = sin(lean);
    vec2 across = vec2(cl * xin.x + sl * xin.y, cl * xin.y - sl * xin.x);
    float h = 0.0;
    vec2 g = vec2(0.0);
    float e2 = 0.0;
    for (int i = 0; i < 4; i++) {
        float fi = float(i);
        vec4 tr = texelFetch(clock, ivec2(3 + i, 0), 0);
        float kf = k0 * tr.z;
        float att = exp(-(kf * sig) * (kf * sig));
        float arg = kf * dot(tr.xy, across) + pw + fi * 1.7 + T * 0.05 * (fi - 1.5);
        float w = tr.w * att;
        h += w * cos(arg);
        g += -w * sin(arg) * (tr.z * tr.xy + vec2(cl * dpw.x + sl * dpw.y, cl * dpw.y - sl * dpw.x));
        e2 += w * w;
    }
    g = vec2(cl * g.x - sl * g.y, sl * g.x + cl * g.y);
    amp2 = e2;
    return vec3(h, g);
}

// Three octaves of value noise, stretched sideways, as a slope field: it breaks
// the wave trains' regularity into the footage's tangled, fragmentary ridges.
// Returns the gradient (xy) in units of the base frequency.
vec2 noiseGrad(vec2 x, float ph, float sig, float kb) {
    vec2 g = vec2(0.0);
    float a = 1.0;
    float fr = 1.0;
    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        vec2 q = x * fr * vec2(1.0, 1.7) + vec2(7.3 * fi, 3.1 * fi) + vec2(0.0, 0.13 * sin(ph + fi * 2.0)) + 40.0;
        vec3 n = vnoiseD(q);
        float att = exp(-pow(fr * kb * sig, 2.0));
        g += a * att * n.yz * vec2(1.0, 1.7);
        a *= 0.6;
        fr *= 2.1;
    }
    return g;
}

// Droplet domes on a jittered grid: one lookup, so seams cannot show. They
// bulge the surface into round ringed eyes. x: height, yz: gradient.
vec3 domeLayer(vec2 x, float ph, float cell, float r0, float rv, float seed, float prob) {
    vec2 id = floor(x / cell);
    vec2 f = x / cell - id;
    float hs = _hash12(id + seed);
    float on = step(1.0 - prob, hs) * droplets;
    if (on <= 0.0) { return vec3(0.0); }
    vec2 c = vec2(0.36 + 0.28 * _hash12(id + seed + 1.3), 0.36 + 0.28 * _hash12(id + seed + 8.8));
    vec2 dd = (f - c) * cell;
    float r = (r0 + rv * _hash12(id + seed + 5.5)) * cell;
    float e = exp(-dot(dd, dd) / (r * r));
    float a = on * (0.5 + 0.5 * cos(ph * 0.7 + hs * 6.0)) * 0.7 * (0.6 + 0.8 * _hash12(id + seed + 2.2));
    return vec3(a * e, -2.0 * a * e * dd / (r * r));
}

// ------------------------------------------------- the liquid surface

// Shared by ripples, rings and cells: black glossy liquid whose relief shows
// through a dim reflection of the room (a soft window and a hot lamp), a Fresnel
// rim and sharp speculars, with the diffraction over it: rainbow only where the
// slope toward the key light falls in a narrow band, the spectrum running across
// the band. g is the surface slope (about 1 on a steep flank), s0 where the band
// starts, bw its width in slope, lm its intensity.
vec3 liquid(vec2 g, float s0, float bw, float coc, float lm, float halo) {
    vec3 n = normalize(vec3(-g * 0.7, 1.0));
    vec3 r = vec3(2.0 * n.z * n.xy, 2.0 * n.z * n.z - 1.0);
    float soft = 0.04 + 0.16 * coc;
    vec2 wq = abs(r.xy - vec2(-0.3, 0.5)) - vec2(0.3, 0.14);
    float wnd = 1.0 - smoothstep(-soft, soft, max(wq.x, wq.y));
    vec2 lq = r.xy - vec2(0.42, 0.34);
    float lamp = exp(-dot(lq, lq) / (0.0012 + 0.02 * coc * coc));
    float fr = pow(1.0 - n.z, 2.0);
    vec3 col = vec3(0.01, 0.012, 0.018) + vec3(0.03, 0.032, 0.04) * smoothstep(-0.4, 0.9, r.y);
    col += vec3(0.4, 0.42, 0.48) * wnd * (0.3 + 0.7 * fr) * 0.5;
    col += vec3(0.5, 0.55, 0.65) * fr * 0.3;
    col += vec3(1.0, 0.98, 0.95) * lamp * 1.6 / (1.0 + coc * coc * 2.0);
    float t = (dot(g, LIGHT) - s0) / (bw * (1.0 + 1.3 * coc));
    // The stroke and its fainter echo, 1.25 further up the slope: they never
    // meet, so one lookup serves both.
    float echo = step(1.0, t);
    col += fringe(t - 1.25 * echo) * (1.0 - 0.3 * echo) * lm * 1.25;
    col += fringe(t * 0.3 + 0.1) * lm * 0.2 * glow * halo;
    col += vec3(1.0, 0.95, 0.85) * exp(-pow(t / 0.1, 2.0)) * 0.3 * min(lm, 1.0) / (1.0 + coc * 2.0);
    return col;
}

vec3 rippleLook(vec2 p, float T, float ph, float turn, float bass, float coc) {
    float k0 = TAU * pitch / 0.22;
    float sc = 1.0 + 1.4 * (p.y + 0.5);
    vec2 x = vec2(p.x * 0.55, p.y) * sc + vec2(T * 0.01, -T * 0.03);
    float e2;
    vec3 f = trains(x, ph, T, turn, k0, coc * 0.035, e2);
    float amp = amplitude * (0.8 + 0.5 * bass);
    float patch1 = smoothstep(0.3, 0.7, vnoise(x * vec2(0.5, 0.9) + 31.0));
    float nrm = amp * 1.7 / sqrt(0.5 + e2) * mix(0.7, 1.35, patch1);
    vec2 ng = noiseGrad(x * 4.2, ph, coc * 0.035, 4.2 * 1.5);
    vec3 dm = domeLayer(x, ph, 0.55, 0.16, 0.1, 3.7, 0.5) * exp(-pow(coc * 0.035 / 0.03, 2.0));
    vec2 g = 0.6 * f.yz * nrm + 1.35 * ng * amp + 0.12 * dm.yz * amp;
    float n1 = vnoise(x * 1.1 + 5.0);
    float s0 = mix(0.1, 0.8, n1);
    float bw = mix(0.3, 0.7, spread);
    float lm = (0.7 + 0.9 * vnoise(x * 0.7 + 17.0)) * mix(0.5, 1.3, patch1);
    vec3 col = liquid(g, s0, bw, coc, lm, 1.0);
    return col;
}

// ------------------------------------------------------------- rings

// A drop's rings in a glass dish seen from above: thin rainbow rings, broken and
// irregular, black liquid between, a dimple at the centre with a droplet in it,
// and the dish's glass wall round the edge.
vec3 ringsLook(vec2 p, float T, float ph, float turn, float bass, float coc) {
    vec2 c = vec2(0.03 * sin(T * 0.11), -0.03 + 0.02 * cos(T * 0.07));
    vec2 q = (p - c) * vec2(1.0, 1.12);
    float th = atan(q.y, q.x);
    float r0 = length(q);
    float r = r0 * (1.0 + 0.02 * warp * cos(3.0 * th + turn) + 0.06 * warp * (vnoise(q * 3.0 + 3.0) - 0.5));
    float kr = TAU * pitch / 0.11;
    float amp = amplitude * (0.8 + 0.5 * bass);
    float Rd = 0.6;
    float env = smoothstep(0.06, 0.16, r) * (1.0 - smoothstep(Rd - 0.12, Rd - 0.02, r)) * (0.6 + 0.8 * vnoise(q * 3.5 + 11.0));
    float arg = kr * r - ph * 1.3 + 2.0 * warp * (vnoise(q * 4.0 + 7.0) - 0.5);
    float att = exp(-pow(kr * coc * 0.02, 2.0));
    float sr = (sin(arg) + 0.4 * sin(arg * 1.9 + 1.0) * att) * env * amp * 1.5 * mix(1.0, att, 0.5);
    vec2 rh = q / max(r0, 1e-3);
    vec2 g = rh * sr + 0.5 * amp * vnoiseD(q * 5.0 + 60.0).yz * (1.0 - smoothstep(Rd - 0.1, Rd, r));
    g -= rh * 1.1 * smoothstep(0.0, 0.08, r) * (1.0 - smoothstep(0.08, 0.15, r));
    float s0 = mix(0.25, 0.7, vnoise(q * 2.0 + 20.0));
    float lm = 0.45 + 0.9 * smoothstep(0.15, 0.45, vnoise(q * 4.0 + 11.0 + vec2(0.0, T * 0.02)));
    float lum = 1.0 - smoothstep(0.45, 0.6, r);
    vec3 inner = liquid(g, s0, mix(0.3, 0.6, spread), coc, lm * lum, 1.0);
    // The glass wall: a dark slope facing in, with a bright rim line.
    vec2 gw = -rh * 1.4 + vec2(0.0, 0.3 * (vnoise(q * 3.0) - 0.5));
    vec3 outer = liquid(gw, 9.0, 1.0, coc * 0.5, 0.0, 0.0);
    float wall = smoothstep(Rd - 0.004, Rd + 0.004, r0);
    vec3 col = mix(inner, outer, wall);
    float rimL = exp(-pow((r0 - Rd) / 0.004, 2.0));
    col += (vec3(0.9, 0.92, 1.0) * 0.8 + fringe(0.1 + 0.6 * (0.5 + 0.5 * sin(th * 2.0 + turn))) * 0.5) * rimL * (0.4 + 0.6 * smoothstep(-0.8, 0.6, dot(rh, LIGHT)));
    // The droplet in the well: a small glass sphere with a sharp specular.
    float Rb = 0.034;
    vec2 sc = q - vec2(0.0, 0.0);
    float rs = length(sc) / Rb;
    if (rs < 1.1) {
        float a = 1.0 - smoothstep(0.96, 1.04, rs);
        vec3 b = vec3(0.004, 0.006, 0.012) + vec3(0.55, 0.62, 0.8) * pow(clamp(rs, 0.0, 1.0), 6.0) * 0.8;
        vec2 hq = sc - vec2(-0.36, 0.4) * Rb;
        b += vec3(1.0) * exp(-dot(hq, hq) / (0.05 * Rb * Rb)) * 1.8;
        vec2 h2 = sc - vec2(0.4, -0.35) * Rb;
        b += vec3(0.7, 0.85, 1.0) * exp(-dot(h2, h2) / (0.02 * Rb * Rb)) * 0.7;
        col = mix(col, b, a);
    }
    return col;
}

// ------------------------------------------------------------- cells

// Distance to the nearest cell centre (x), the margin to the next one (y: the
// distance to the wall), and the nearest centre's id.
vec4 voro(vec2 p, float cs, float jit, out vec2 cen) {
    vec2 g = p / cs;
    vec2 ig = floor(g);
    float d1 = 9.0;
    float d2 = 9.0;
    vec2 best = vec2(0.0);
    vec2 bid = vec2(0.0);
    for (int j = -1; j <= 1; j++) {
        for (int i = -1; i <= 1; i++) {
            vec2 id = ig + vec2(float(i), float(j));
            vec2 o = vec2(_hash12(id + 7.1), _hash12(id + 13.3));
            vec2 pt = id + 0.5 + (o - 0.5) * jit;
            vec2 dd = pt - g;
            float d = dot(dd, dd);
            if (d < d1) { d2 = d1; d1 = d; best = pt; bid = id; }
            else if (d < d2) { d2 = d; }
        }
    }
    cen = best * cs;
    return vec4(sqrt(d1) * cs, (sqrt(d2) - sqrt(d1)) * cs, bid);
}

// Glossy refractive bubbles on the liquid model: each cell is a dome, its
// interior mostly blue and cyan with warm accents (the hue follows the dome's
// slope toward the key light), warm along the walls, white caustic seams, and
// black liquid across the top and bottom.
vec3 cellsLook(vec2 p, float T, float ph, float turn, float bass, float coc) {
    float cs = 0.17 / (pitch / 1.3);
    vec2 pw = p + warp * 0.14 * (vec2(vnoise(p * 2.5 + 4.0), vnoise(p * 2.5 + 13.0)) - 0.5);
    pw += vec2(T * 0.006, T * 0.01);
    vec2 cen;
    vec4 v = voro(pw, cs, 1.0 - 0.8 * lattice, cen);
    vec2 rel = (pw - cen) / cs;
    float hid = _hash12(v.zw + 3.3);
    float amp = amplitude * (0.8 + 0.5 * bass);
    float m = 0.8 * vnoise(p * 1.4 + 2.0 + vec2(0.0, T * 0.01)) + 0.45 * (1.0 - 2.0 * abs(p.y + 0.03));
    float fill = smoothstep(0.4, 0.7, m);
    float w = v.y;
    float wall = 1.0 - smoothstep(0.0, 0.025 + 0.02 * coc, w);
    vec2 mot = vec2(vnoise(pw * 9.0 + 3.0), vnoise(pw * 9.0 + 17.0)) - 0.5;
    vec2 g = (rel * 0.9 + mot * 2.4) * mix(0.3, 1.0, fill);
    vec3 col = liquid(g, 9.0, 1.0, coc, 0.0, 0.0) * mix(1.0, 0.6, fill);
    // Hue from the slope: blue and cyan inside, yellow and orange in the odd
    // cell, red to yellow toward the wall.
    float a = dot(g, LIGHT);
    float t = 0.6 + 0.2 * a * mix(0.6, 1.0, spread) + 0.22 * (hid - 0.5) - wall * (0.3 + 0.2 * smoothstep(-0.5, 0.5, a));
    t -= 0.24 * step(0.92, hid) * (1.0 - wall);
    float lm = fill * (0.85 + 0.4 * vnoise(pw * 5.0)) * (1.0 + 0.3 * amp - 0.3);
    col += fringe(clamp(t, 0.07, 0.8)) * lm * 0.95 * (0.8 + 0.4 * smoothstep(-0.8, 0.6, -dot(rel, LIGHT)));
    vec2 hq = rel - vec2(-0.22, 0.26);
    col += vec3(1.0, 0.97, 0.92) * exp(-dot(hq, hq) / 0.012) * 0.4 * fill;
    float core = exp(-pow((w - 0.012) / (0.008 + 0.01 * coc), 2.0));
    float flank = exp(-pow((w - 0.03) / (0.012 + 0.01 * coc), 2.0));
    col += vec3(1.0, 0.97, 0.9) * core * (0.3 + 0.7 * fill) * 0.9;
    col += fringe(0.12 + 0.3 * smoothstep(0.0, 0.05, w)) * flank * 0.3 * fill;
    return col;
}

// ------------------------------------------------------------- bands

vec3 bandsLook(vec2 p, float T, float ph, float turn, float bass, float coc) {
    vec2 x = vec2(p.x * 0.8, p.y * 2.3) * pitch / 1.3 + vec2(T * 0.01, -T * 0.02);
    float w1 = vnoise(x * 1.1 + 3.0);
    x += warp * 1.2 * (vec2(vnoise(x * 0.9 + 11.0), vnoise(x * 0.9 + 27.0)) - 0.5);
    float f = 0.5 * vnoise(x * 1.0) + 0.3 * vnoise(x * 2.1 + 5.0) + 0.2 * vnoise(x * 4.3 + 9.0);
    f += 0.1 * sin(ph * 0.5 + x.y * 2.0);
    float amp = amplitude * (0.8 + 0.5 * bass);
    float t = (f - 0.4) * 1.3 * amp * mix(1.3, 0.7, spread) + 0.1;
    t += 0.1 * (0.5 - p.y) * 0.0;
    t = clamp(t, -0.2, 1.2);
    return fringe(t * 0.95) * (1.0 + 0.15 * glow);
}

// ------------------------------------------------------------- streaks

// Fine glassy ridges, stretched, curved and leaning, on the liquid model: an
// anisotropic height of a few near-vertical wave trains running most of the
// frame's height, the full spectrum banding diagonally across them, small clear
// droplets on black at the foot.
vec3 streaksLook(vec2 p, float T, float ph, float turn, float bass, float coc) {
    float amp = amplitude * (0.8 + 0.5 * bass);
    float lam = 0.036 / (pitch / 1.3);
    vec2 x = p + vec2(0.0, T * 0.01);
    float lean = 0.28 * sin(p.y * 2.2 + 0.2 * ph) + 0.2 * (vnoise(vec2(p.y * 1.5, 5.0)) - 0.5) + 0.12;
    float gx = 0.0;
    float gy = 0.0;
    for (int i = 0; i < 4; i++) {
        float fi = float(i);
        float k = TAU / (lam * (1.0 + 0.45 * sin(fi * 2.7 + 0.8)));
        float att = exp(-pow(k * coc * 0.0035, 2.0));
        float wob = 5.0 * (vnoise(vec2(p.x * 7.0 + fi * 9.0, p.y * 1.3 + fi)) - 0.5) * warp;
        float arg = k * (x.x + lean * 0.25 * x.y) + wob + fi * 1.9;
        float env = 0.6 + 0.8 * vnoise(vec2(p.x * 12.0 + fi * 5.0, p.y * 0.9 + 3.0 * fi));
        float s = -sin(arg) * (0.8 - 0.1 * fi) * env * att * (0.7 + 0.3 * cos(ph * (1.0 + 0.2 * fi) + fi));
        gx += s;
        gy += s * 0.12;
    }
    vec2 g = vec2(gx, gy) * amp * 1.9;
    float foot = smoothstep(-0.4, -0.27, p.y + 0.04 * (vnoise(vec2(p.x * 3.0, 5.0)) - 0.5));
    g *= mix(0.15, 1.0, foot);
    float s0 = -1.3 + 1.2 * sin(p.y * 5.5 + p.x * 2.2 + 0.5 * ph) + 0.6 * (vnoise(vec2(p.x * 4.0, p.y * 1.5)) - 0.5);
    float bw = mix(1.0, 1.7, spread);
    float lm = foot * (0.8 + 0.5 * vnoise(vec2(p.x * 6.0, p.y * 1.2 + 9.0))) * smoothstep(0.15, 0.6, length(g));
    vec3 col = liquid(g, s0, bw, coc, lm, 0.0);
    // Clear droplets on the black: outlines with a glint, mostly transparent.
    vec2 oc = vec2(p.x / 0.11, (p.y + 0.43) / 0.07);
    vec2 oid = floor(oc);
    float oh = _hash12(oid + 5.0);
    vec2 od = (fract(oc) - vec2(0.5 + 0.2 * (oh - 0.5), 0.5)) * vec2(0.11, 0.07);
    float ol = length(od * vec2(1.0, 1.7));
    float orad = 0.012 + 0.012 * oh;
    float on = step(0.78, oh) * (1.0 - smoothstep(-0.36, -0.3, p.y));
    col += vec3(0.8, 0.88, 1.0) * (exp(-pow((ol - orad) / 0.0022, 2.0)) * 0.7 + exp(-dot(od - vec2(-0.3, 0.3) * orad, od - vec2(-0.3, 0.3) * orad) / 0.000004) * 1.2) * on;
    return col;
}

// ------------------------------------------------------------- crown

float crownSdf(vec2 q, float Hc, float rx, float lean, float R) {
    float dCol = sdTaper(q, vec2(0.0, -0.01), vec2(lean, Hc), 0.016 + 0.01 * rx, 0.006);
    float dBall = length(q - vec2(lean, Hc + R * 0.85)) - R;
    float dFlare = (length(q * vec2(1.0 / rx, 1.0 / 0.03)) - 1.0) * 0.03;
    return smin(smin(dCol, dBall, 0.012), dFlare, 0.03);
}

// A droplet standing on a stalk of the same black liquid: a glass sphere with
// a bright rim, a window reflection and a sharp specular; rings round the foot.
void crown(inout vec3 col, vec2 p, float pos, float bid, float high, float T) {
    if (pos < 0.03) { return; }
    float ps = clamp(pos, 0.0, 1.2);
    float Hc = 0.06 + 0.26 * ps;
    float R = 0.056 + 0.012 * min(ps, 1.0);
    vec2 base = vec2((_hash12(vec2(bid, 1.7)) - 0.5) * 1.1, focus - 0.08 + (_hash12(vec2(bid, 4.1)) - 0.5) * 0.1);
    vec2 q = p - base;
    float rx = 0.06 + 0.1 * min(ps, 1.0);
    if (abs(q.x) > rx + 0.4 || q.y > Hc + 2.4 * R + 0.05 || q.y < -0.18) { return; }
    float px = 0.75 / RENDERSIZE.y;
    float lean = 0.012 * sin(T * 0.7 + bid);
    float appear = smoothstep(0.03, 0.2, ps);

    // Rings round the foot, a rainbow stroke on the lit side.
    float er = length(vec2(q.x, q.y * 4.2));
    float Ra = 0.07 + 0.2 * ps;
    float ru = (er - Ra) * 1080.0;
    float litR = smoothstep(0.6, -0.7, q.x / Ra);
    col *= 1.0 - 0.5 * exp(-pow((ru - 9.0) / 14.0, 2.0)) * appear;
    col += (fringe(0.1 + 0.5 * smoothstep(-14.0, 10.0, ru)) * exp(-pow((ru + 2.0) / 10.0, 2.0)) * 0.9
            + vec3(1.0) * exp(-pow((ru + 3.0) / 1.4, 2.0)) * 0.3) * litR * appear;

    float d = crownSdf(q, Hc, rx, lean, R);
    float a = (1.0 - smoothstep(-px, px, d)) * smoothstep(-0.04, 0.0, q.y);
    vec2 sc = q - vec2(lean, Hc + R * 0.85);
    float rs = length(sc) / R;
    vec3 body = vec3(0.004, 0.006, 0.012);
    // The sphere: bright thin rim all round, strongest lower right and upper
    // left (a droplet refracts the room), a window reflection and a specular.
    if (rs < 1.15) {
        float nz = sqrt(max(1.0 - rs * rs, 0.0));
        float rimw = pow(clamp(rs, 0.0, 1.0), 6.0);
        vec3 rimc = mix(vec3(0.55, 0.62, 0.8), fringe(0.45 + 0.35 * sc.x / R), 0.4);
        body = body + rimc * rimw * 0.75;
        body += dome_color * 0.25 * pow(clamp(-sc.y / R * 0.5 + 0.5, 0.0, 1.0), 3.0) * nz;
        vec2 wq = (sc - vec2(0.2, 0.15) * R) / R;
        float win = (1.0 - smoothstep(0.15, 0.22, max(abs(wq.x) * 1.3, abs(wq.y)))) * 0.35;
        body += vec3(0.75, 0.8, 0.9) * win * nz;
        vec2 hq = sc - vec2(-0.38, 0.4) * R;
        body += vec3(1.0, 0.98, 0.95) * (exp(-dot(hq, hq) / (0.045 * R * R)) * 1.8 + 0.9 * exp(-dot(hq, hq) / (0.5 * R * R)) * 0.15);
        vec2 h2 = sc - vec2(0.4, -0.35) * R;
        body += vec3(0.7, 0.85, 1.0) * exp(-dot(h2, h2) / (0.02 * R * R)) * 0.8;
    }
    // The stalk: dark with a thin lit edge on the left.
    float edge = exp(-pow((d + 0.003) / 0.003, 2.0)) * smoothstep(0.1, -0.5, q.x - lean * q.y / max(Hc, 0.01));
    body += vec3(0.75, 0.82, 1.0) * edge * 0.6 * step(0.0, q.y) * step(R * 1.1, length(sc));
    float shade = mix(1.0, 0.5, exp(-max(d, 0.0) / 0.012));
    col = mix(col * shade, body, a);
    col += vec3(1.0, 0.98, 0.95) * exp(-dot(sc, sc) / (0.012 * R * R)) * 0.0;
    float sp = 0.5 * (1.0 + high) * exp(-pow(rs / 0.12, 2.0));
    col += vec3(0.9, 0.95, 1.0) * sp * 0.0 * appear;
}

// ------------------------------------------------------------- panel

int seqLook(int i) {
    return i - (i / 5) * 5;
}

vec3 lookColor(int L, vec2 p, float T, float ph, float turn, float bass, float coc) {
    if (L == 1) { return ringsLook(p, T, ph, turn, bass, coc); }
    if (L == 2) { return cellsLook(p, T, ph, turn, bass, coc); }
    if (L == 3) { return bandsLook(p, T, ph, turn, bass, coc); }
    if (L == 4) { return streaksLook(p, T, ph, turn, bass, coc); }
    return rippleLook(p, T, ph, turn, bass, coc);
}

vec4 panel() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    vec4 c2 = texelFetch(clock, ivec2(2, 0), 0);
    float T = c0.y;
    float ph = c0.z;
    float turn = c0.w;
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    float cpos = c1.x * (1.0 + 0.15 * bass);
    float bid = floor(splash + 0.05);

    vec2 p0 = _uvc;
    int pick = int(floor(look + 0.5));
    int la = pick - 1;
    int lb = la;
    float lw = 0.0;
    if (pick == 0) {
        float c = c2.x;
        float fi = floor(c);
        float ff = min(0.25, 2.0 / max(cycle, 1.0));
        la = seqLook(int(fi));
        lb = seqLook(int(fi) + 1);
        lw = smoothstep(0.0, 1.0, clamp((fract(c) - (1.0 - ff)) / ff, 0.0, 1.0));
    }

    float coc = cocAt(p0);
    vec3 col = lookColor(la, p0, T, ph, turn, bass, coc);
    if (lw > 0.002) {
        col = mix(col, lookColor(lb, p0, T, ph, turn, bass, coc), lw);
    }
    col += vec3(0.004, 0.005, 0.009) + dome_color * 0.004;
    // Glints and bokeh over everything.
    vec3 gl = discLayer(p0, 0.13, 0.006, coc, 1.3, 0.5 * (0.3 + droplets), high, T);
    gl += discLayer(p0 + 0.37, 0.21, 0.007, coc, 7.7, 0.55 * (0.3 + droplets), high, T);
    float lumc = dot(col, vec3(0.33));
    col += gl * (1.0 - clamp(lumc * 2.5, 0.0, 1.0));
    crown(col, p0, cpos, bid, high, T);

    if (hue != 0.0) { col = hueTurn(col, hue * TAU); }
    float vig = 1.0 - 0.3 * dot(p0, p0);
    return vec4(shoulder(col * vig * brightness), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return clockPass(); }
    if (PASSINDEX == 1) { return vec4(fringeDrawn((_xy.x - 0.5) / (RAMP - 1.0)), 1.0); }
    return panel();
}
