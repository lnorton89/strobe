// Midnight Rain: a wet window at night, a city out of focus behind it.
//
// SUBJECT. The city is analytic and drawn twice at two focus settings from
// one function: soft bokeh (building windows on a lattice, street lamps,
// huge near discs, cars passing on the bar) into a half-resolution buffer,
// and again, almost sharp, only where the glass is clear, through the drops.
// The glass is fogged; water on it is drawn per column and per cell, with no
// textures: runners that gather as a bead at the top, set off, stop and go,
// leave a thin clear trail and little beads behind them, and taps of single
// beads that pop on and slowly dry. Every drop is a lens: it shows the city
// upside down, magnified, and much sharper than the fog around it, with a
// dark rim and a pin of light.
//
// MUSIC. Hats tap new beads onto the glass (a tap clock that runs faster on
// each hat), kicks nudge a damped spring that shivers the pane (the drops
// move with the glass, the city does not), and a car crosses the street on
// every bar of syn_BeatTime. The mids breathe the bokeh a little.
//
// THE DROP. `suspend` stops the rain dead in mid-run: the rate of the rain
// clock falls to zero in a fifth of a second, the pane keeps shivering,
// everything hangs, and then the rate goes negative so every drop climbs
// back up its own trail before the rain settles back to normal. Lights bloom
// while it hangs.
//
// Three passes: a small float clock, the half-resolution city, the window.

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
    float bangCounter = suspend; // DEVHOOK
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

// ------------------------------------------------------------------- city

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

