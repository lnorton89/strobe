// Paper Theatre: Strobe, original work.
//
// READING. A toy theatre built from cut card: a backdrop, a sun or moon, a
// far ridge, a row of clouds, a middle ridge (houses, towers, waves, dunes),
// strings of paper stars, a near ridge, and red-or-gold curtains at the
// sides. Every layer has a scissor-cut edge, a lit lip where the cut faces
// the lamp, paper fibre, and throws a soft shadow onto the card behind it.
//
// ARCHETYPE. Layered windows, front to back. Each pixel walks the layers from
// the front and stops once the coverage is full, so most pixels touch two or
// three layers, not seven. Every layer returns its signed distance and its
// edge normal from one call (the shadow reuses them), and the paper is
// shaded once, for the layer that wins.
//
// MOTION. The camera sways slowly (parallax is the layer's depth), clouds
// drift, stars turn on their strings. A clock pass integrates a groove phase
// that kicks push, so layers bob and slide as if worked by hand, and a spin
// that highs push. A drop (the fold bang, a timer, or the music jumping from
// quiet to loud) folds the set flat front to back and pops up a new world
// (forest, city, sea, desert) with its own palette and fresh layouts.
//
// Two passes: a two-texel float clock (time, groove, spin, drop state), then
// the panel.

const float TAU = 6.2831853;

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

const float FOLD_DOWN = 0.5;
const float FOLD_UP = 0.95;

// Texel 0: x scene time, y flow time, z groove phase, w star spin.
// Texel 2: x the bar block (change_bars bars each) last frame, so a new block is a drop.
// Texel 1: x slow loudness, y epoch (drops so far), z TIME of the last drop,
//          w the bang's whole-number step last frame.
vec4 clockPass() {
    vec4 prev0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 prev1 = texelFetch(clock, ivec2(1, 0), 0);
    float kick = kickLevel();
    bool fresh = prev0.x <= 0.0;
    float dt = stepDt(prev0.x);
    float step_now = floor(fold + 0.05);
    float loud = clamp(syn_Level, 0.0, 2.0);
    if (_xy.x < 1.0) {
        if (fresh) {
            return vec4(TIME, TIME * speed, 0.0, 0.0);
        }
        float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
        return vec4(TIME, prev0.y + dt * speed,
                    mod(prev0.z + dt * speed * (1.0 + 5.0 * kick), 1000.0 * TAU),
                    mod(prev0.w + dt * speed * (0.5 + 4.0 * high), 1000.0 * TAU));
    }
    float bars = max(change_bars, 1.0);
    float block = floor(syn_BeatTime / (bars * 4.0));
    if (_xy.x > 1.5) { return vec4(block, 0.0, 0.0, 0.0); }
    if (fresh) { return vec4(loud, change_bars > 0.5 ? block : 0.0, TIME - 20.0, step_now); }
    float since = TIME - prev1.z;
    float slow = prev1.x + (loud - prev1.x) * (1.0 - exp(-dt / 8.0));
    bool pressed = step_now != prev1.w;
    bool jump = loud > slow * 1.7 + 0.25 && since > 14.0;
    bool timer = change_bars > 0.5 && block != texelFetch(clock, ivec2(2, 0), 0).x;
    bool go = (pressed || jump || timer) && since > 1.6;
    float epoch = prev1.y + (go ? 1.0 : 0.0);
    return vec4(slow, epoch, go ? TIME : prev1.z, step_now);
}

mat2 rot(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
}

