// Midnight Rain: a wet window at night, a rainy street behind it, and a lens
// that pulls focus from the glass to the street and back.
//
// SUBJECT. A photograph of a city street at night shot through a rained-on
// window. Behind the glass there is real depth: two walls of buildings
// running to a vanishing point with irregular lit windows, a wet road, a
// row of lamps down each side, oncoming headlights and receding tail lights,
// a few traffic signals, and the lights' reflections smeared down the road.
// It is drawn from one projected description at any focus: as bokeh at
// quarter resolution (what the camera sees while it is focused on the glass),
// nearly sharp at a third (what the drops and the wiped lanes see), and, for
// the hang, sharp at full resolution with lit windows, lamp poles, car
// bodies and a mirror-wet road.
//
// THE GLASS. A milky veil of condensation lies over the pane: it blurs the
// lights and lifts the blacks. Runners wipe clear, sharper, brighter lanes
// through it. Drops stand in clusters of one fat drop, a partner that has
// merged with it, and a few small satellites; no two clusters are alike and
// nothing sits on a lattice. Every drop is a lens: a dark edge, a bright rim
// facing the lamp, a bright caustic low inside, one small upside-down
// picture of the street.
//
// MUSIC. Quiet is a dim, misted pane with small soft discs and hardly any
// runners. As the music comes up the discs open, brighten and breathe with
// the bass, runners fall in surges on the beats, headlights sweep with the
// mids, hats tap new drops onto the glass, and kicks shiver the pane.
//
// THE DROP. `suspend` is a rack focus. Time stops on the hang and the lens
// pulls from the glass to the street: the discs shrink into points, the
// sharp wet city stands full screen for a couple of seconds, and the drops
// on the glass go soft, large and out of focus. Then focus slams back: the
// discs burst open past their normal size, the pane jolts, drops shake loose,
// sheets of runners streak down, and the rain settles.
//
// Four passes: a small float clock, the bokeh, the nearly sharp street (what
// the drops see), the window. The two street buffers are read only by the
// window, but the engine counts a sampler as read by every program that
// names it, so both are declared double-buffered (the clock is as well).

const float TAU = 6.2831853;
const float DROP_T = 3.0;     // seconds after the bang that focus slams back

float stepDt(float prevTime) {
    float d = TIME - prevTime;
    return (d > 0.0 && d < 0.2) ? d : 1.0 / 60.0;
}

// The rain clock's rate: the music's pace, a dead stop for the hang, then a
// burst of runners that decays back to the pace.
float rainRate(float age, float base) {
    float stopped = smoothstep(0.0, 0.18, age);
    float afterDrop = smoothstep(DROP_T, DROP_T + 0.04, age);
    float burst = 14.0 * exp(-max(age - DROP_T, 0.0) / 0.55);
    return mix(mix(base, 0.0, stopped), base + burst, afterDrop);
}

// 0 with the lens on the glass, 1 pulled to the street.
float focusOf(float age) {
    return smoothstep(0.10, 0.65, age) * (1.0 - smoothstep(DROP_T, DROP_T + 0.08, age));
}

// 1 as focus slams back, decaying over a couple of seconds.
float burstOf(float age) {
    return smoothstep(DROP_T, DROP_T + 0.03, age) * exp(-max(age - DROP_T, 0.0) / 1.1);
}

// The sheets of runners: on for a few seconds after the slam.
float sheetOf(float age) {
    return smoothstep(DROP_T, DROP_T + 0.10, age) * (1.0 - smoothstep(DROP_T + 2.5, DROP_T + 5.0, age));
}

// Texel 0: x last scene time, y rain clock, z seconds since suspend, w the
//          bang counter's target. Texel 1: x tap clock, y pane spring
//          position, z its velocity. Texel 2: x smoothed level, y bass, z mids.
vec4 clockPass() {
    vec4 prev0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 prev1 = texelFetch(clock, ivec2(1, 0), 0);
    vec4 prev2 = texelFetch(clock, ivec2(2, 0), 0);
    float bangCounter = suspend;
    float tgt = ceil(bangCounter - 0.02);
    bool fresh = prev0.x <= 0.0;
    float dt = fresh ? 1.0 / 60.0 : stepDt(prev0.x);
    float age = fresh ? 100.0 : (tgt > prev0.w + 0.5 ? 0.0 : min(prev0.z + dt, 100.0));
    float hat = clamp(syn_HighHits, 0.0, 1.0) * reactivity;
    float kick = clamp(syn_BassHits, 0.0, 1.0) * reactivity;
    float lvl = clamp(syn_Level * 1.5, 0.0, 1.0) * reactivity;
    float mids = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    // Smoothed state: quick to rise, slow to fall.
    float up = 1.0 - exp(-dt / 0.45);
    float dn = 1.0 - exp(-dt / 1.4);
    vec3 lv = vec3(lvl, bass, mids);
    vec3 sm = prev2.xyz + (lv - prev2.xyz) * mix(vec3(dn), vec3(up), step(prev2.xyz, lv));
    if (fresh) { sm = lv; }
    // Runners fall in surges on the beat once the music is up.
    float pulse = exp(-fract(syn_BeatTime) * 4.5);
    float base = 0.28 + 0.55 * sm.x + 2.4 * sm.x * pulse * pulse;
    float rate = rainRate(age, base);
    if (_xy.x < 1.0) {
        float rainT = fresh ? TIME * speed : prev0.y + dt * rate * speed;
        return vec4(TIME, rainT, age, tgt);
    }
    if (_xy.x < 2.0) {
        if (fresh) { return vec4(TIME * 0.4, 0.0, 0.0, 0.0); }
        float tap = prev1.x + dt * (0.4 + 7.0 * hat) * clamp(rate * 0.5 + 0.15, 0.0, 1.0);
        float sdt = min(dt, 0.033);
        // The slam jolts the pane.
        float jolt = (age > DROP_T && age < DROP_T + 0.05) ? 6.0 : 0.0;
        float v = prev1.z + (-900.0 * prev1.y - 14.0 * prev1.z + 260.0 * max(kick, jolt)) * sdt;
        float s = clamp(prev1.y + v * sdt, -2.5, 2.5);
        return vec4(tap, s, v, 0.0);
    }
    return vec4(sm, 0.0);
}

