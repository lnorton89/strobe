// Midnight Rain: a wet window at night, a rainy street out of focus behind it.
//
// SUBJECT. A photograph of a city street at night shot through a rained-on
// window. Behind the glass there is real depth: two walls of buildings
// running to a vanishing point with irregular lit windows, a wet road, a
// row of lamps down each side, oncoming headlights and receding tail lights,
// a few traffic signals, and the lights' reflections smeared down the road.
// It is drawn twice from one projected description: nearly sharp at half
// resolution (what the drops see) and as bokeh at quarter resolution (what
// the camera sees, because it is focused on the glass).
//
// THE GLASS. Fine condensation covers it, an uneven fog lies over that, and
// runners wipe clear paths through both, leaving a few broken beads. Every
// bead is a lens: a dark edge that is thicker on the shadow side, a bright
// rim and a pin of light facing the lamp, a bright caustic low inside, and
// one soft upside-down picture of the street. Sizes run from mist to fat
// runners. Nothing is drawn from a lattice: each bead lives inside its cell,
// so no disc is ever cut.
//
// MUSIC. Hats tap new beads onto the glass (a tap clock that runs faster on
// each hat), kicks nudge a damped spring that shivers the pane (the drops
// move with the glass, the city does not), and cars stream down both lanes,
// a lane's worth every four bars of syn_BeatTime. The mids breathe the bokeh.
//
// THE DROP. `suspend` stops the rain dead in mid-run: the rate of the rain
// clock falls to zero in a fifth of a second, the pane keeps shivering,
// everything hangs while every lens turns bright and sharp and the street
// blooms, and then the rate goes negative so every drop climbs back up its
// own trail before the rain settles to normal.
//
// Four passes: a small float clock, the bokeh, the nearly sharp street (what
// the drops see), the window.

const float TAU = 6.2831853;

float stepDt(float prevTime) {
    float d = TIME - prevTime;
    return (d > 0.0 && d < 0.2) ? d : 1.0 / 60.0;
}

// The rain clock's rate: normal, dead stop, a hang, then upward, then home.
float rainRate(float age) {
    float stop = smoothstep(0.0, 0.18, age);
    float up = smoothstep(2.8, 3.8, age);
    float back = smoothstep(9.5, 12.5, age);
    float rate = (1.0 - stop) - 2.2 * up;
    return mix(rate, 1.0, back);
}