// The city at a focus: blur 0 is nearly sharp, 1 is a bokeh of big discs.
vec3 city(vec2 p, float blur, float barT, float bloom) {
    float bk = bokeh * (1.0 + 0.35 * bloom);
    float soft = mix(0.0015, 0.010, blur);
    float energy = mix(1.0, 0.42, blur) * (1.0 + 0.9 * bloom);
    // Night sky with a haze of the lights along the skyline.
    vec3 col = vec3(0.004, 0.008, 0.017) + gC * 0.030 * (1.0 - smoothstep(-0.55, 0.45, p.y)) + gA * 0.012 * (1.0 - smoothstep(-0.1, 0.5, p.y))
             + (gA * 0.5 + gB * 0.2) * 0.028 * exp(-pow((p.y + 0.12) * 3.2, 2.0));

    // Windows: a lattice shared by all buildings; each building has a roof height.
    vec2 sp = vec2(0.052, 0.072);
    vec2 gi = floor(p / sp);
    for (int dy = -1; dy <= 1; dy++) {
        for (int dx = -1; dx <= 1; dx++) {
            vec2 cell = gi + vec2(float(dx), float(dy));
            vec2 cc = (cell + 0.5) * sp;
            float bi = floor(cc.x / 0.19);
            float hb = _hash12(vec2(bi, 7.3));
            float top = -0.12 + 0.55 * hb;
            float hw = _hash12(cell);
            float lit = step(cc.y, top) * step(-0.27, cc.y) * step(hw, 0.12 + 0.30 * hb);
            if (lit > 0.5) {
                vec2 q = p - cc;
                float rect = max(abs(q.x) - 0.014, abs(q.y) - 0.021);
                float sd = mix(rect, length(q) - 0.027 * bk, blur);
                float a = 1.0 - smoothstep(-soft, soft, sd);
                float rim = 1.0 + 0.5 * blur * smoothstep(-0.02 * bk, 0.0, sd);
                vec3 wc = _hash12(cell + 9.1) < 0.7 ? mix(gD, gA, _hash12(cell + 3.3)) : pickLight(_hash12(cell + 5.7));
                col += wc * a * rim * energy * (0.28 + 0.6 * _hash12(cell + 1.9));
            }
        }
    }

    // Street lamps and signs: random discs along the street.
    vec2 g2 = floor(p / 0.17);
    for (int dy = -1; dy <= 1; dy++) {
        for (int dx = -1; dx <= 1; dx++) {
            vec2 cell = g2 + vec2(float(dx), float(dy));
            vec3 h = vec3(_hash12(cell + 21.0), _hash12(cell + 22.0), _hash12(cell + 23.0));
            vec2 cc = (cell + 0.15 + 0.7 * h.xy) * 0.17;
            if (h.z < 0.55 && cc.y < 0.10 && cc.y > -0.46) {
                float r = mix(0.004, 0.06, blur) * bk * (0.35 + 1.3 * h.x * h.x);
                float sd = length(p - cc) - r;
                float a = 1.0 - smoothstep(-soft, soft, sd);
                float rim = 1.0 + 0.5 * blur * smoothstep(-0.02, 0.0, sd);
                col += pickLight(_hash12(cell + 24.0)) * a * rim * energy * (0.7 + 1.4 * h.x * h.x);
            }
        }
    }

    // Big near discs, only really visible out of focus.
    if (quality > 0.5) {
        vec2 g3 = floor(p / 0.42);
        for (int dy = -1; dy <= 1; dy++) {
            for (int dx = -1; dx <= 1; dx++) {
                vec2 cell = g3 + vec2(float(dx), float(dy));
                vec3 h = vec3(_hash12(cell + 31.0), _hash12(cell + 32.0), _hash12(cell + 33.0));
                vec2 cc = (cell + 0.2 + 0.6 * h.xy) * 0.42;
                if (h.z < 0.6 && cc.y < -0.08) {
                    float r = mix(0.01, 0.13, blur) * bk * (0.7 + 0.6 * h.x);
                    float sd = length(p - cc) - r;
                    float a = 1.0 - smoothstep(-soft * 2.0, soft * 2.0, sd);
                    col += pickLight(_hash12(cell + 34.0)) * a * 0.38 * blur;
                }
            }
        }
    }

    // Cars cross on the bar: one lane of headlights, one of tail lights.
    for (int k = 0; k < 2; k++) {
        float fk = float(k);
        float dir = k == 0 ? 1.0 : -1.0;
        float c = fract(barT * 0.5 + 0.31 * fk);
        float x = dir * (c * 3.0 - 1.5);
        float y = -0.34 - 0.07 * fk;
        vec3 lc = k == 0 ? vec3(1.0, 0.90, 0.72) * 1.7 : gB * 1.5;
        float r = mix(0.006, 0.042, blur) * bk;
        for (int e = 0; e < 2; e++) {
            vec2 cc = vec2(x + (float(e) - 0.5) * 0.075, y);
            float sd = length(p - cc) - r;
            float a = 1.0 - smoothstep(-soft, soft, sd);
            col += lc * a * energy * traffic;
        }
        // A streak of light along the road behind the car, fading with distance.
        float behind = (p.x - x) * -dir;
        float streak = exp(-abs(p.y - y) * mix(90.0, 18.0, blur)) * smoothstep(0.0, 0.05, behind) * exp(-max(behind, 0.0) * 4.5);
        col += lc * 0.10 * streak * traffic * (0.5 + 0.5 * blur);
    }
    return col;
}

// --------------------------------------------------------------- the glass

float gAlpha;
vec2 gQ;
float gRad;
vec2 gCen;
float gClear;
float gEdge;
float gPx;

float wig(float y, float h1) {
    return 0.005 * sin(y * 38.0 + h1 * 20.0);
}

void consider(vec2 centre, float rr, vec2 p) {
    vec2 q = p - centre;
    q.x *= 1.0 + 0.45 * clamp(q.y / rr, 0.0, 1.0);
    float d = length(q) - rr;
    float a = 1.0 - smoothstep(-gPx, gPx, d);
    if (a > gAlpha) { gAlpha = a; gQ = q / rr; gRad = rr; gCen = centre; }
}