float vnoiseS(vec2 x) {
    vec2 i = floor(x);
    vec2 f = x - i;
    vec2 u = f * f * (3.0 - 2.0 * f);
    return mix(mix(_hash12(i), _hash12(i + vec2(1.0, 0.0)), u.x), mix(_hash12(i + vec2(0.0, 1.0)), _hash12(i + vec2(1.0, 1.0)), u.x), u.y);
}

// ------------------------------------------------------------------- city
//
// A street at night seen from a window: two walls of buildings running to a
// vanishing point, a wet road, a row of lamps down each side, cars on both
// lanes and a few traffic signals. Everything is projected from world
// coordinates, so depth is real: lamps shrink toward the vanishing point,
// windows crowd together into haze, and a light's reflection in the road is
// a streak that starts at its foot. One function draws it at any focus.

const vec2 VP = vec2(0.10, 0.035);   // where the street ends
const float FOC = 0.34;              // screen units per world unit at depth 1
const float CAMH = 1.25;             // eye height above the road

vec3 gA;      // sodium orange
vec3 gB;      // taxi and tail-light red
vec3 gC;      // cool cyan
vec3 gD;      // clean white
vec3 gE;      // gold
vec3 gF;      // magenta

float gSize = 1.0;     // how big the discs are
float gBright = 1.0;   // exposure of the lights
float gMidK = 0.0;     // the mids
float gEdge = 1.0;     // how soft the edges are
float gDetail = 0.0;   // 1 for the full-resolution street: poles, bodies, reflections

void palettes() {
    int s = int(floor(palette + 0.5));
    if (s == 0) {         // sodium, gold, taxi, a little cyan and magenta
        gA = vec3(1.0, 0.46, 0.07); gB = vec3(1.0, 0.06, 0.04);
        gC = vec3(0.05, 0.72, 0.88); gD = vec3(1.0, 0.95, 0.86);
        gE = vec3(1.0, 0.74, 0.18); gF = vec3(0.95, 0.12, 0.62);
    } else if (s == 1) {  // neon alley
        gA = vec3(1.0, 0.12, 0.55); gB = vec3(0.55, 0.15, 1.0);
        gC = vec3(0.05, 0.75, 1.0); gD = vec3(0.95, 0.88, 1.0);
        gE = vec3(1.0, 0.50, 0.18); gF = vec3(0.15, 0.95, 0.60);
    } else if (s == 2) {  // cold blue hour
        gA = vec3(0.30, 0.55, 1.0); gB = vec3(0.14, 0.32, 0.90);
        gC = vec3(0.10, 0.82, 0.88); gD = vec3(0.88, 0.94, 1.0);
        gE = vec3(1.0, 0.78, 0.42); gF = vec3(0.60, 0.35, 1.0);
    } else {              // late bar: reds and ambers
        gA = vec3(1.0, 0.34, 0.04); gB = vec3(0.92, 0.04, 0.10);
        gC = vec3(1.0, 0.62, 0.16); gD = vec3(1.0, 0.90, 0.74);
        gE = vec3(1.0, 0.76, 0.30); gF = vec3(1.0, 0.22, 0.36);
    }
}

vec3 pickLight(float h) {
    if (h < 0.26) { return gA; }
    if (h < 0.50) { return gE; }
    if (h < 0.68) { return gD; }
    if (h < 0.78) { return gB; }
    if (h < 0.88) { return gC; }
    if (h < 0.94) { return gF; }
    return gA;
}

// A light: full inside, a soft edge, a bright rim when it is a bokeh. In
// focus a window is a small crisp rectangle; out of focus every light is a
// disc. `hs` is the half-size of the rectangle in units of the radius.
float lightAt(vec2 p, vec2 c, float r, float soft, float blur, vec2 hs) {
    vec2 d = p - c;
    float sd = length(d) - r;
    if (blur < 0.5) {
        vec2 e = abs(d) - r * hs + r * 0.18;
        float sdB = length(max(e, 0.0)) + min(max(e.x, e.y), 0.0) - r * 0.18;
        sd = mix(sdB, sd, smoothstep(0.08, 0.45, blur));
    }
    float a = 1.0 - smoothstep(-soft, soft, sd);
    float rim = smoothstep(-0.22 * r, -0.02 * r, sd) * blur;
    return a * (1.0 + 1.2 * rim);
}

// The glow a light throws round itself.
float haloAt(vec2 p, vec2 c, float r) {
    vec2 d = (p - c) / (r * 3.4 + 0.004);
    return exp(-dot(d, d));
}

// Its reflection in the wet road: a vertical smear from the lamp's foot
// (yTop) downward to the mirror image (yBot).
float streakAt(vec2 p, float x, float yTop, float yBot, float r, float blur) {
    float yy = clamp(p.y, yBot, yTop);
    vec2 d = vec2(p.x - x, (p.y - yy) * 0.55);
    float fall = 1.0 - 0.6 * (yTop - yy) / max(yTop - yBot, 0.004);
    float rip = 0.85 + 0.15 * sin(p.y * 160.0 + x * 70.0) * (1.0 - blur);
    return exp(-dot(d, d) / (r * r * 0.5 + 0.00002)) * fall * rip;
}