// Texel 0: x last scene time, y rain clock, z seconds since suspend, w the
//          bang counter's target. Texel 1: x tap clock, y pane spring
//          position, z its velocity.
vec4 clockPass() {
    vec4 prev0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 prev1 = texelFetch(clock, ivec2(1, 0), 0);
    float bangCounter = suspend;
    float tgt = ceil(bangCounter - 0.02);
    bool fresh = prev0.x <= 0.0;
    float dt = fresh ? 1.0 / 60.0 : stepDt(prev0.x);
    float age = fresh ? 100.0 : (tgt > prev0.w + 0.5 ? 0.0 : min(prev0.z + dt, 100.0));
    float rate = rainRate(age);
    float hat = clamp(syn_HighHits, 0.0, 1.0) * reactivity;
    float kick = clamp(syn_BassHits, 0.0, 1.0) * reactivity;
    if (_xy.x < 1.0) {
        float rainT = fresh ? TIME * speed : prev0.y + dt * rate * speed;
        return vec4(TIME, rainT, age, tgt);
    }
    if (fresh) { return vec4(TIME * 0.4, 0.0, 0.0, 0.0); }
    float tap = prev1.x + dt * (0.4 + 7.0 * hat) * clamp(rate + 0.15, 0.0, 1.0);
    float sdt = min(dt, 0.033);
    float v = prev1.z + (-900.0 * prev1.y - 14.0 * prev1.z + 260.0 * kick) * sdt;
    float s = clamp(prev1.y + v * sdt, -2.0, 2.0);
    return vec4(tap, s, v, 0.0);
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
// a streak that starts at its foot. One function draws it at any focus; the
// sharp copy feeds the drops (each is a lens) and the soft copy is the
// bokeh behind the fogged glass.

const vec2 VP = vec2(0.10, 0.035);   // where the street ends
const float FOC = 0.34;              // screen units per world unit at depth 1
const float CAMH = 1.25;             // eye height above the road

vec3 gA;      // sodium amber
vec3 gB;      // taxi red
vec3 gC;      // cold teal
vec3 gD;      // warm white

void palettes() {
    int s = int(floor(palette + 0.5));
    if (s == 0) {         // sodium, taxi, teal
        gA = vec3(1.0, 0.52, 0.12); gB = vec3(1.0, 0.10, 0.07);
        gC = vec3(0.08, 0.62, 0.72); gD = vec3(1.0, 0.82, 0.58);
    } else if (s == 1) {  // neon alley
        gA = vec3(1.0, 0.12, 0.55); gB = vec3(0.55, 0.15, 1.0);
        gC = vec3(0.05, 0.75, 1.0); gD = vec3(0.95, 0.85, 1.0);
    } else if (s == 2) {  // cold blue hour
        gA = vec3(0.30, 0.55, 1.0); gB = vec3(0.12, 0.30, 0.85);
        gC = vec3(0.10, 0.80, 0.85); gD = vec3(0.85, 0.92, 1.0);
    } else {              // late bar: reds and ambers
        gA = vec3(1.0, 0.38, 0.05); gB = vec3(0.90, 0.05, 0.10);
        gC = vec3(1.0, 0.70, 0.20); gD = vec3(1.0, 0.88, 0.70);
    }
}

vec3 pickLight(float h) {
    vec3 c = h < 0.45 ? gA : (h < 0.60 ? gB : (h < 0.76 ? gC : gD));
    return mix(c, vec3(1.0), 0.14);
}

// A disc of light: full inside, soft edge, a brighter rim when it is a bokeh.
float discAt(vec2 p, vec2 c, float r, float soft, float blur) {
    float sd = length(p - c) - r;
    float a = 1.0 - smoothstep(-soft, soft, sd);
    return a * (1.0 + 0.6 * blur * smoothstep(-0.35 * r, 0.0, sd));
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

// One lit window or sign on a wall, as a disc at its projected centre.
vec3 windowLight(vec2 p, vec2 cid, float zw, float yw, float X, float seed, float blur, float soft, float Rb, float energy) {
    float czn = (cid.x + 0.5 + 0.80 * (_hash12(cid + 2.0 + seed) - 0.5) + 0.60 * (_hash12(vec2(cid.y, 6.0 + seed)) - 0.5)) * zw;
    float cyn = (cid.y + 0.5 + 0.20 * (_hash12(cid + 8.0 + seed) - 0.5)) * yw;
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
    float h2 = _hash12(cid + 5.0 + seed);
    vec3 wc = h2 < 0.50 ? mix(gD, gA, sqrt(_hash12(cid + 3.0))) : (h2 < 0.62 ? gC * 1.5 : pickLight(_hash12(cid + 9.0)));
    float sign = step(0.955, _hash12(cid + 11.0 + seed));
    wc = mix(wc, pickLight(_hash12(cid + 13.0)) * 2.2, sign);
    vec2 sp = VP + FOC * vec2(X, cyn - CAMH) / czn;
    float spacing = FOC * min(abs(X) * zw / (czn * czn), yw / czn);
    float r = min(Rb * (0.35 + 1.5 * h2 * h2 + 0.9 * sign), 0.46 * spacing);
    r = max(r, 0.0012);
    float bw = (0.30 + 0.95 * h2 * h2 + 0.6 * ground) * clamp(r / (Rb * 0.6), 0.12, 1.0);
    float a = discAt(p, sp, r, max(soft, 0.45 * r * blur), blur);
    return wc * a * bw * energy * 0.62;
}

// The city at a focus: blur 0 is nearly sharp, 1 is a bokeh of big discs.
vec3 city(vec2 p, float blur, float barT, float bloom) {
    float bk = bokeh * (1.0 + 0.18 * bloom);
    float Rb = mix(0.0030, 0.030, blur) * bk;
    float soft = mix(0.0012, 0.0040, blur);
    float energy = mix(1.0, 0.85, blur) * (1.0 + 0.35 * bloom);
    float hal = mix(0.35, 0.9, blur) * (1.0 + 0.5 * bloom);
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
                fac += gA * 0.034 * exp(-Y * 0.20) / (1.0 + 0.05 * z);
                fac += mix(gD, gA, fract(hb * 7.0)) * 0.040 * (0.3 + 0.9 * fb) * smoothstep(0.35, 0.8, _hash12(vec2(bid, 9.9))) * exp(-Y * 0.06) * (1.0 - haze);
                fac = mix(fac, (gA * 0.25 + gC * 0.60 + gD * 0.15) * 0.038, haze);
                col = mix(col, fac, inside * step(1.05, z));
                float zw = 0.75;
                float yw = 0.65;
                float iz = floor(z / zw);
                float iy = floor(Y / yw);
                float dyMax = quality > 0.5 ? 1.0 : 0.0;
                for (int dz = -1; dz <= 1; dz++) {
                    for (int dy = -1; dy <= 1; dy++) {
                        if (abs(float(dy)) > dyMax) { continue; }
                        col += windowLight(p, vec2(iz + float(dz), iy + float(dy)), zw, yw, X, fs, blur, soft, Rb, energy);
                    }
                }
            }
        }
    }

    // The road: wet, dark, with a faint sheen of the sky and lane dashes.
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
            col = road;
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
                float a = discAt(p, sp, r, soft, blur);
                vec3 lc = mix(gA, vec3(1.0), 0.25) * (1.0 + 0.25 * _hash12(vec2(i, 4.0 + fs)));
                col += lc * (a * 1.8 * energy + haloAt(p, sp, r) * 0.55 * hal) * fade;
                float yg = VP.y - FOC * CAMH / zi;
                float yr = VP.y - FOC * (3.8 + CAMH) / zi;
                col += lc * streakAt(p, sp.x, yg, yr - 0.01, r, blur) * 0.55 * energy * fade;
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
        vec3 lc = hc < 0.4 ? gB : (hc < 0.75 ? vec3(0.12, 1.0, 0.35) : gA);
        vec2 sp = VP + FOC * vec2(-0.3 + 0.5 * fk, 5.3 - CAMH) / zi;
        float r = Rb * 0.85;
        col += lc * (discAt(p, sp, r, soft, blur) * 1.5 * energy + haloAt(p, sp, r) * 0.5 * hal);
        float yg = VP.y - FOC * CAMH / zi;
        float yr = VP.y - FOC * (5.3 + CAMH) / zi;
        col += lc * streakAt(p, sp.x, yg, yr, r, blur) * 0.6 * energy;
    }

    // Lights close to the glass: huge, dim discs, only seen out of focus.
    if (blur > 0.5 && quality > 0.5) {
        float cellN = 0.30;
        vec2 nc = floor(p / cellN);
        vec3 hn = vec3(_hash12(nc + 81.0), _hash12(nc + 82.0), _hash12(nc + 83.0));
        float rn = (0.05 + 0.065 * hn.x) * bk;
        rn = min(rn, 0.46 * cellN);
        vec2 cn = (nc + 0.5 + (hn.yz - 0.5) * (1.0 - 2.0 * rn / cellN)) * cellN;
        if (hn.x + hn.y * 0.5 > 0.45) {
            col += pickLight(_hash12(nc + 84.0)) * discAt(p, cn, rn, soft * 3.0, blur) * 0.12 * energy;
        }
    }

    // Cars: oncoming headlights on the left lane, tail lights on the right,
    // each lane a stream that crosses in four bars.
    for (int l = 0; l < 2; l++) {
        float fl = float(l);
        float lx = l == 0 ? -1.55 : 1.65;
        for (int j = 0; j < 3; j++) {
            float ph = fract(barT * 0.25 + float(j) * 0.3333 + 0.21 * fl);
            float zc = l == 0 ? mix(26.0, 1.3, ph) : mix(1.5, 26.0, ph);
            float fade = smoothstep(1.2, 2.6, zc) * (1.0 - smoothstep(20.0, 27.0, zc));
            for (int e = 0; e < 2; e++) {
                float X = lx + (float(e) - 0.5) * 0.75;
                vec2 sp = VP + FOC * vec2(X, 0.62 - CAMH) / zc;
                float r = Rb * clamp(0.40 + 1.1 / zc, 0.45, 1.3);
                vec3 lc = l == 0 ? vec3(1.0, 0.92, 0.75) * 1.5 : gB * 1.5;
                float k = fade * traffic * (0.10 + 0.90 * smoothstep(26.0, 3.0, zc));
                col += lc * (discAt(p, sp, r, soft, blur) * energy + haloAt(p, sp, r) * 0.22 * hal) * k;
                float yg = VP.y - FOC * CAMH / zc;
                float yr = VP.y - FOC * (0.62 + CAMH) / zc;
                col += lc * streakAt(p, sp.x, yg, yr - 0.02, r, blur) * 0.55 * energy * k;
            }
        }
    }
    return col;
}