void glassField(vec2 p, float rainT, float tapT) {
    gAlpha = 0.0;
    gQ = vec2(0.0);
    gRad = 0.01;
    gCen = p;
    gClear = 0.0;
    gEdge = 0.0;

    // Runners, one column wide each.
    float cw = 0.072;
    float ci = floor(p.x / cw);
    float cx = (ci + 0.5) * cw;
    float h1 = _hash12(vec2(ci, 1.31));
    float h2 = _hash12(vec2(ci, 2.17));
    float h3 = _hash12(vec2(ci, 3.77));
    float runs = step(h3, 0.10 + 0.55 * rain);
    float period = mix(10.0, 26.0, h2);
    float u = fract(rainT / period + h1);
    float u2 = u + 0.028 * sin(TAU * 4.0 * u + h1 * TAU);
    float yh = 0.64 - 1.28 * u2;
    float rr = (0.024 + 0.018 * h2) * dropSize * (1.0 - 0.2 * u);
    float rrr = rr * mix(0.4, 1.0, smoothstep(0.0, 0.12, u));
    float xj = (h3 - 0.5) * 0.010;
    vec2 head = vec2(cx + xj + wig(yh, h1), yh);
    if (runs > 0.5) { consider(head, rrr, p); }
    float t = p.y - yh;
    float lc = 0.30 + 0.40 * h2;
    float dx = abs(p.x - (cx + xj + wig(p.y, h1)));
    float wT = rr * 0.30 * (1.0 - 0.5 * clamp(t / lc, 0.0, 1.0));
    float tm = runs * step(0.0, t) * (1.0 - smoothstep(0.0, lc, t))
             * smoothstep(0.0, 0.06, u) * (1.0 - smoothstep(0.9, 0.99, u));
    float core = tm * (1.0 - smoothstep(wT - gPx, wT + gPx, dx));
    gClear = tm * (1.0 - smoothstep(wT * 1.6, wT * 5.0, dx));
    gClear = max(gClear, core);
    gEdge = tm * exp(-pow((dx - wT) / (2.0 * gPx), 2.0));
    if (quality > 0.5 && runs > 0.5) {
        for (int k = 0; k < 2; k++) {
            float hk = _hash12(vec2(ci, 10.0 + float(k)));
            float ys = 0.5 - 1.0 * hk;
            float gone = ys - yh;
            float fade = step(0.0, gone) * (1.0 - smoothstep(0.5, 0.9, gone)) * (1.0 - smoothstep(0.85, 0.97, u));
            if (fade > 0.01) {
                float rs = (0.0055 + 0.0045 * _hash12(vec2(ci, 20.0 + float(k)))) * fade * dropSize;
                consider(vec2(cx + xj + wig(ys, h1), ys), rs, p);
            }
        }
    }

    // Beads that a tap put on the glass, dry, and are gone.
    vec2 bc = floor(p / 0.115);
    vec3 hb = vec3(_hash12(bc + 41.0), _hash12(bc + 42.0), _hash12(bc + 43.0));
    vec2 cen = (bc + 0.25 + 0.5 * hb.xy) * 0.115;
    float cyc = 48.0;
    float a = mod(tapT - hb.z * cyc, cyc);
    float life = cyc * 0.72;
    if (a < life && _hash12(bc + 44.0) < rain * 0.8 + 0.05) {
        float rmax = (0.008 + 0.014 * _hash12(bc + 45.0)) * dropSize;
        float r = rmax * (0.25 + 0.75 * smoothstep(0.0, 0.5, a)) * (1.0 + 0.3 * exp(-a * 5.0) * sin(a * 10.0 + 1.0));
        r *= 1.0 - smoothstep(life - 3.0, life, a);
        consider(cen, r, p);
    }
    // A fine mist of tiny beads.
    if (quality > 0.5) {
        vec2 mc = floor(p / 0.032);
        vec3 hm = vec3(_hash12(mc + 51.0), _hash12(mc + 52.0), _hash12(mc + 53.0));
        if (hm.z < 0.22 * rain + 0.03) {
            consider((mc + 0.2 + 0.6 * hm.xy) * 0.032, 0.0020 + 0.0040 * hm.z, p);
        }
    }
}