// One lit window or sign on a wall, at its projected centre. `mir` is -1
// for the window's reflection in the wet road.
vec3 windowLight(vec2 p, vec2 cid, float zw, float yw, float X, float seed, float blur, float soft, float Rb, float energy, float mir) {
    float bs = smoothstep(0.08, 0.45, blur);   // 0 in focus, 1 as a bokeh
    float jk = mix(0.12, 1.0, bs);             // in focus the windows keep to their grid
    float czn = (cid.x + 0.5 + 0.80 * jk * (_hash12(cid + 2.0 + seed) - 0.5) + 0.60 * jk * (_hash12(vec2(cid.y, 6.0 + seed)) - 0.5)) * zw;
    float cyn = (cid.y + 0.5 + 0.20 * jk * (_hash12(cid + 8.0 + seed) - 0.5)) * yw;
    float lot = floor(czn / 4.3 + 0.17 * seed);
    float fz = fract(czn / 4.3 + 0.17 * seed);
    float spl = 0.3 + 0.4 * _hash12(vec2(lot, 3.1 + seed));
    float bid = lot * 2.0 + (fz < spl ? 0.0 : 1.0) + 40.0 * seed;
    float hb = _hash12(vec2(bid, 5.5));
    float top = 6.0 + 22.0 * hb * hb;
    float hw = _hash12(cid + 17.0 * seed);
    float fl = _hash12(vec2(cid.y, bid));
    float occ = 0.30 + 0.55 * _hash12(vec2(bid, 9.9));
    float ground = cyn < 2.6 ? 1.0 : 0.0;
    float lit = step(cyn, top - 0.5) * step(hw, occ * (0.35 + 1.1 * fl) + 0.5 * ground);
    if (lit < 0.5 || cyn < 0.3 || czn < 1.1) { return vec3(0.0); }
    if (blur < 0.5 && _hash12(cid + 23.0 + seed) > 0.62) { return vec3(0.0); }
    float h2 = _hash12(cid + 5.0 + seed);
    float hc = _hash12(cid + 3.0);
    // Mostly warm; cyan and magenta are rare and never run in columns.
    vec3 wc = h2 < 0.50 ? mix(gD, gE, sqrt(hc)) : (h2 < 0.72 ? gA : (h2 < 0.86 ? gD : (h2 < 0.94 ? gE * 1.2 : (h2 < 0.975 ? gC : gF))));
    float sign = step(0.955, _hash12(cid + 11.0 + seed));
    wc = mix(wc, pickLight(_hash12(cid + 13.0)) * 2.2, sign);
    vec2 sp = VP + FOC * vec2(X, mir * cyn - CAMH) / czn;
    float spacing = FOC * min(abs(X) * zw / (czn * czn), yw / czn);
    // As a bokeh the window is a disc; in focus a rectangle that fills most
    // of its place on the facade.
    float rB = min(Rb * (0.35 + 1.5 * h2 * h2 + 0.9 * sign), 0.46 * spacing);
    float hH = min(0.27 * FOC * yw / czn * (0.85 + 0.3 * h2), 0.018);
    float hW = min(0.26 * zw * FOC * abs(X) / (czn * czn), 0.022);
    float r = max(mix(hH, rB, bs), 0.0012);
    vec2 hs = mix(vec2(max(hW, 0.0008), max(hH, 0.0008)) / r, vec2(0.78, 1.12), bs);
    hs = mix(hs, vec2(1.9, 0.85), sign);
    float bwB = (0.30 + 0.95 * h2 * h2 + 0.6 * ground) * clamp(rB / (Rb * 0.6), 0.12, 1.0);
    float bwS = 0.60 + 0.90 * h2 * h2 + 0.5 * ground;
    // Near windows sit under the glass's nose and far ones are lost in haze.
    bwS *= mix(0.30, 1.0, smoothstep(2.2, 6.0, czn)) * (1.0 - 0.75 * smoothstep(12.0, 30.0, czn));
    float bw = mix(bwS, bwB, bs);
    float a = lightAt(p, sp, r, max(soft, 0.45 * r * blur), blur, hs);
    vec2 dd = p - sp;
    float bloom = (1.0 - bs) * 0.10 * exp(-dot(dd, dd) / (r * r * 16.0 + 0.00002));
    return wc * (a + bloom) * bw * energy * 0.62;
}