// --------------------------------------------------------------- the glass

float gAlpha;     // coverage of the nearest bead or runner
vec2 gQ;          // position inside it, -1 to 1
float gRad;
vec2 gCen;
float gSd;        // signed distance to its edge
float gClear;     // wiped by a runner
float gMistA;     // fine condensation
float gPx;

float wig(float y, float h1) {
    return 0.004 * sin(y * 31.0 + h1 * 20.0) + 0.0025 * sin(y * 77.0 + h1 * 9.0);
}

void consider(vec2 centre, float rr, float seed, vec2 p) {
    vec2 q = p - centre;
    q.x *= 1.0 + 0.10 * clamp(q.y / rr, -1.0, 1.0);
    float wob = 1.0 + 0.07 * sin(5.5 * q.x / rr + seed * 13.0) * sin(4.0 * q.y / rr + seed * 7.0)
              + 0.04 * sin(3.0 * (q.x - q.y) / rr + seed * 5.0);
    float d = length(q) - rr * wob;
    float a = 1.0 - smoothstep(-gPx, gPx, d);
    if (d < gSd) { gSd = d; }
    if (a > gAlpha) { gAlpha = a; gQ = q / rr; gRad = rr; gCen = centre; }
}

// Standing beads on a grid of cells; each lives inside its own cell.
void beads(vec2 p, float cell, float rmin, float rmax, float chance, float seed, float cyc, float tapT, float rainAmt) {
    vec2 bc = floor(p / cell);
    vec3 hb = vec3(_hash12(bc + seed), _hash12(bc + seed + 1.0), _hash12(bc + seed + 2.0));
    float rr = min((rmin + (rmax - rmin) * hb.x * hb.x) * dropSize, 0.46 * cell);
    vec2 cen = (bc + 0.5 + (hb.yz - 0.5) * (1.0 - 2.0 * rr / cell - 0.04)) * cell;
    float a = mod(tapT * (0.35 + 0.65 * hb.z) - hb.z * cyc, cyc);
    float life = cyc * 0.8;
    if (a < life && _hash12(bc + seed + 3.0) < chance * rainAmt) {
        float r = rr * (0.3 + 0.7 * smoothstep(0.0, 0.6, a)) * (1.0 + 0.25 * exp(-a * 5.0) * sin(a * 10.0 + 1.0));
        r *= 1.0 - smoothstep(life - 4.0, life, a);
        consider(cen, r, hb.x, p);
    }
}