float vnoise(vec2 x) {
    vec2 i = floor(x);
    vec2 f = x - i;
    vec2 u = f * f * (3.0 - 2.0 * f);
    float a = _hash12(i);
    float b = _hash12(i + vec2(1.0, 0.0));
    float c = _hash12(i + vec2(0.0, 1.0));
    float d = _hash12(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

float tri(float x) {
    return 1.0 - abs(2.0 * fract(x) - 1.0);
}

float sdBox(vec2 p, vec2 b) {
    vec2 d = abs(p) - b;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
}

// Five-point star of outer radius r: fold into one point's sector and take
// the distance to the edge between its outer and inner vertex.
float sdStar(vec2 p, float r) {
    float a = atan(p.x, p.y);
    float sector = TAU / 5.0;
    float af = abs(mod(a + 0.5 * sector, sector) - 0.5 * sector);
    vec2 q = length(p) * vec2(sin(af), cos(af));
    vec2 v1 = vec2(0.0, r);
    vec2 v2 = 0.42 * r * vec2(sin(0.5 * sector), cos(0.5 * sector));
    vec2 e = v2 - v1;
    vec2 n = normalize(vec2(-e.y, e.x));
    return dot(q - v1, n);
}

// ---------------------------------------------------------------- palette

vec3 pick4(float w, vec3 a, vec3 b, vec3 c, vec3 d) {
    return w < 0.5 ? a : (w < 1.5 ? b : (w < 2.5 ? c : d));
}

// Slots: 0 backdrop top, 1 backdrop foot, 2 sun, 3 far, 4 cloud, 5 middle,
// 6 star, 7 near, 8 curtain. Worlds: 0 forest dusk, 1 city day, 2 sea sunset,
// 3 desert noon.
vec3 pal(float w, int s) {
    if (s == 9) { return pick4(w, vec3(0.16, 0.46, 0.32), vec3(0.20, 0.10, 0.42), vec3(0.04, 0.18, 0.42), vec3(0.34, 0.09, 0.30)); }
    if (s == 0) { return pick4(w, vec3(0.13, 0.17, 0.42), vec3(0.30, 0.68, 0.96), vec3(1.0, 0.70, 0.46), vec3(1.0, 0.58, 0.26)); }
    if (s == 1) { return pick4(w, vec3(0.42, 0.45, 0.78), vec3(0.80, 0.94, 1.0), vec3(1.0, 0.92, 0.76), vec3(1.0, 0.84, 0.52)); }
    if (s == 2) { return pick4(w, vec3(1.0, 0.93, 0.62), vec3(1.0, 0.86, 0.30), vec3(1.0, 0.33, 0.28), vec3(1.0, 0.96, 0.74)); }
    if (s == 3) { return pick4(w, vec3(0.22, 0.28, 0.60), vec3(0.74, 0.66, 0.96), vec3(0.56, 0.82, 0.90), vec3(0.96, 0.50, 0.34)); }
    if (s == 4) { return pick4(w, vec3(0.60, 0.64, 0.90), vec3(1.0, 1.0, 1.0), vec3(1.0, 0.97, 0.90), vec3(1.0, 0.90, 0.74)); }
    if (s == 5) { return pick4(w, vec3(0.10, 0.52, 0.54), vec3(0.98, 0.40, 0.54), vec3(0.16, 0.62, 0.80), vec3(0.84, 0.30, 0.28)); }
    if (s == 6) { return pick4(w, vec3(1.0, 0.84, 0.32), vec3(1.0, 0.60, 0.12), vec3(1.0, 0.82, 0.25), vec3(1.0, 1.0, 0.94)); }
    if (s == 7) { return pick4(w, vec3(0.06, 0.26, 0.34), vec3(0.36, 0.22, 0.66), vec3(0.06, 0.30, 0.56), vec3(0.46, 0.14, 0.36)); }
    return pick4(w, vec3(0.78, 0.17, 0.25), vec3(1.0, 0.60, 0.10), vec3(0.10, 0.20, 0.42), vec3(0.26, 0.10, 0.36));
}

vec3 hueRot(vec3 c, float a) {
    float y = dot(c, vec3(0.299, 0.587, 0.114));
    float i = dot(c, vec3(0.596, -0.274, -0.322));
    float q = dot(c, vec3(0.211, -0.523, 0.312));
    float s = sin(a);
    float co = cos(a);
    float i2 = i * co - q * s;
    float q2 = i * s + q * co;
    return vec3(y + 0.956 * i2 + 0.621 * q2, y - 0.272 * i2 - 0.647 * q2, y - 1.106 * i2 + 1.703 * q2);
}

// ----------------------------------------------------------------- layers

float gWorld;
float gSeed;
float gT;
float gGroove;
float gSpin;
float gPx;
float gHigh;
float gFold;
float gDetail;
float gWinHash;
float gWin;

const vec2 LIGHT = vec2(-0.6, 0.8);
const vec2 CAST = vec2(0.016, -0.022);

// Small things standing on a ridge's edge: a fence on the forest's ground hill.
float fence(int i, float kind, float x, float s) {
    if (i != 1 || kind > 0.5) { return 0.0; }
    float seg = smoothstep(0.55, 0.65, sin(x * 0.45 + s));
    float post = step(fract(x * 17.0), 0.26);
    return seg * (0.035 * post + 0.012);
}

// A ridge's height profile in 0..1 for one of six kinds.
float profile(float kind, float x, float f, float s) {
    float u = x * f;
    if (kind < 0.5) {
        return 0.5 + 0.28 * sin(x * 0.9 * f + s) + 0.17 * sin(x * 2.1 * f + s * 1.7) + 0.07 * sin(x * 4.7 * f + s * 2.3);
    }
    if (kind < 1.5) {
        float hh = _hash12(vec2(floor(u), s));
        float t = tri(u);
        float tooth = t * (0.3 + 0.7 * hh * hh) * step(0.38, _hash12(vec2(floor(u), s + 21.0)));
        return 0.22 + 0.06 * sin(x * 0.7 + s) + 0.70 * (tooth - 0.05 * tri(tooth * 4.0 + 0.5));
    }
    if (kind < 2.5) {
        float hh = _hash12(vec2(floor(u), s + 3.0));
        float step_up = step(0.55, _hash12(vec2(floor(u), s + 9.0))) * step(abs(fract(u) - 0.5), 0.2);
        return 0.22 + 0.6 * hh * hh + 0.16 * step_up;
    }
    if (kind < 3.5) {
        float w = 2.0 * fract(u) - 1.0;
        return 0.18 + 0.16 * (0.5 + 0.5 * sin(x * 0.55 + s)) + 0.5 * sqrt(max(1.0 - w * w, 0.0));
    }
    if (kind < 4.5) {
        return 0.12 + 0.5 * (1.0 - abs(sin(x * 0.8 * f + s))) + 0.28 * (1.0 - abs(sin(x * 1.9 * f + s * 2.0)));
    }
    float fu = fract(u);
    float hh = _hash12(vec2(floor(u), s + 5.0));
    float body = 0.20 + 0.42 * hh;
    float roof = 0.24 * clamp(1.0 - abs(fu - 0.5) / 0.42, 0.0, 1.0);
    float inside = step(0.1, fu) * step(fu, 0.9);
    return 0.12 + 0.1 * sin(x * 1.1 + s) + inside * (body + roof);
}

// Window holes for the buildings and houses: the distance to the nearest
// hole, positive away from every hole; the card behind shows through.
float windows(float kind, vec2 p, float f, float edge) {
    vec2 pitch = kind < 3.5 ? vec2(0.040, 0.052) : vec2(0.115, 0.095);
    vec2 half_w = kind < 3.5 ? vec2(0.011, 0.015) : vec2(0.024, 0.030);
    vec2 cell = floor(p / pitch);
    vec2 q = p - (cell + 0.5) * pitch;
    float hw = _hash12(cell + gSeed);
    float hole = sdBox(q, half_w);
    float cx = abs(fract(p.x * f) - 0.5) / f;
    float keepOut = max(cx - (0.5 / f - 0.014), 0.03 + edge);
    float inside = max(hole, keepOut);
    // A lit window stays paper but glows, pulsing with the mids.
    if (hw > 0.22 && hw < 0.42) {
        float ph = hw * 91.0;
        gWin = (1.0 - smoothstep(-0.0015, 0.0015, inside)) * (0.5 + 0.5 * sin(gGroove * 0.9 + ph)) ;
        gWin = max(gWin, 0.0) + (1.0 - smoothstep(-0.0015, 0.0015, inside)) * 0.35;
        return 1.0;
    }
    return hw >= 0.42 ? inside : 1.0;
}

// One of seven layers, front (0) to back (6): x the signed distance
// (negative is paper), yz the outward edge normal. `p` is the screen point
// before the layer's own parallax.
vec3 layerD(int i, vec2 p, float cam, float bobAmp) {
    gWin = 0.0;
    float fi = float(i);
    float pf = pow(0.6, fi);
    float fl = gFold > 0.0 ? clamp(gFold * 1.35 - 0.05 * fi, 0.0, 1.0) : max(gFold, -0.12);
    vec2 q = p;
    q.x -= cam * pf;
    q.x += bobAmp * 0.035 * sin(gGroove * 0.37 + fi * 2.3) * (0.3 + pf);
    float by = bobAmp * 0.012 * sin(gGroove + fi * 1.9);
    q.y -= by;
    vec2 g = vec2(0.0, 1.0);
    float d = 1.0;
    if (i == 0) {
        // Curtains: side drapes and a scalloped valance.
        float e = 0.80 + 0.03 * sin(q.y * 9.0 + gT * 0.4) + 0.012 * sin(gGroove * 0.5);
        float side = e - abs(q.x);
        float val = (0.455 - 0.04 * abs(sin(q.x * 7.0))) - q.y;
        d = min(side, val);
        g = side < val ? vec2(-sign(q.x), 0.0) : vec2(0.0, -1.0);
        return vec3(d, g);
    }
    if (i == 3) {
        // Stars on strings, one lane each.
        q.y -= gFold * 0.9;
        const float LW = 0.34;
        float lane = floor((q.x + 1.2) / LW);
        vec2 lk = vec2(lane * 1.7 + 0.31, gSeed * 0.77 + 5.13);
        float h1 = _hash12(lk);
        float h2 = _hash12(lk + 17.3);
        float h3 = _hash12(lk + 41.7);
        if (h1 > stars_amount) { return vec3(1.0, 0.0, 1.0); }
        float sx = (lane + 0.5) * LW - 1.2 + (h2 - 0.5) * 0.1 + 0.012 * sin(gT * 0.9 + lane);
        vec2 c = vec2(sx, 0.02 + 0.30 * h3 + 0.01 * sin(gT * 0.7 + lane * 2.0));
        float rr = (0.040 + 0.034 * h2) * (1.0 + 0.12 * gHigh);
        vec2 r = q - c;
        float ang = gSpin * (h1 < 0.5 ? 1.0 : -1.0) * (0.6 + h3) + lane;
        float ds = sdStar(rot(ang) * r, rr);
        float dstr = max(abs(q.x - sx) - 0.0016, c.y - q.y);
        d = min(ds, dstr);
        g = normalize(r + vec2(1e-4));
        return vec3(d, g);
    }
    // Squash toward the stage floor as the set folds.
    q.y = -0.5 + (q.y + 0.5) / max(1.0 - fl, 0.03);
    if (i == 7) {
        float sx = 0.5 * sin(gT * 0.02 + gSeed);
        vec2 c = vec2(sx, 0.20 + 0.10 * sin(gT * 0.013 + gSeed * 1.3));
        vec2 r = q - c;
        float R = pick4(gWorld, vec3(0.12), vec3(0.12), vec3(0.15), vec3(0.20)).x;
        float len = length(r);
        d = len - R;
        if (gWorld < 0.5) {
            d = max(d, -(length(r - vec2(0.045, 0.028)) - R * 0.9));
        } else if (gWorld < 1.5) {
            d = len - R * (0.74 + 0.30 * tri(atan(r.y, r.x) * 10.0 / TAU + gT * 0.01));
            d *= 0.8;
        } else if (gWorld < 2.5) {
            float slot = abs(fract(r.y * 11.0 + gT * 0.03) - 0.5) * 0.09 - 0.014 * clamp(-r.y / R, 0.0, 1.0);
            d = max(d, r.y < 0.0 ? -slot : -1.0);
        } else {
            float ring = abs(fract(len * 15.0) - 0.5) - 0.14;
            d = max(d, len > 0.25 * R ? -ring * 0.06 : -1.0);
        }
        g = r / max(len, 1e-4);
        return vec3(d, g);
    }
    if (i == 5) {
        const float PD = 0.85;
        float xs = q.x + gT * 0.012 * (1.0 + 0.5 * pf) + gSeed;
        float cc = floor(xs / PD + 0.5);
        float side = (xs / PD + 0.5 - cc) < 0.5 ? -1.0 : 1.0;
        d = 1.0;
        vec2 gb = vec2(0.0, 1.0);
        for (int k = 0; k < 2; k++) {
            float c2 = cc + (k == 0 ? 0.0 : side);
            float hx = _hash12(vec2(c2, gSeed + 7.0));
            float hy = _hash12(vec2(c2, gSeed + 8.0));
            float R = 0.06 + 0.05 * hy;
            vec2 ctr = vec2((c2 + (hx - 0.5) * 0.5) * PD - (xs - q.x), 0.10 + 0.26 * hx + 0.012 * sin(gGroove * 0.6 + c2));
            vec2 r = q - ctr;
            float dd = min(length(r - vec2(-1.0, -0.1) * R) - 0.75 * R, length(r - vec2(0.0, 0.25) * R) - R);
            dd = min(dd, length(r - vec2(1.0, -0.05) * R) - 0.8 * R);
            dd = min(dd, sdBox(r + vec2(0.0, 0.5 * R), vec2(1.6 * R, 0.4 * R)));
            if (dd < d) { d = dd; gb = normalize(r + vec2(1e-4)); }
        }
        return vec3(d, gb);
    }
    // Ridges: near (1), middle (3), far (5).
    // Ridges: ground (1), trees (2), middle (4), far (6).
    float code = i == 1 ? 3020.0 : (i == 2 ? 4321.0 : (i == 4 ? 4325.0 : 4020.0));
    float kind = floor(mod(code / pow(10.0, gWorld), 10.0));
    float base = i == 1 ? -0.52 : (i == 2 ? -0.50 : (i == 4 ? -0.26 : -0.08));
    float amp = i == 1 ? 0.24 : (i == 2 ? 0.62 : (i == 4 ? 0.30 : 0.34));
    if (i == 2 && kind > 1.5) { base = -0.40; amp = 0.30; }
    float f = 1.0;
    if (i == 1) { f = kind < 0.5 ? 0.8 : (kind < 2.5 ? 3.0 : 3.2); }
    if (i == 2) { f = kind < 1.5 ? 4.2 : (kind < 2.5 ? 3.0 : (kind < 3.5 ? 4.5 : 1.7)); }
    if (i == 4) { f = kind > 4.5 ? 3.9 : (kind < 2.5 ? 4.0 : (kind < 3.5 ? 6.0 : 2.1)); }
    if (i == 6) { f = kind < 0.5 ? 0.9 : (kind < 2.5 ? 6.5 : 1.2); }
    float s = gSeed * 2.7 + fi * 5.1;
    float xx = q.x + 2.0 * fi;
    float h0 = base + amp * profile(kind, xx, f, s) + fence(i, kind, xx, s);
    float e = 0.004;
    float h1 = base + amp * profile(kind, xx + e, f, s) + fence(i, kind, xx + e, s);
    float sl = clamp((h1 - h0) / e, -7.0, 7.0);
    float nr = 1.0 / sqrt(1.0 + sl * sl);
    float dv = q.y - h0;
    d = dv * mix(nr, 1.0, smoothstep(0.012, 0.03, abs(dv)));
    g = vec2(-sl, 1.0) * nr;
    if (gDetail > 0.5 && (kind == 2.0 || kind > 4.5) && i != 6 && d < -0.03) {
        float wd = windows(kind, vec2(xx, q.y), f, d);
        d = max(d, -wd);
    }
    return vec3(d, g);
}

// ------------------------------------------------------------------ panel

vec4 panel() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    gT = c0.y;
    gGroove = c0.z;
    gSpin = c0.w;
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    gHigh = high;
    gDetail = quality > 0.45 ? 1.0 : 0.0;
    gPx = 1.0 / RENDERSIZE.y;

    float dtE = TIME - c1.z;
    bool first = dtE < FOLD_DOWN;
    float ep = first ? c1.y - 1.0 : c1.y;
    float wpin = floor(world + 0.5);
    gWorld = wpin > 0.5 ? wpin - 1.0 : mod(ep + 400.0, 4.0);
    gSeed = mod(ep, 97.0) * 3.71 + 1.0;
    if (first) {
        gFold = smoothstep(0.0, 1.0, dtE / FOLD_DOWN);
    } else {
        float t = clamp((dtE - FOLD_DOWN) / (FOLD_UP - FOLD_DOWN) * 1.0, 0.0, 1.0);
        float tm = t - 1.0;
        float ease = 1.0 + 2.70158 * tm * tm * tm + 1.70158 * tm * tm;
        gFold = 1.0 - ease;
    }

    vec2 p0 = _uvc;
    float cam = sway * (0.12 * sin(gT * 0.21) + 0.04 * sin(gT * 0.47 + 1.0) + 0.03 * bass * sin(gGroove * 0.5));
    float bobAmp = bob * (0.6 + 1.2 * reactivity * 0.5);

    // Front to back: coverage-weighted, stopping when the pixel is covered.
    vec3 acc = vec3(0.0);
    float tr = 1.0;
    vec3 shade = vec3(0.0);
    float aa = gPx * 1.2;
    const vec3 SHADOW_TINT = vec3(0.46, 0.50, 0.66);
    for (int i = 0; i < 8; i++) {
        vec3 L = layerD(i, p0, cam, bobAmp);
        float d = L.x;
        vec2 nrm = L.yz;
        if (d < 0.06) {
            float cut = d;
            float gWinSave = gWin;
            if (gDetail > 0.5 && abs(d) < 0.02) {
                cut += (vnoise(vec2(p0.x * 55.0 + float(i) * 13.0, p0.y * 55.0)) - 0.5) * 0.0028;
            }
            float cov = 1.0 - smoothstep(-aa, aa, cut);
            if (cov > 0.002) {
                vec3 base = pal(gWorld, i == 0 ? 8 : (i == 1 ? 9 : 9 - i));
                // Paper: fibre grain that travels with the layer, a lit lip
                // on edges that face the lamp, a darker lip on the others.
                vec2 pl = p0 + vec2(float(i) * 3.7, float(i) * 1.3);
                float fib = (vnoise(pl * vec2(70.0, 260.0)) - 0.5) * 0.06 + (vnoise(pl * vec2(240.0, 60.0)) - 0.5) * 0.05;
                if (gDetail > 0.5) { fib += (_hash12(floor(pl * 210.0)) - 0.5) * 0.045; }
                vec3 col = base * (1.0 + fib * grain * 1.5);
                float lip = 1.0 - smoothstep(0.0, 0.0065, -cut);
                float lf = dot(nrm, LIGHT);
                col += lip * 0.20 * max(lf, 0.0);
                col *= 1.0 - lip * 0.16 * max(-lf, 0.0);
                col *= 1.0 - 0.10 * (1.0 - smoothstep(0.0, 0.002, -cut)) ;
                if (i == 0) {
                    col *= 0.9 + 0.1 * sin(p0.x * 75.0 + sin(p0.y * 3.0 + gT * 0.2) * 1.5);
                }
                col *= 1.0 - (1.0 - SHADOW_TINT) * clamp(shade, 0.0, 1.0);
                float mids = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
                col = mix(col, vec3(1.0, 0.84, 0.42) * (0.75 + 0.9 * mids), clamp(gWinSave * (0.55 + 0.7 * mids), 0.0, 1.0));
                acc += tr * cov * col;
                tr *= 1.0 - cov;
            }
            if (tr < 0.01) { break; }
        }
        // This layer's soft shadow on the card behind it.
        if (d < 0.14 && i < 7) {
            float dsh = d - dot(nrm, CAST);
            float sw = i == 3 ? 0.022 : 0.05;
            float sh = (1.0 - smoothstep(-0.004, sw, dsh)) * (i == 3 ? 0.4 : 0.62) * shadow_depth;
            shade = 1.0 - (1.0 - shade) * (1.0 - vec3(sh));
        }
    }
    if (tr > 0.005) {
        float mixA = smoothstep(0.42, 0.6, dtE);
        float wOld = mod(c1.y - 1.0 + 400.0, 4.0);
        float wNew = wpin > 0.5 ? wpin - 1.0 : mod(c1.y + 400.0, 4.0);
        vec3 top = mix(pal(wpin > 0.5 ? wNew : wOld, 0), pal(wNew, 0), mixA);
        vec3 foot = mix(pal(wpin > 0.5 ? wNew : wOld, 1), pal(wNew, 1), mixA);
        vec3 bg = mix(foot, top, smoothstep(-0.5, 0.55, p0.y));
        float fib = (vnoise(p0 * vec2(60.0, 220.0)) - 0.5) * 0.05 + (vnoise(p0 * vec2(210.0, 50.0)) - 0.5) * 0.04;
        bg *= 1.0 + fib * grain * 1.5;
        bg *= 1.0 - (1.0 - SHADOW_TINT) * clamp(shade, 0.0, 1.0);
        acc += tr * bg;
    }
    vec3 col = acc * (1.04 - 0.22 * dot(p0, p0));
    col = hueRot(col, hue * TAU);
    return vec4(clamp(col * brightness, 0.0, 1.0), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return clockPass(); }
    return panel();
}