// The city at a focus: blur 0 is sharp, 1 is a bokeh of big discs.
vec3 city(vec2 p, float blur, float barT) {
    float bk = bokeh * gSize;
    float Rb = mix(0.0030, 0.030, blur) * bk;
    float soft = mix(0.0012, 0.0040, blur) * gEdge;
    float energy = mix(1.0, 0.85, blur) * gBright;
    float hal = mix(0.35, 0.9, blur) * gBright;
    float sharp = (1.0 - smoothstep(0.12, 0.45, blur)) * gDetail;
    vec2 q = p - VP;
    float r2 = dot(q * vec2(0.8, 1.5), q * vec2(0.8, 1.5));

    // Sky: deep and a little violet, with the city's glow on the horizon.
    vec3 col = vec3(0.005, 0.007, 0.017) + gC * 0.016 * (1.0 - smoothstep(-0.1, 0.6, p.y))
             + (gA * 0.5 + gB * 0.18) * 0.060 * exp(-pow((p.y - VP.y) * 2.4, 2.0))
             + (gA * 0.6 + gD * 0.4) * 0.05 * exp(-r2 * 7.0);
    float cl = vnoiseS(p * vec2(2.2, 3.5) + vec2(0.0, 1.0));
    col += (gA * 0.35 + gC * 0.5 + gB * 0.15) * 0.050 * smoothstep(0.35, 0.8, cl) * smoothstep(-0.05, 0.45, p.y);

    // The two walls: facades, then the lit windows on them.
    for (int s = 0; s < 2; s++) {
        float fs = float(s);
        float sg = s == 0 ? -1.0 : 1.0;
        float X = sg * (3.3 + 0.35 * fs);
        float ax = q.x * sg;
        if (ax > 0.003) {
            float z = min(FOC * abs(X) / ax, 60.0);
            float Y = CAMH + q.y * z / FOC;
            if (z > 1.05) {
                float lot = floor(z / 4.3 + 0.17 * fs);
                float fz = fract(z / 4.3 + 0.17 * fs);
                float spl = 0.3 + 0.4 * _hash12(vec2(lot, 3.1 + fs));
                float bid = lot * 2.0 + (fz < spl ? 0.0 : 1.0) + 40.0 * fs;
                float hb = _hash12(vec2(bid, 5.5));
                float top = 6.0 + 22.0 * hb * hb;
                float sY = soft * z / FOC;
                float inside = (1.0 - smoothstep(top - sY, top + sY, Y)) * smoothstep(-0.2, 0.1, Y);
                float haze = 1.0 - exp(-z * 0.055);
                float fb = _hash12(vec2(floor(Y / 0.8), bid));
                vec3 fac = vec3(0.012, 0.015, 0.028) * (0.4 + 1.6 * hb) + gC * 0.006 * hb;
                fac += gA * 0.020 * exp(-Y * 0.20) / (1.0 + 0.05 * z);
                fac += mix(gD, gE, fract(hb * 7.0)) * 0.040 * (0.3 + 0.9 * fb) * smoothstep(0.35, 0.8, _hash12(vec2(bid, 9.9))) * exp(-Y * 0.06) * (1.0 - haze);
                fac = mix(fac, (gA * 0.25 + gC * 0.50 + gD * 0.15) * 0.038, haze);
                if (sharp > 0.01) {
                    // In focus the dark windows show: a faint grid of glass,
                    // and a brighter ledge at the foot of every storey.
                    float gw = step(0.16, fract(z / 0.75)) * step(0.20, fract(Y / 0.65));
                    float ledge = 1.0 - smoothstep(0.0, 0.05, abs(fract(Y / 0.65) - 0.02));
                    fac += (gC * 0.5 + gD * 0.5) * (0.0105 * gw + 0.006 * ledge) * (1.0 - smoothstep(5.0, 17.0, z)) * sharp;
                    // The masses of the buildings, lit from the street.
                    fac += (vec3(0.020, 0.025, 0.040) * (0.5 + hb) + gA * 0.05 * exp(-Y * 0.30)) * (1.0 - haze) * sharp;
                }
                col = mix(col, fac, inside * step(1.05, z));
                float zw = 0.75;
                float yw = 0.65;
                float iz = floor(z / zw);
                float iy = floor(Y / yw);
                // In focus a window keeps to its own place on the grid, so the
                // pixel's own cell is the only one that can light it.
                float dyMax = (quality > 0.5 && blur >= 0.5) ? 1.0 : 0.0;
                float dzMax = blur >= 0.5 ? 1.0 : 0.0;
                for (int dz = -1; dz <= 1; dz++) {
                    for (int dy = -1; dy <= 1; dy++) {
                        if (abs(float(dy)) > dyMax || abs(float(dz)) > dzMax) { continue; }
                        col += windowLight(p, vec2(iz + float(dz), iy + float(dy)), zw, yw, X, fs, blur, soft, Rb, energy, 1.0);
                    }
                }
            }
        }
    }

    // The road: wet, dark, with a sheen of the sky, lane dashes and, in
    // focus, the windows mirrored in it.
    float zg = 1e3;
    float xg = 0.0;
    if (q.y < -0.0004) {
        zg = min(FOC * CAMH / (-q.y), 90.0);
        xg = q.x * zg / FOC;
        if (abs(xg) < 3.3 + 0.35 * step(0.0, xg)) {
            float ex = exp(-zg * 0.09);
            vec3 road = vec3(0.008, 0.010, 0.015) + (gC * 0.5 + gA * 0.5) * 0.035 * ex;
            float dash = step(fract(zg / 3.4), 0.42) * (1.0 - smoothstep(0.08, 0.16, abs(xg)));
            road += gD * 0.05 * dash * ex;
            road += gA * 0.018 * exp(-xg * xg * 0.12) * exp(-zg * 0.05);
            if (sharp > 0.01) {
                float pud = smoothstep(0.55, 0.8, vnoiseS(vec2(xg * 0.9, zg * 0.35)));
                road += (gA * 0.5 + gC * 0.5) * 0.030 * pud * exp(-zg * 0.06) * sharp;
            }
            col = road;
        }
    }

    // In focus the lit windows are mirrored in the wet road.
    if (sharp > 0.01 && q.y < 0.0 && quality > 0.5) {
        for (int s = 0; s < 2; s++) {
            float fs = float(s);
            float sg = s == 0 ? -1.0 : 1.0;
            float X = sg * (3.3 + 0.35 * fs);
            float ax = q.x * sg;
            if (ax > 0.003) {
                float z = min(FOC * abs(X) / ax, 60.0);
                float Y = CAMH + q.y * z / FOC;
                if (Y < 0.0 && z > 1.05) {
                    float iz = floor(z / 0.75);
                    float iy = floor(-Y / 0.65);
                    col += windowLight(p, vec2(iz, iy), 0.75, 0.65, X, fs, blur, soft, Rb, energy, -1.0)
                         * (0.17 + 0.08 * sin(p.y * 140.0)) * sharp;
                }
            }
        }
    }

    // Street lamps down both sides, fading into the glow before they crowd.
    for (int s = 0; s < 2; s++) {
        float fs = float(s);
        float sg = s == 0 ? -1.0 : 1.0;
        float Xl = sg * 2.75;
        float ax = max(q.x * sg, 0.002);
        float zInv = min(FOC * 2.75 / ax, 80.0);
        float z0 = 1.3 + 1.7 * fs;
        float dzl = 3.4;
        float i0 = floor((zInv - z0) / dzl + 0.5);
        for (int k = -1; k <= 1; k++) {
            float i = i0 + float(k);
            float zi = z0 + i * dzl;
            if (i >= 0.0 && ax > 0.003) {
                float fade = 1.0 - smoothstep(8.0, 14.0, zi);
                vec2 sp = VP + FOC * vec2(Xl, 3.8 - CAMH) / zi;
                float r = Rb * (0.8 + 0.9 / zi + 0.15 * _hash12(vec2(i, fs)));
                float a = lightAt(p, sp, r, soft, blur, vec2(1.0));
                vec3 lc = mix(gA, gE, 0.35 * _hash12(vec2(i, 2.0 + fs))) * (1.0 + 0.25 * _hash12(vec2(i, 4.0 + fs)));
                col += lc * (a * 1.8 * energy + haloAt(p, sp, r) * 0.55 * hal) * fade;
                float yg = VP.y - FOC * CAMH / zi;
                float yr = VP.y - FOC * (3.8 + CAMH) / zi;
                col += lc * streakAt(p, sp.x, yg, yr - 0.01, r, blur) * 0.55 * energy * fade;
                if (sharp > 0.01) {
                    // The pole, a dark line with a lit edge.
                    col += lc * 0.50 * exp(-dot(p - sp, p - sp) / (0.0001 + 0.0016 / (zi * zi) + 0.00005 * zi)) * fade * sharp;
                    float inPole = step(yg, p.y) * step(p.y, sp.y);
                    float pw = FOC * 0.04 / zi;
                    col += gA * 0.05 * inPole * (1.0 - smoothstep(pw * 0.5, pw * 1.6, abs(p.x - sp.x + pw * 0.5))) * fade * sharp;
                    col *= 1.0 - 0.8 * inPole * (1.0 - smoothstep(pw * 0.4, pw * 0.9, abs(p.x - sp.x))) * fade * sharp;
                }
                if (q.y < 0.0) {
                    vec2 dg = vec2(xg - Xl, zg - zi);
                    col += gA * 0.11 * exp(-(dg.x * dg.x * 1.4 + dg.y * dg.y * 0.45)) * fade;
                }
            }
        }
    }

    // Traffic signals hanging over the street.
    for (int k = 0; k < 3; k++) {
        float fk = float(k);
        float zi = 6.2 + 5.0 * fk * (1.0 + 0.1 * fk);
        float hc = _hash12(vec2(fk, 31.0));
        vec3 lc = hc < 0.4 ? gB : (hc < 0.75 ? vec3(0.12, 1.0, 0.35) : gE);
        vec2 sp = VP + FOC * vec2(-0.3 + 0.5 * fk, 5.3 - CAMH) / zi;
        float r = Rb * 0.85;
        col += lc * (lightAt(p, sp, r, soft, blur, vec2(1.0)) * 1.5 * energy + haloAt(p, sp, r) * 0.5 * hal);
        float yg = VP.y - FOC * CAMH / zi;
        float yr = VP.y - FOC * (5.3 + CAMH) / zi;
        col += lc * streakAt(p, sp.x, yg, yr, r, blur) * 0.6 * energy;
    }

    // Lights close to the glass: huge discs, only seen out of focus.
    if (blur > 0.5 && quality > 0.5) {
        float cellN = 0.30;
        vec2 nc = floor(p / cellN);
        vec3 hn = vec3(_hash12(nc + 81.0), _hash12(nc + 82.0), _hash12(nc + 83.0));
        float rn = (0.05 + 0.065 * hn.x) * bk;
        rn = min(rn, 0.46 * cellN);
        vec2 cn = (nc + 0.5 + (hn.yz - 0.5) * (1.0 - 2.0 * rn / cellN)) * cellN;
        if (hn.x + hn.y * 0.5 > 0.52) {
            float hp = _hash12(nc + 84.0);
            vec3 nl = hp < 0.40 ? gA : (hp < 0.70 ? gE : (hp < 0.80 ? gB : (hp < 0.90 ? gC : gF)));
            col += nl * lightAt(p, cn, rn, soft * 3.0, blur, vec2(1.0)) * 0.30 * energy;
        }
    }

    // Cars: oncoming headlights on the left lane, tail lights on the right,
    // each lane a stream that crosses in four bars; the mids sweep them.
    for (int l = 0; l < 2; l++) {
        float fl = float(l);
        float lx = l == 0 ? -1.55 : 1.65;
        for (int j = 0; j < 3; j++) {
            float ph = fract(barT * 0.25 + float(j) * 0.3333 + 0.21 * fl);
            float zc = l == 0 ? mix(26.0, 1.3, ph) : mix(1.5, 26.0, ph);
            float fade = smoothstep(1.2, 2.6, zc) * (1.0 - smoothstep(20.0, 27.0, zc));
            float k = fade * traffic * (0.10 + 0.90 * smoothstep(26.0, 3.0, zc)) * (0.55 + 0.9 * gMidK);
            vec2 bc = VP + FOC * vec2(lx, 0.50 - CAMH) / zc;
            vec2 bh = FOC * vec2(0.86, 0.36) / zc;
            // A car's lights reach only so far sideways: skip the rest.
            if (fade <= 0.0 || abs(p.x - bc.x) > bh.x + 0.12 + 6.0 * Rb) { continue; }
            if (sharp > 0.01) {
                // The car itself, a dark body with a lit roof line.
                vec2 e = abs(p - bc) - bh + 0.2 * bh.y;
                float sdb = length(max(e, 0.0)) + min(max(e.x, e.y), 0.0) - 0.2 * bh.y;
                float cov = 1.0 - smoothstep(-0.0008, 0.0008, sdb);
                float roof = (1.0 - smoothstep(0.0, 0.22 * bh.y, abs(p.y - (bc.y + bh.y * 0.9)))) * cov;
                col = mix(col, vec3(0.006, 0.007, 0.011) + gA * 0.006, cov * fade * 0.9 * sharp);
                col += mix(gC, gA, fl) * 0.05 * roof * fade * sharp;
            }
            for (int e = 0; e < 2; e++) {
                float X = lx + (float(e) - 0.5) * 0.75;
                vec2 sp = VP + FOC * vec2(X, 0.62 - CAMH) / zc;
                float r = Rb * clamp(0.40 + 1.1 / zc, 0.45, 1.3);
                vec3 lc = l == 0 ? mix(gD, gE, 0.3) * 1.5 : gB * 1.6;
                col += lc * (lightAt(p, sp, r, soft, blur, vec2(1.0)) * energy + haloAt(p, sp, r) * 0.24 * hal) * k;
                float yg = VP.y - FOC * CAMH / zc;
                float yr = VP.y - FOC * (0.62 + CAMH) / zc;
                col += lc * streakAt(p, sp.x, yg, yr - 0.02, r, blur) * 0.55 * energy * k;
                col += lc * 0.30 * exp(-dot(p - sp, p - sp) / (0.00015 + 0.0006 / zc)) * k * sharp;
            }
        }
    }
    return col;
}