// A column of runners: a drop that gathers, sets off, stops, goes, and
// leaves a wiped path with a few broken beads in it.
void runner(vec2 p, float cw, float rmin, float rmax, float seed, float rainT, float rainAmt) {
    float ci = floor(p.x / cw);
    float h3 = _hash12(vec2(ci, 3.77 + seed));
    if (h3 > 0.12 + 0.62 * rainAmt) { return; }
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
    if (abs(t) < rr * 1.5) { consider(vec2(cx + wig(yh, h1), yh), rrr, h2, p); }
    float lc = 0.35 + 0.55 * h2;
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
        float cell = 0.052;
        float cyl = floor(p.y / cell);
        vec3 hq = vec3(_hash12(vec2(ci, cyl + 50.0 + seed)), _hash12(vec2(ci, cyl + 60.0 + seed)), _hash12(vec2(ci, cyl + 70.0 + seed)));
        float ys = (cyl + 0.2 + 0.6 * hq.x) * cell;
        float gone = ys - yh;
        float fade = step(0.0, gone) * (1.0 - smoothstep(0.35, 0.9, gone)) * (1.0 - smoothstep(0.9, 0.98, u)) * step(hq.y, 0.62);
        if (fade > 0.01) {
            float rs = (0.0032 + 0.0050 * hq.z) * fade * dropSize;
            consider(vec2(xc + (hq.z - 0.5) * wd * 1.1, ys), rs, hq.z, p);
        }
    }
}