// ---------------------------------------------------------------- the picture

vec3 tone(vec3 x) {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0);
}

vec4 cityPass() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    float age = c0.z;
    float bloom = smoothstep(0.2, 1.0, age) * (1.0 - smoothstep(6.0, 12.0, age));
    palettes();
    float barT = syn_BeatTime * 0.25;
    float mid = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    vec3 c = city(_uvc, 0.62 + 0.38 * fog, barT, bloom + 0.15 * mid);
    return vec4(c, 1.0);
}

vec4 panel() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    float rainT = c0.y;
    float age = c0.z;
    float bloom = smoothstep(0.2, 1.0, age) * (1.0 - smoothstep(6.0, 12.0, age));
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    palettes();
    float barT = syn_BeatTime * 0.25;

    vec2 p0 = _uvc;
    gPx = 0.75 / RENDERSIZE.y;
    vec2 shift = vec2(c1.y * 0.012, c1.y * 0.004) * shiver;
    vec2 p = p0 - shift;
    float asp = RENDERSIZE.x / RENDERSIZE.y;
    vec3 bg = texture(cityBuf, _uv - shift / vec2(asp, 1.0) * 0.3).rgb;

    glassField(p, rainT, c1.x);

    float drop = gAlpha;
    float clear = gClear * (1.0 - drop);
    vec3 col = bg;
    if (drop > 0.004 || clear > 0.004) {
        palettes();
        vec2 uvq = p0;
        float blur = 0.42;
        float rho = length(gQ);
        if (drop > 0.004) {
            uvq = gCen + vec2(0.0, -0.05) - gQ * gRad * 11.0 * (1.0 + 0.25 * rho * rho);
            blur = 0.18;
        }
        vec3 ct = city(uvq, blur, barT, bloom);
        if (drop > 0.004) {
            vec3 img = ct * 2.2 + gC * 0.05 + texture(cityBuf, uvq / vec2(asp, 1.0) + 0.5).rgb * 1.7 + 0.05;
            float edge = smoothstep(0.55, 1.0, rho);
            img *= 1.0 - 0.6 * edge;
            img += mix(bg, ct, 0.5) * 0.5 * pow(edge, 5.0);
            float sp = exp(-dot(gQ - vec2(-0.38, 0.42), gQ - vec2(-0.38, 0.42)) / 0.018);
            img += vec3(1.0, 0.95, 0.88) * sp * (1.1 + 1.2 * high) * smoothstep(0.004, 0.011, gRad);
            img += vec3(0.55, 0.65, 0.8) * 0.18 * exp(-dot(gQ - vec2(0.3, -0.62), gQ - vec2(0.3, -0.62)) / 0.03);
            col = mix(col, img, drop * mix(0.45, 1.0, smoothstep(0.003, 0.008, gRad)));
        }
        col = mix(col, ct * 0.85, clear * 0.8) + vec3(0.55, 0.7, 0.9) * 0.025 * clear;
    }
    {
        col += vec3(0.6, 0.72, 0.95) * 0.16 * gEdge * (1.0 - drop);
    }
    col *= brightness * (1.0 + 0.3 * bloom);
    col = tone(col * 0.9);
    col = mix(col, col * vec3(0.86, 1.0, 1.1), 0.35 + 0.4 * bloom);
    // While it hangs and climbs, a pale sheen climbs the glass.
    col += vec3(0.25, 0.4, 0.55) * 0.10 * bloom * smoothstep(0.0, 1.0, 0.5 + 0.5 * sin(p0.y * 5.0 - age * 2.5)) * (0.4 + 0.6 * smoothstep(-0.5, 0.4, p0.y));
    float vig = 1.0 - 0.45 * dot(p0, p0);
    col *= vig;
    col += (_hash12(_xy + fract(TIME) * 71.0) - 0.5) * (1.5 / 255.0);
    return vec4(max(col, 0.0), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return clockPass(); }
    if (PASSINDEX == 1) { return cityPass(); }
    return panel();
}