// --------------------------------------------------------------- the glass

float gAlpha;     // coverage of the nearest drop or runner
vec2 gQ;          // position inside it, -1 to 1
float gRad;
vec2 gCen;
float gSd;        // signed distance to its edge
float gClear;     // wiped by a runner
float gPx;
float gSoftK = 1.0;   // edges soften as the lens leaves the glass
float gGrow = 1.0;    // and the drops swell
float gShed = 0.0;    // drops shaken loose
float gTrail = 1.0;   // runners' trails lengthen while the sheets fall

float wig(float y, float h1) {
    return 0.004 * sin(y * 31.0 + h1 * 20.0) + 0.0025 * sin(y * 77.0 + h1 * 9.0);
}

void accept(float d, vec2 centre, float rad, vec2 qn) {
    float soft = gPx * gSoftK;
    float a = 1.0 - smoothstep(-soft, soft, d);
    if (d < gSd) { gSd = d; }
    if (a > gAlpha) { gAlpha = a; gQ = qn; gRad = rad; gCen = centre; }
}

// One drop: a teardrop-ish, wobbling circle, taller than wide by `asp`.
void consider(vec2 centre, float rr, float seed, vec2 p, float asp, float wobA) {
    rr *= gGrow;
    vec2 q = p - centre;
    q.x *= 1.0 + 0.10 * clamp(q.y / rr, -1.0, 1.0);
    q.y /= asp;
    float wob = 1.0 + wobA * (0.07 * sin(5.5 * q.x / rr + seed * 13.0) * sin(4.0 * q.y / rr + seed * 7.0)
              + 0.04 * sin(3.0 * (q.x - q.y) / rr + seed * 5.0));
    accept(length(q) - rr * wob, centre, rr, q / rr);
}