void glassField(vec2 p, float rainT, float tapT, float rainAmt) {
    gAlpha = 0.0;
    gQ = vec2(0.0);
    gRad = 0.01;
    gCen = p;
    gSd = 1.0;
    gClear = 0.0;
    gMistA = 0.0;
    runner(p, 0.087, 0.014, 0.034, 0.0, rainT, rainAmt);
    runner(p, 0.150, 0.030, 0.056, 7.3, rainT * 0.83 + 40.0, rainAmt * 0.8);
    beads(p, 0.115, 0.012, 0.030, 0.55, 41.0, 52.0, tapT, mix(0.25, 1.0, rainAmt));
    if (quality > 0.5) { beads(p, 0.047, 0.004, 0.011, 0.70, 71.0, 37.0, tapT, mix(0.3, 1.0, rainAmt)); }
    // Condensation: a fine dew of tiny beads, wiped clear along the runners.
    // Two layers on differently turned grids, so it never shows a lattice.
    if (quality > 0.5) {
        float dens = 0.50 + 0.45 * rainAmt;
        for (int k = 0; k < 2; k++) {
            float cs = k == 0 ? 0.0115 : 0.0149;
            float an = k == 0 ? 0.5 : -0.9;
            mat2 m = mat2(cos(an), -sin(an), sin(an), cos(an));
            vec2 pm = m * p / cs;
            vec2 mc = floor(pm);
            vec3 hm = vec3(_hash12(mc + 51.0 + 9.0 * float(k)), _hash12(mc + 52.0 + 9.0 * float(k)), _hash12(mc + 53.0 + 9.0 * float(k)));
            float rm = (0.0009 + 0.0026 * hm.z * hm.z * hm.z) / cs;
            vec2 cm = mc + 0.5 + (hm.xy - 0.5) * (1.0 - 2.0 * rm);
            if (hm.z < dens) {
                float a = 1.0 - smoothstep(-gPx / cs, gPx / cs, length(pm - cm) - rm);
                gMistA = max(gMistA, a * (1.0 - gClear));
            }
        }
    }
}

// ---------------------------------------------------------------- the picture

vec3 tone(vec3 x) {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0);
}

float hangOf(float age) {
    return smoothstep(0.2, 1.0, age) * (1.0 - smoothstep(6.0, 12.0, age));
}

vec4 cityPass() {
    // On a slow GPU the drops see the bokeh too, and the sharp street is skipped.
    if (quality < 0.5) { return vec4(texture(bokehBuf, _uv).rgb, 1.0); }
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    float bloom = hangOf(c0.z);
    palettes();
    float barT = syn_BeatTime * 0.25;
    float mid = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    vec3 c = city(_uvc, 0.10, barT, bloom + 0.12 * mid);
    return vec4(c, 1.0);
}

vec4 bokehPass() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    float bloom = hangOf(c0.z);
    palettes();
    float barT = syn_BeatTime * 0.25;
    float mid = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    vec3 c = city(_uvc, mix(0.40, 1.0, fog), barT, bloom + 0.12 * mid);
    return vec4(c, 1.0);
}