float smin(float a, float b, float k) {
    float h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

// Two drops that have run together into one lumpy body.
void merged(vec2 c0, float r0, vec2 c1, float r1, float seed, vec2 p) {
    r0 *= gGrow;
    r1 *= gGrow;
    c1 = c0 + (c1 - c0) * gGrow;
    float k = 0.55 * min(r0, r1);
    float w0 = 1.0 + 0.09 * sin(4.0 * (p.x - c0.x) / r0 + seed * 9.0) * sin(3.0 * (p.y - c0.y) / r0 + seed * 4.0);
    float d = smin(length(p - c0) - r0 * w0, length(p - c1) - r1, k);
    float rm = 0.5 * (r0 + r1 + length(c1 - c0));
    vec2 cm = (c0 * r0 + c1 * r1) / (r0 + r1);
    accept(d, cm, rm, (p - cm) / rm);
}

// Drops stand in clusters: one fat drop, usually a partner run into it, and
// a few small satellites. Each cluster lives inside its own cell, so nothing
// is ever cut and nothing sits on a lattice.
void cluster(vec2 p, float cell, float chance, float seed, float tapT, float cyc, float rainAmt) {
    vec2 bc = floor(p / cell);
    vec3 hb = vec3(_hash12(bc + seed), _hash12(bc + seed + 1.0), _hash12(bc + seed + 2.0));
    if (_hash12(bc + seed + 3.0) >= chance * rainAmt) { return; }
    float a = mod(tapT * (0.35 + 0.65 * hb.z) - hb.z * cyc, cyc);
    float life = cyc * 0.8;
    if (a >= life) { return; }
    vec2 cen = (bc + 0.5 + (hb.xy - 0.5) * 0.30) * cell;
    float ext = 0.34 * cell;
    if (length(p - cen) > ext) { return; }
    float g = (0.3 + 0.7 * smoothstep(0.0, 0.6, a)) * (1.0 + 0.25 * exp(-a * 5.0) * sin(a * 10.0 + 1.0));
    g *= 1.0 - smoothstep(life - 4.0, life, a);
    // The slam shakes drops loose: most are gone, then they form again.
    g *= 1.0 - 0.92 * gShed * step(_hash12(bc + seed + 4.0), 0.75);
    float scale = cell / 0.24;
    float r0 = min((0.011 + 0.022 * hb.x * hb.x) * dropSize * scale, 0.41 * ext) * g;
    consider(cen, r0, hb.x, p, 1.0 + 0.25 * hb.y, 1.0);
    float h4 = _hash12(bc + seed + 5.0);
    if (h4 < 0.7) {
        float ang = hb.y * TAU;
        float r1 = r0 * (0.40 + 0.40 * _hash12(bc + seed + 6.0));
        float off = (r0 + r1) * 0.80;
        if (off + r1 < ext * 0.95) {
            merged(cen, r0, cen + vec2(cos(ang), sin(ang)) * off, r1, hb.z, p);
        }
    }
    int nSat = quality > 0.5 ? 3 : 1;
    for (int i = 0; i < 3; i++) {
        if (i >= nSat) { break; }
        float fi = float(i);
        vec3 hs = vec3(_hash12(bc + seed + 10.0 + fi), _hash12(bc + seed + 20.0 + fi), _hash12(bc + seed + 30.0 + fi));
        float rs = (0.0035 + 0.0095 * hs.y * hs.y) * dropSize * scale * g;
        float dist = r0 + rs + 0.006 * scale + 0.030 * hs.x * scale;
        if (dist + rs < ext) {
            float an = hs.z * TAU + fi * 2.1;
            consider(cen + vec2(cos(an), sin(an)) * dist, rs, hs.x, p, 1.0, 0.6);
        }
    }
}

// A column of runners: a drop that gathers, sets off, stops, goes, and
// leaves a wiped path with a few broken beads in it.
void runner(vec2 p, float cw, float rmin, float rmax, float seed, float rainT, float runAmt) {
    float ci = floor(p.x / cw);
    float h3 = _hash12(vec2(ci, 3.77 + seed));
    if (h3 > 0.04 + 0.70 * runAmt) { return; }
    float h1 = _hash12(vec2(ci, 1.31 + seed));
    float h2 = _hash12(vec2(ci, 2.17 + seed));
    float period = mix(11.0, 28.0, h2);
    float u = fract(rainT / period + h1);
    float u2 = u + 0.03 * sin(TAU * 4.0 * u + h1 * TAU) + 0.012 * sin(TAU * 11.0 * u + h2 * 6.0);
    float yh = 0.66 - 1.32 * u2;
    float rr = min((rmin + (rmax - rmin) * h2 * h2 + 0.004 * h1) * dropSize, 0.42 * cw);
    rr *= 1.0 - 0.18 * u;
    float wT = rr * 0.80;
    float room = cw - 2.0 * rr - 0.014;
    float cx = (ci + 0.5) * cw + (h3 - 0.5) * max(room, 0.0) * 0.6;
    float rrr = rr * mix(0.35, 1.0, smoothstep(0.0, 0.1, u));
    float t = p.y - yh;
    if (abs(t) < rr * 1.5 * gGrow) { consider(vec2(cx + wig(yh, h1), yh), rrr, h2, p, 1.15, 1.0); }
    float lc = (0.35 + 0.55 * h2) * gTrail;
    if (t < -0.01 || t > lc || abs(p.x - cx) > wT * 2.0 + 0.012) { return; }
    float xc = cx + wig(p.y, h1);
    float dx = abs(p.x - xc);
    float nz = vnoiseS(vec2(p.y * 55.0, ci * 3.1 + seed)) - 0.5;
    float wd = wT * (1.0 - 0.45 * clamp(t / lc, 0.0, 1.0)) * (1.0 + 0.35 * nz);
    float tm = smoothstep(-0.01, 0.01, t) * (1.0 - smoothstep(0.0, lc, t))
             * smoothstep(0.0, 0.05, u) * (1.0 - smoothstep(0.92, 0.99, u));
    gClear = max(gClear, tm * (1.0 - smoothstep(wd * 0.75, wd * 1.35, dx)));
    if (quality > 0.5) {
        // Little beads the runner left in its path, broken and uneven.
        float cell = 0.060;
        float cyl = floor(p.y / cell);
        vec3 hq = vec3(_hash12(vec2(ci, cyl + 50.0 + seed)), _hash12(vec2(ci, cyl + 60.0 + seed)), _hash12(vec2(ci, cyl + 70.0 + seed)));
        float ys = (cyl + 0.2 + 0.6 * hq.x) * cell;
        float gone = ys - yh;
        float fade = step(0.0, gone) * (1.0 - smoothstep(0.30, 0.8, gone)) * (1.0 - smoothstep(0.9, 0.98, u)) * step(hq.y, 0.28);
        if (fade > 0.01) {
            float rs = (0.0030 + 0.0065 * hq.z * hq.z) * fade * dropSize;
            consider(vec2(xc + (hq.z - 0.5) * wd * 1.1, ys), rs, hq.z, p, 1.0, 1.0);
        }
    }
}

void glassField(vec2 p, float rainT, float tapT, float rainAmt, float runAmt, float sheet) {
    gAlpha = 0.0;
    gQ = vec2(0.0);
    gRad = 0.01;
    gCen = p;
    gSd = 1.0;
    gClear = 0.0;
    runner(p, 0.087, 0.014, 0.034, 0.0, rainT, runAmt);
    runner(p, 0.150, 0.030, 0.056, 7.3, rainT * 0.83 + 40.0, runAmt * 0.8);
    if (sheet > 0.02) {
        // The slam: a third, finer set of runners joins in for a few seconds.
        runner(p, 0.061, 0.008, 0.022, 15.1, rainT * 1.3 + 11.0, sheet);
    }
    cluster(p, 0.24, 0.62, 41.0, tapT, 52.0, mix(0.35, 1.0, rainAmt));
    if (quality > 0.5) { cluster(p, 0.16, 0.22, 91.0, tapT, 37.0, mix(0.2, 1.0, rainAmt)); }
}

// ---------------------------------------------------------------- the picture

vec3 tone(vec3 x) {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0);
}

// What every pass sets before it draws the city: size, exposure and softness
// from the music, the slam's burst, the mids.
void cityState(float age, float lv, float bass, float mids) {
    float burst = burstOf(age);
    gSize = (0.60 + 0.40 * lv + 0.20 * bass * lv) * (1.0 + 1.2 * burst);
    gBright = (0.50 + 0.50 * lv) * (1.0 + 0.9 * burst);
    gMidK = mids;
    gEdge = 1.0 + 1.1 * (1.0 - lv);
}

vec4 cityPass() {
    // On a slow GPU the drops see the bokeh too, and the sharp street is skipped.
    if (quality < 0.5) { return vec4(texture(bokehBuf, _uv).rgb, 1.0); }
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c2 = texelFetch(clock, ivec2(2, 0), 0);
    palettes();
    cityState(c0.z, c2.x, c2.y, c2.z);
    gSize = 1.0;
    gEdge = 1.0;
    vec3 c = city(_uvc, 0.10, syn_BeatTime * 0.25);
    return vec4(c, 1.0);
}

vec4 bokehPass() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c2 = texelFetch(clock, ivec2(2, 0), 0);
    float fb = smoothstep(0.0, 0.75, focusOf(c0.z));
    palettes();
    cityState(c0.z, c2.x, c2.y, c2.z);
    // Pulled to the street the discs shrink into points.
    gSize = mix(gSize, 1.0, fb);
    gEdge = mix(gEdge, 1.0, fb);
    gBright = mix(gBright, 1.0, fb);
    float blurB = mix(0.40, 1.0, fog) * (1.0 - 0.90 * fb);
    vec3 c = city(_uvc, blurB, syn_BeatTime * 0.25);
    return vec4(c, 1.0);
}