vec4 panel() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    float rainT = c0.y;
    float age = c0.z;
    float bloom = hangOf(age);
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    float asp = RENDERSIZE.x / RENDERSIZE.y;

    vec2 p0 = _uvc;
    gPx = 0.75 / RENDERSIZE.y;
    vec2 shift = vec2(c1.y * 0.012, c1.y * 0.004) * shiver;
    vec2 p = p0 - shift;
    vec2 uvb = _uv - shift / vec2(asp, 1.0) * 0.3;

    glassField(p, rainT, c1.x, rain);

    // The fogged glass: the bokeh behind it, a veil of the same softened
    // further, and wiped paths where the veil is gone.
    vec3 bokehC = texture(bokehBuf, uvb).rgb;
    vec3 veil = bokehC;
    // Three taps each on a slow GPU, six otherwise.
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
    float patchy = quality > 0.5 ? 0.55 + 0.45 * smoothstep(0.25, 0.75, vnoiseS(p0 * 2.3 + 4.0)) : 0.8;
    float fogAmt = fog * patchy * (1.0 - gClear) * (1.0 - 0.8 * bloom);
    vec3 bg = mix(bokehC, veil * 0.85, fogAmt * 0.8) + veil * 0.22 * fogAmt + glare * 0.28 * fogAmt + vec3(0.50, 0.62, 0.85) * 0.034 * fogAmt;
    bg = mix(bg, bokehC * 1.25, gClear * 0.9);

        vec3 col = bg;

    // Fine condensation: each speck a pinprick lens of the light behind it.
    if (gMistA > 0.003) {
        vec3 spk = bokehC * 1.9 + veil * 0.35 + vec3(0.75, 0.85, 1.0) * (0.022 + 0.030 * bloom);
        col = mix(col, spk, gMistA * 0.8);
    }

    float drop = gAlpha;
    if (drop > 0.004) {
        float rho = length(gQ);
        float big = smoothstep(0.004, 0.012, gRad);
        // The drop is a lens: an upside-down picture of the street behind it.
        float region = max(gRad * 8.5, 0.05);
        vec2 c = mix(gCen, vec2(0.0, 0.0), 0.3);
        vec2 uvq = c - gQ * region * (1.0 + 0.30 * rho * rho);
        vec2 uq = vec2(uvq.x / asp + 0.5, uvq.y + 0.5);
        float dl = region * 0.16 / 1.0;
        vec3 shp = texture(cityBuf, uq + vec2(dl / asp, dl)).rgb + texture(cityBuf, uq + vec2(-dl / asp, dl)).rgb
                 + texture(cityBuf, uq + vec2(dl / asp, -dl)).rgb + texture(cityBuf, uq + vec2(-dl / asp, -dl)).rgb;
        shp *= 0.25;
        vec3 sft = texture(bokehBuf, uq).rgb;
        float sharpW = mix(0.22, 0.65, bloom);
        vec3 img = mix(sft, shp, sharpW) * (2.7 + 2.0 * bloom) + gC * 0.012 + 0.01;
        img = mix(vec3(dot(img, vec3(0.3, 0.55, 0.15))), img, 1.35);
        vec2 nq = gQ / max(rho, 0.001);
        float side = dot(nq, normalize(vec2(-0.5, 0.85)));
        float rim = smoothstep(0.60, 1.0, rho);
        img *= 1.0 - rim * mix(0.82, 0.30, 0.5 + 0.5 * side) * (1.0 - 0.4 * bloom);
        // a thin bright edge facing the light, and the focus of light low inside
        float ring = smoothstep(0.82, 0.95, rho) * (1.0 - smoothstep(0.96, 1.0, rho));
        vec3 lum = vec3(0.4) + 0.6 * (veil + bokehC);
        img += (vec3(0.85, 0.92, 1.0) * 0.35 + lum * 0.9) * ring * smoothstep(0.0, 0.8, side) * (0.5 + 0.5 * big);
        img += lum * 1.1 * exp(-pow((rho - 0.76) / 0.12, 2.0)) * smoothstep(0.1, 0.9, -side) * big;
        vec2 sp = gQ - vec2(-0.34, 0.42);
        img += vec3(1.0, 0.96, 0.9) * exp(-dot(sp, sp) / (0.012 * big + 0.004)) * (0.9 + 1.4 * high + 3.0 * bloom) * big;
        float star = exp(-abs(sp.x * sp.y) * 90.0) * exp(-dot(sp, sp) * 0.35);
        img += vec3(1.0, 0.97, 0.92) * star * (0.25 * high + 7.0 * bloom) * big;
        vec2 sp2 = gQ - vec2(0.36, -0.46);
        img += vec3(0.6, 0.7, 0.9) * 0.22 * exp(-dot(sp2, sp2) / 0.03) * big;
        // beads too small to be a picture are bright specks
        img = mix(vec3(0.0), img, 1.0) + (1.0 - big) * (bokehC * 2.0 + vec3(0.04, 0.05, 0.07));
        col = mix(col, img, drop * mix(0.55, 1.0, big));
    }
    // A dark halo just outside a bead, where the water bends the street away.
    float halo = exp(-pow(max(gSd, 0.0) / 0.0045, 2.0)) * (1.0 - drop) * smoothstep(0.004, 0.012, gRad);
    col *= 1.0 - 0.45 * halo;

    col *= brightness * (1.0 + 0.10 * bloom);
    col = tone(col * 0.95);
    col = pow(col, vec3(1.07));
    col = mix(col, col * vec3(0.86, 1.0, 1.1), 0.30 + 0.4 * bloom);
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