vec4 panel() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    vec4 c2 = texelFetch(clock, ivec2(2, 0), 0);
    float rainT = c0.y;
    float age = c0.z;
    float focus = focusOf(age);
    float burst = burstOf(age);
    float sheet = sheetOf(age);
    float lv = c2.x;
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    float asp = RENDERSIZE.x / RENDERSIZE.y;

    palettes();
    vec2 p0 = _uvc;
    gPx = 0.75 / RENDERSIZE.y;
    vec2 shift = vec2(c1.y * 0.012, c1.y * 0.004) * shiver;
    vec2 p = p0 - shift;
    vec2 uvb = _uv - shift / vec2(asp, 1.0) * 0.3;

    // Out of focus the glass is a soft, swollen version of itself.
    gSoftK = 1.0 + 16.0 * focus;
    gGrow = 1.0 + 0.45 * focus;
    gShed = burst;
    gTrail = 1.0 + 2.2 * sheet;
    float runAmt = clamp(rain * (0.04 + 0.96 * lv * lv) + rain * 0.9 * sheet, 0.0, 1.0);
    glassField(p, rainT, c1.x, rain * (0.45 + 0.55 * lv) , runAmt, sheet * rain);

    // The street behind the glass: bokeh while the lens is on the pane, and
    // the sharp, full-resolution city once it has been pulled to the street.
    vec3 bokehC = texture(bokehBuf, uvb).rgb;
    float fx = smoothstep(0.55, 0.85, focus);
    if (fx > 0.001 && quality > 0.5) {
        cityState(age, lv, c2.y, c2.z);
        gSize = 1.0;
        gEdge = 1.0;
        gBright = 1.35 + 0.15 * burst;
        gDetail = 1.0;
        bokehC = mix(bokehC, city(p0, 0.05, syn_BeatTime * 0.25), fx);
    }
    vec3 citySharp = texture(cityBuf, uvb).rgb;

    // The veil: the same softened further, then the milky film itself.
    vec3 veil = bokehC;
    float nTap = quality > 0.5 ? 6.0 : 2.0;
    float aStep = 6.2831853 / nTap;
    vec3 glare = vec3(0.0);
    for (int k = 0; k < 6; k++) {
        if (float(k) < nTap) {
            float a = float(k) * aStep + 0.3;
            veil += texture(bokehBuf, uvb + vec2(cos(a) / asp, sin(a)) * 0.042).rgb;
            if (quality > 0.5) { glare += texture(bokehBuf, uvb + vec2(cos(a + 0.6) / asp, sin(a + 0.6)) * 0.13).rgb; }
        }
    }
    veil *= 1.0 / (nTap + 1.0);
    glare = quality > 0.5 ? glare / nTap : veil;
    float patchy = quality > 0.5 ? 0.62 + 0.38 * smoothstep(0.25, 0.75, vnoiseS(p0 * 2.3 + 4.0)) : 0.8;
    // Quiet glass is misted; with the music up it clears a little.
    float film = fog * patchy * (1.25 - 0.50 * lv);
    float milk = clamp(film, 0.0, 1.0) * (1.0 - gClear) * (1.0 - focus) * (1.0 - 0.55 * burst);
    // A fine uneven grain in the film, never a dot.
    float grain = quality > 0.5 ? 1.0 + 0.22 * (vnoiseS(p0 * 85.0) - 0.5) + 0.16 * (vnoiseS(p0 * 210.0 + 7.0) - 0.5) : 1.0;
    vec3 bg = mix(bokehC, veil * 0.80, milk * 0.90) + (vec3(0.42, 0.50, 0.66) * 0.050 + glare * 0.30) * milk * grain;
    // Wiped lanes: clear, sharper and brighter than the glass around them.
    vec3 lane = (bokehC * 1.3 + citySharp * 1.3 * (1.0 - fx)) * 1.15;
    bg = mix(bg, lane, gClear * 0.95);
    // The water ridge at each side of a wiped lane catches the light.
    bg += (vec3(0.55, 0.62, 0.80) * 0.030 + glare * 0.12) * smoothstep(0.08, 0.3, gClear) * (1.0 - smoothstep(0.3, 0.6, gClear)) * (1.0 - focus);

    vec3 col = bg;

    float drop = gAlpha;
    if (drop > 0.004) {
        float rho = length(gQ);
        float big = smoothstep(0.004, 0.012, gRad / gGrow);
        float sharpK = 1.0 - 0.9 * focus;   // an out-of-focus drop shows no picture
        // The drop is a lens: an upside-down picture of the street behind it.
        float region = max(gRad * 8.5, 0.05);
        vec2 c = mix(gCen, vec2(0.0, 0.0), 0.3);
        vec2 uvq = c - gQ * region * (1.0 + 0.30 * rho * rho);
        vec2 uq = vec2(uvq.x / asp + 0.5, uvq.y + 0.5);
        float dl = region * 0.16;
        vec3 shp = texture(cityBuf, uq + vec2(dl / asp, dl)).rgb + texture(cityBuf, uq + vec2(-dl / asp, dl)).rgb
                 + texture(cityBuf, uq + vec2(dl / asp, -dl)).rgb + texture(cityBuf, uq + vec2(-dl / asp, -dl)).rgb;
        shp *= 0.25;
        vec3 sft = texture(bokehBuf, uq).rgb;
        vec3 img = mix(sft, shp, 0.30) * 2.7 + gC * 0.012 + 0.01;
        img = mix(vec3(dot(img, vec3(0.3, 0.55, 0.15))), img, 1.12);
        // Out of focus: a soft wash of the street's own light.
        img = mix(img, veil * 1.6 + glare * 0.5 + 0.02, focus);
        vec2 nq = gQ / max(rho, 0.001);
        float side = dot(nq, normalize(vec2(-0.5, 0.85)));
        float rim = smoothstep(0.60, 1.0, rho);
        img *= 1.0 - rim * mix(0.82, 0.30, 0.5 + 0.5 * side) * (1.0 - 0.6 * focus);
        // a thin bright edge facing the light, and the focus of light low inside
        float ring = smoothstep(0.82, 0.95, rho) * (1.0 - smoothstep(0.96, 1.0, rho));
        vec3 lum = vec3(0.4) + 0.6 * (veil + bokehC);
        img += (vec3(0.85, 0.92, 1.0) * 0.35 + lum * 0.9) * ring * smoothstep(0.0, 0.8, side) * (0.5 + 0.5 * big) * sharpK;
        img += lum * 1.1 * exp(-pow((rho - 0.76) / 0.12, 2.0)) * smoothstep(0.1, 0.9, -side) * big * (0.4 + 0.6 * sharpK);
        // one soft pin of the lamp's light, never a cross
        vec2 sp = gQ - vec2(-0.34, 0.42);
        img += vec3(1.0, 0.96, 0.9) * exp(-dot(sp, sp) / (0.012 * big + 0.004)) * (0.7 + 1.4 * high) * big * sharpK;
        vec2 sp2 = gQ - vec2(0.36, -0.46);
        img += vec3(0.6, 0.7, 0.9) * 0.22 * exp(-dot(sp2, sp2) / 0.03) * big * sharpK;
        // beads too small to be a picture are bright specks
        img += (1.0 - big) * (bokehC * 2.0 + vec3(0.04, 0.05, 0.07)) * sharpK;
        col = mix(col, img, drop * mix(0.55, 1.0, big) * mix(1.0, 0.72, focus));
    }
    // A dark halo just outside a drop, where the water bends the street away.
    float halo = exp(-pow(max(gSd, 0.0) / (0.0045 * gSoftK), 2.0)) * (1.0 - drop) * smoothstep(0.004, 0.012, gRad / gGrow);
    col *= 1.0 - 0.45 * halo * (1.0 - 0.5 * focus);

    col *= brightness;
    col = tone(col * 0.95);
    col = pow(col, vec3(1.07));
    col = mix(col, col * vec3(0.86, 1.0, 1.1), 0.30 + 0.15 * focus - 0.12 * lv);
    float vig = 1.0 - 0.40 * dot(p0, p0);
    col *= vig;
    col += (_hash12(_xy + fract(TIME) * 71.0) - 0.5) * (1.5 / 255.0);
    return vec4(max(col, 0.0), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return clockPass(); }
    if (PASSINDEX == 1) { return bokehPass(); }
    if (PASSINDEX == 2) { return cityPass(); }
    return panel();
}
