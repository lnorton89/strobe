// Leviathan: bioluminescent jellyfish in deep black water.
//
// SUBJECT. One huge hero jellyfish, lit from within, with smaller ones far
// behind it. The water is almost black; every bit of colour lives inside an
// animal.
//
// BELL. A translucent dome, an axisymmetric shell seen from the side and a
// little below. Its brightness is the chord length through the shell at each
// pixel, so the rim glows and the crown is thick and the thin skirt is faint,
// with no ray marching. Inside it: eight radial canals, four gonad rings, the
// stalk of the mouth. Below: frilled oral arms and 22 long tentacles.
//
// SWIMMING. A kick squeezes the bell fast (a spring that jumps toward the
// kick) and it relaxes slowly; each squeeze is a thrust that pushes the whole
// animal up against drag and a weak spring, so it bobs up and sinks. The
// clock pass also keeps a short history of the squeeze and position (48 texels
// a twentieth of a second apart), and each point of a tentacle reads that
// history at a delay proportional to its distance from the bell. The pinch
// runs down the strands and they follow the bell late.
//
// MUSIC. Kicks squeeze, mids send beads of light down the tentacles and
// brighten the organs, highs make the plankton sparkle. A drop (the bang, or
// a big jump in bass) flares the hero, sends a ring of light out through the
// water and lights the swarm behind it in a wave.

const float TAU = 6.2831853;
const int HIST = 48;
const float HIST_DT = 0.04;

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

// Texel 0: x scene time, y flow time, z squeeze, w unused.
// Texel 1: x position x, y position y, z velocity y, w drop age.
// Texel 2: x light clock (mids push it), y slow level.
// Texels 3..50: history of (squeeze, x, y), newest first.
vec4 clockPass() {
    int ix = int(_xy.x);
    vec4 p0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 p1 = texelFetch(clock, ivec2(1, 0), 0);
    vec4 p2 = texelFetch(clock, ivec2(2, 0), 0);
    bool fresh = p0.x <= 0.0;
    if (fresh) {
        p0 = vec4(TIME, TIME * speed, 0.0, 0.0);
        p1 = vec4(0.0, 0.0, 0.0, 1000.0);
        p2 = vec4(0.0, clamp(syn_Level, 0.0, 1.0), 0.0, 0.0);
    }
    float dt = stepDt(p0.x);
    float kick = kickLevel();
    float mid = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;

    float flowT = p0.y + dt * speed;
    // A lone idle pulse keeps it swimming in a quiet passage.
    float idle = pow(0.5 + 0.5 * sin(flowT * 1.35 - 1.2), 6.0) * 0.6;
    float tgt = max(kick, idle);
    float sq = p0.z;
    float sqN = tgt > sq ? sq + (tgt - sq) * (1.0 - exp(-dt * 26.0)) : sq * exp(-dt * 1.4);
    float vel = p1.z + max(sqN - sq, 0.0) * 0.42;
    vel *= exp(-dt * 2.2);
    vel -= p1.y * 5.0 * dt;
    float py = clamp(p1.y + vel * dt, -0.2, 0.2) + 0.0;
    float px = 0.22 * sin(flowT * 0.083) + 0.08 * sin(flowT * 0.21 + 1.3);
    float age = p1.w + dt;
    float lvl = clamp(syn_Level, 0.0, 1.0);
    float slow = mix(p2.y, lvl, 1.0 - exp(-dt / 7.0));
    bool bangNow = bangPulse(bang) > 0.5;
    bool autoNow = kick > 0.8 && bass > slow * 1.7 + 0.2 && age > 14.0;
    if ((bangNow && age > 1.0) || autoNow) { age = 0.0; }
    float lightT = p2.x + dt * (0.25 + 2.4 * mid + 1.5 * kick + 2.0 * exp(-age / 2.0));
    vec4 cur = vec4(sqN, px, py, 0.0);

    if (ix == 0) { return vec4(TIME, flowT, sqN, 0.0); }
    if (ix == 1) { return vec4(px, py, vel, age); }
    if (ix == 2) { return vec4(lightT, slow, 0.0, 0.0); }
    // History, advected by the elapsed time with linear interpolation.
    int k = ix - 3;
    float m = float(k) - dt / HIST_DT;
    if (m < 0.0) {
        vec4 h0 = fresh ? cur : texelFetch(clock, ivec2(3, 0), 0);
        return mix(cur, h0, clamp(1.0 + m, 0.0, 1.0));
    }
    int i0 = int(floor(m));
    float fr = m - float(i0);
    vec4 a = texelFetch(clock, ivec2(3 + i0, 0), 0);
    vec4 b = texelFetch(clock, ivec2(3 + min(i0 + 1, HIST - 1), 0), 0);
    if (fresh) { return cur; }
    return mix(a, b, fr);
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

// ------------------------------------------------------------ colour

vec3 gA;   // body colour
vec3 gB;   // organ colour
vec3 gHot; // flare colour

void setPalette() {
    int pal = int(floor(palette + 0.5));
    if (pal == 0) {          // abyss
        gA = vec3(0.05, 0.55, 1.0); gB = vec3(1.0, 0.12, 0.5);
    } else if (pal == 1) {   // ghost
        gA = vec3(0.45, 0.4, 1.0); gB = vec3(1.0, 0.65, 0.2);
    } else if (pal == 2) {   // ember
        gA = vec3(1.0, 0.32, 0.06); gB = vec3(0.1, 0.8, 1.0);
    } else if (pal == 3) {   // toxic
        gA = vec3(0.1, 1.0, 0.35); gB = vec3(0.7, 0.2, 1.0);
    } else {                 // rose
        gA = vec3(1.0, 0.2, 0.45); gB = vec3(0.1, 0.95, 0.8);
    }
    gHot = mix(gA, vec3(1.0), 0.65);
}

// ------------------------------------------------------------ history

vec4 histAt(float age) {
    float k = clamp(age / HIST_DT, 0.0, float(HIST) - 1.001);
    int i = int(floor(k));
    vec4 a = texelFetch(clock, ivec2(3 + i, 0), 0);
    vec4 b = texelFetch(clock, ivec2(4 + i, 0), 0);
    return mix(a, b, k - float(i));
}

// ------------------------------------------------------------ small jellies

// A far jellyfish: a shell with a rim and a few strands. q is relative to
// the bell's margin centre, in frame heights; r is the bell's radius.
vec3 smallJelly(vec2 q, float r, float sq, float seed, float px, float lit, float T, vec3 cA) {
    float R = r * (1.0 - 0.22 * sq);
    float Hb = r * 0.85 * (1.0 + 0.15 * sq);
    float yn = q.y / Hb;
    vec3 c = vec3(0.0);
    float aa = px * 1.2;
    if (q.y > -0.1 * R && q.y < Hb && abs(q.x) < R) {
        float w = R * pow(max(1.0 - yn * yn, 0.0), 0.55);
        float wi = max(w - (0.12 * R + 0.2 * R * yn), 0.0);
        float x2 = q.x * q.x;
        float tt = sqrt(max(w * w - x2, 0.0)) - sqrt(max(wi * wi - x2, 0.0));
        float inside = 1.0 - smoothstep(-aa, aa, abs(q.x) - w);
        float e = (0.1 + 4.0 * tt * tt / (R * R)) * inside;
        c += mix(cA, mix(cA, vec3(1.0), 0.65), min(0.15 * lit, 0.4)) * e * (0.22 + 1.5 * lit);
    }
    // strands
    float s = clamp(-q.y / (r * 2.6), 0.0, 1.0);
    if (q.y < 0.0 && q.y > -r * 2.6) {
        float fade = (1.0 - s) * (1.0 - s);
        for (int i = 0; i < 3; i++) {
            float fi = float(i) - 1.0;
            float sw = 0.14 * r * sin(s * 7.0 - T * 1.1 + seed * 6.0 + fi * 2.1);
            float xs = fi * 0.45 * R * (1.0 - 0.15 * sq) + sw * s * 3.0;
            float d = abs(q.x - xs);
            float wd = max(px * 0.8, 0.004 * r);
            c += cA * (exp(-d * d / (wd * wd * 2.0)) * 0.7) * fade * (0.15 + 1.4 * lit);
        }
    }
    return c;
}

// ------------------------------------------------------------ the hero

// Returns additive light for the hero at q, relative to the bell margin
// centre. sq is the squeeze 0..1.
vec3 hero(vec2 q, float sq, float T, float lightT, float mid, float flare, float px, int qual, float bassE) {
    float R0 = 0.40 * hero_size;
    float R = R0 * (1.0 - 0.34 * sq) * (1.0 + 0.08 * (1.0 - sq));
    float Hb = R0 * 0.95 * (1.0 + 0.38 * sq) * (1.0 - 0.1 * (1.0 - sq));
    float x = q.x;
    float y = q.y;
    float sc = R0 / 0.26;
    vec3 col = vec3(0.0);
    float boost = (0.7 + 0.45 * bassE) * (1.0 + 3.2 * flare);
    float ay = max(y, 0.0);
    float yn = ay / Hb;
    float ell = 0.16 * R;

    // --- the bell ---
    float lowY = -ell * sqrt(max(1.0 - (x * x) / (R * R), 0.0));
    float inside = 0.0;
    float wi = 0.0;
    float w = 0.0;
    if (y > lowY - 0.01 && y < Hb + 0.01 && abs(x) < R * 1.02) {
        w = R * pow(max(1.0 - yn * yn, 0.0), 0.55);
        float slope = clamp(abs(R * 0.55 * pow(max(1.0 - yn * yn, 0.02), -0.45) * 2.0 * yn / Hb), 0.0, 6.0);
        float edge = (abs(x) - w) / sqrt(1.0 + slope * slope);
        inside = (1.0 - smoothstep(-px * 1.3, px * 1.3, edge)) * smoothstep(lowY - px, lowY + px, y) * (1.0 - smoothstep(Hb - px, Hb + px, y));
        float tk = (0.012 + 0.07 * pow(yn, 1.3)) * sc;
        wi = max(w - tk, 0.0);
        float x2 = x * x;
        float tt = sqrt(max(w * w - x2, 0.0)) - sqrt(max(wi * wi - x2, 0.0));
        float shell = tt / R;
        float u = clamp(x / max(w, 1e-3), -1.0, 1.0);
        // Mottled jelly, with fine meridian striations.
        float mott = 0.75 + 0.5 * vnoise(vec2(x * 14.0, y * 14.0 + T * 0.12)) + 0.25 * vnoise(vec2(x * 40.0, y * 40.0 - T * 0.2));
        float stri = 0.85 + 0.15 * sin(asin(u) * 46.0 + yn * 3.0);
        // The medium between the walls glows a little more toward the crown.
        float fill = (1.0 - u * u) * (0.30 + 0.5 * pow(max(1.0 - yn, 0.0), 1.5) * 0.6 + 0.25 * yn);
        float body = (0.04 + 6.0 * shell * shell + 1.2 * shell + 0.55 * fill) * mott * stri;
        body = mix(0.16 + 0.25 * (1.0 - u * u), body, smoothstep(-0.012 * sc, 0.012 * sc, y));
        col += mix(gA, gHot, 0.12 + 0.6 * flare) * body * inside * 0.5 * boost;

        // Radial canals running up the inside of the dome, softly.
        if (y > 0.0) {
            float can = 0.0;
            int nCan = qual > 0 ? 8 : 4;
            for (int k = 0; k < 8; k++) {
                if (k >= nCan) { break; }
                float th = (float(k) + 0.5) * TAU / float(nCan) + T * 0.04;
                float xk = wi * sin(th);
                float dk = abs(x - xk);
                float depth = cos(th);
                can += exp(-dk * dk / (px * px * 4.0)) * (0.35 + 0.65 * depth * depth);
            }
            col += mix(gA, vec3(1.0), 0.35) * can * inside * (1.0 - yn * 0.85) * (0.18 + 0.6 * mid) * boost;
        }

        // Gonads: a four-leaf clover of soft rings seen from a little below.
        float yg = 0.40 * Hb;
        float wg = R * pow(max(1.0 - 0.40 * 0.40, 0.0), 0.55) - 0.05 * sc;
        float gon = 0.0;
        for (int k = 0; k < 4; k++) {
            float th = (float(k) + 0.5) * TAU * 0.25 + 0.6 + T * 0.035;
            vec2 c = vec2(0.34 * wg * cos(th), yg + 0.20 * wg * sin(th));
            vec2 d = vec2((x - c.x) / (0.30 * wg), (y - c.y) / (0.20 * wg));
            float rr = length(d);
            float nz = 0.65 + 0.7 * vnoise(vec2(atan(d.y, d.x) * 2.2 + float(k) * 3.0, rr * 3.0 + T * 0.15));
            float ring = exp(-pow((rr - 0.78) / 0.30, 2.0)) * nz;
            float fl = exp(-rr * rr * 1.6) * 0.30;
            float dep = 0.5 + 0.5 * sin(th);
            gon += (ring + fl) * (0.35 + 0.65 * dep);
        }
        float pulse = 0.65 + 0.35 * sin(lightT * 1.6) + 0.9 * mid;
        col += gB * gon * inside * pulse * 0.7 * boost;

        // The stalk of the mouth, tapering, hanging from the crown.
        float sw = (0.07 + 0.05 * (1.0 - yn)) * R;
        float stalk = exp(-pow(x / sw, 2.0)) * smoothstep(0.0, 0.1 * Hb, y) * (1.0 - smoothstep(0.55 * Hb, 0.8 * Hb, y));
        col += mix(gB, gHot, 0.25) * stalk * inside * (0.22 + 0.4 * mid) * boost;
    }

    // The margin: a dim, irregular rim with soft lappets, not a hoop.
    {
        float ex = x / R;
        float ey = y / ell;
        float er = sqrt(ex * ex + ey * ey);
        float dd = abs(er - 1.0) * ell * 0.9;
        float ang = atan(ey, ex);
        float irr = 0.35 + 0.65 * vnoise(vec2(ang * 5.0 + 2.0, T * 0.1));
        float scal = 0.55 + 0.45 * sin(ang * 28.0 + T * 0.2);
        float rimIn = 1.0 - smoothstep(R * 0.955, R * 0.995, abs(x));
        float rim = exp(-dd * dd / (px * px * 6.0)) * irr * scal * rimIn;
        float halo = exp(-dd / 0.010) * 0.14 * irr * rimIn;
        col += mix(gA, vec3(1.0), 0.4) * (rim * 0.75 + halo) * (0.55 + 0.7 * sq) * boost;
    }

    // --- oral arms: four thick frilled curtains below the stalk ---
    if (y < 0.0 && y > -1.0 && abs(x) < 0.45) {
        float L = 0.70 * sc;
        float s = clamp(-y / L, 0.0, 1.0);
        vec4 hh = histAt(s * 0.7);
        float arm = 0.0;
        int nArm = qual > 0 ? 4 : 2;
        for (int k = 0; k < 4; k++) {
            if (k >= nArm) { break; }
            float fk = float(k) - 1.5;
            float wave = (0.05 * sin(s * 5.0 - T * 0.9 + fk * 1.7) + 0.025 * sin(s * 9.5 - T * 1.5 + fk * 0.9)) * sc * sway_amt;
            float cx = fk * 0.05 * sc * (1.0 + 1.1 * s) + wave * (0.2 + s) + 0.05 * (hh.x - sq) * fk * sc;
            float fr = 0.55 + 0.9 * vnoise(vec2(s * 26.0 + fk * 7.0, 1.7 + fk) + vec2(0.0, T * 0.35));
            float wdt = 0.0125 * sc * (1.0 - 0.5 * s) * fr;
            // Ruffled, lace-like edges: the edge wanders and the width pulses.
            float ruf = 0.006 * sc * sin(s * 47.0 + fk * 5.0 + T * 0.9) + 0.0035 * sc * sin(s * 113.0 + fk * 2.0 - T * 1.3) * sin(s * 9.0 + fk);
            float dx = abs(x - cx + ruf);
            wdt *= 0.8 + 0.4 * abs(sin(s * 23.0 + fk * 1.3));
            float cov = 1.0 - smoothstep(wdt * 0.5, wdt * 1.1 + px, dx);
            float core = exp(-pow(dx / (wdt * 0.55 + px), 2.0));
            float edgeL = exp(-pow((dx - wdt * 0.95) / (px * 2.0 + wdt * 0.12), 2.0)) * 0.7;
            arm += (0.5 * cov + 0.8 * core + edgeL) * (1.0 - s) * (0.8 + 0.5 * sin(s * 40.0 - lightT * 2.0 + fk));
        }
        col += mix(gB, gA, 0.2 + 0.5 * s) * arm * (0.40 + 0.65 * mid) * boost * smoothstep(0.0, 0.04 * sc, -y);
    }

    // --- tentacles ---
    if (y < -0.005 && abs(x) < R0 * 1.3 + 0.12) {
        float Lt = 1.25 * tent_len * sc / 1.5;
        float s = clamp(-y / Lt, 0.0, 1.0);
        vec4 hh = histAt(s * 1.3);
        float fade = pow(1.0 - s, 0.7) * smoothstep(0.0, 0.03, -y);
        const int N = 22;
        float Rm = R0 * (1.0 - 0.2 * hh.x);
        float ar = clamp(x / max(Rm, 0.05), -1.0, 1.0);
        float ctr = (ar * 0.5 + 0.5) * float(N) - 0.5;
        int i0 = int(floor(ctr + 0.5));
        float t = 0.0;
        for (int j = -2; j <= 2; j++) {
            if (qual == 0 && (j == -2 || j == 2)) { continue; }
            int i = i0 + j;
            if (i < 0 || i >= N) { continue; }
            float fi = float(i);
            float h1 = _hash12(vec2(fi, 3.7));
            float h2 = _hash12(vec2(fi, 9.1));
            float a = (fi + 0.5) / float(N) * 2.0 - 1.0;
            float major = step(0.78, h1);
            float sway = (0.012 + 0.06 * s) * sc * sin(s * (4.0 + 5.0 * h1) - T * (0.6 + 0.6 * h2) + h1 * TAU) * sway_amt
                       + 0.04 * (hh.x - sq) * a * s * sc;
            float xs = a * Rm * (1.0 + 0.45 * s * hh.x) + sway;
            float d = abs(x - xs);
            float wd = max(px * 0.85, (0.0014 + 0.0016 * major) * (1.0 - 0.55 * s));
            float core = exp(-d * d / (wd * wd * 1.4));
            float glow = exp(-d / 0.006) * 0.10;
            float ph = s * 7.0 * (0.8 + 0.4 * h1) - lightT * (0.55 + 0.3 * h2) + h2 * TAU;
            float bead = pow(max(sin(ph), 0.0), 8.0);
            float lum = 0.24 + 1.9 * bead * (0.3 + 1.2 * mid) + 0.7 * flare;
            float gain = (0.0016 / wd);
            t += (core * gain + glow) * lum * (0.55 + 0.7 * h2) * (1.0 + 0.8 * major);
        }
        col += mix(gA, gHot, 0.3 + 0.4 * flare) * t * fade * 0.85 * (1.0 + 1.5 * flare);
    }
    return col;
}

// ------------------------------------------------------------ panel

vec4 panel() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    float mid = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    float T = c0.y;
    float sq = c0.z;
    float age = c1.w;
    float flare = exp(-age / 3.2) * (1.0 - exp(-age * 6.0));
    int qual = int(floor(quality + 0.5));
    setPalette();
    float lightT = texelFetch(clock, ivec2(2, 0), 0).x;

    vec2 p = _uvc;
    float px = 1.0 / RENDERSIZE.y;
    // The camera sways a little.
    vec2 cam = vec2(0.04 * sin(T * 0.11), 0.02 * sin(T * 0.15 + 1.0)) * sway_amt;
    p += cam;
    vec2 hc = vec2(c1.x, -0.17 + c1.y + 0.06 * sin(T * 0.061 + 0.7));
    vec2 pHero = p;

    // The drop's pressure wave: an uneven front that leaves the hero and
    // bends the water behind it as it passes.
    vec2 wv = p - hc;
    float wl = length(wv) + 1e-4;
    float wang = atan(wv.y, wv.x);
    float rad = age * 1.05 * (1.0 + 0.1 * vnoise(vec2(wang * 2.5, 1.0 + age * 0.4)) + 0.05 * sin(wang * 7.0 + 2.0));
    float wenv = exp(-age / 2.6) * (1.0 - exp(-age * 6.0));
    float wd = (wl - rad);
    float front = exp(-wd * wd / 0.00035) * wenv;
    float bendK = exp(-wd * wd / 0.012) * wenv;
    p += (wv / wl) * (-0.05 * bendK * sin(wd * 55.0) + 0.02 * bendK);
    float reach = exp(-pow((wl - rad) / 0.16, 2.0)) * wenv;
    float dropIn = smoothstep(0.0, 1.0, age) * exp(-age / 10.0);

    // Water: almost black, a faint teal from above, light shafts, haze.
    float sky = smoothstep(-0.5, 0.6, p.y);
    vec3 col = vec3(0.0015, 0.004, 0.009) + vec3(0.002, 0.010, 0.016) * sky * sky;
    if (shafts > 0.0 && qual > 0) {
        vec2 sp = p * rot(0.35);
        float sh = 0.5 + 0.5 * sin(sp.x * 9.0 + 0.8 * sin(sp.x * 3.1 + T * 0.05) + T * 0.04);
        sh *= 0.5 + 0.5 * sin(sp.x * 21.0 - T * 0.03 + 2.0);
        sh = pow(sh, 2.0) * smoothstep(-0.55, 0.55, p.y) * (0.6 + 0.4 * vnoise(vec2(sp.x * 6.0, T * 0.05)));
        col += vec3(0.02, 0.07, 0.10) * sh * shafts * (0.8 + 0.5 * flare);
    }

    // The swarm: three depth layers far behind, and on a drop a fourth comes
    // in close, in several colours.
    vec3 hueV = vec3(0.6, 0.25, 1.0);
    vec3 hueM = vec3(1.0, 0.6, 0.15);
    vec3 hueG = vec3(0.2, 1.0, 0.45);
    if (swarm > 0.0) {
        int nL = qual > 0 ? 4 : 1;
        for (int L = 0; L < 4; L++) {
            if (L >= nL) { break; }
            if (L == 3 && dropIn < 0.02) { continue; }
            float fL = float(L);
            float sc = L == 3 ? 0.62 : mix(0.8, 0.36, fL * 0.5);
            vec2 cell = vec2(0.75, 0.9) * sc;
            float par = 0.5 - 0.17 * fL;
            vec2 pl = p;
            pl.x += T * 0.004 * (1.0 + fL) + cam.x * (par - 1.0);
            pl.y -= T * (0.012 + 0.006 * fL);
            if (L == 3) { pl.y -= (1.0 - dropIn) * 0.35; }
            vec2 id = floor(pl / cell);
            for (int dj = 0; dj < 2; dj++) {
                vec2 cid = id + vec2(0.0, float(dj));
                float h0 = _hash12(cid + fL * 17.0);
                float dens = L == 3 ? 0.45 * dropIn : 0.75 * swarm + 0.2;
                if (h0 > dens) { continue; }
                vec2 h = _hash22(cid + 3.3 + fL * 11.0);
                vec2 ctr = (cid + vec2(0.2 + 0.6 * h.x, 0.25 + 0.4 * h.y)) * cell;
                vec2 qq = pl - ctr;
                float r = (0.07 + 0.04 * h.y) * sc * (0.85 + 0.3 * h.x);
                if (abs(qq.x) > r * 1.5 || qq.y > r * 1.2 || qq.y < -r * 3.0) { continue; }
                float seed = _hash12(cid * 1.7 + fL);
                float own = pow(0.5 + 0.5 * sin(T * (0.8 + 0.4 * seed) + seed * TAU), 5.0);
                float sqj = max(own * 0.8, sq * 0.4);
                // The wave lights each one as it reaches it.
                float dj2 = length(ctr - pl + pHero - hc);
                float lit = exp(-pow((dj2 - rad) / 0.2, 2.0)) * wenv * 3.5;
                if (L == 3) { lit += 0.9 * dropIn; }
                float hc3 = _hash12(cid + 5.5);
                vec3 cA = hc3 < 0.4 ? gA : (hc3 < 0.62 ? hueV : (hc3 < 0.82 ? hueM : hueG));
                vec3 j = smallJelly(qq, r, sqj, seed, px, lit, T, cA);
                float haze = 1.0 - 0.28 * fL;
                if (L == 3) { haze = 1.0; }
                col += j * haze * 1.55 * 0.55;
            }
        }
    }

    // The hero.
    vec2 q = pHero - hc;
    // It leans with its sideways drift.
    q = rot(0.16 * sin(T * 0.083 + 0.4) + 0.05 * sin(T * 0.19)) * q;
    // Wide soft glow of its light on the water around it.
    float rr = length(q * vec2(1.0, 0.8));
    col += mix(gA, gB, 0.15) * exp(-rr * 3.2) * (0.010 + 0.01 * mid + 0.09 * flare + 0.012 * sq) * glow * 3.0;
    if (abs(q.x) < 0.85 && q.y > -1.6 && q.y < 0.7) { col += hero(q, sq, T, lightT, mid, flare, px, qual, bass) * glow; }

    // The wave's front itself: thin, blue-green, uneven, with a faint wake.
    float unev = 0.45 + 0.55 * vnoise(vec2(wang * 6.0, age * 2.0));
    col += vec3(0.12, 0.8, 0.7) * front * unev * 0.55 * glow;
    col += vec3(0.05, 0.3, 0.35) * bendK * 0.07 * glow;

    // Plankton: specks that drift up, sparkling on the highs and on the wave.
    if (plankton > 0.0 && qual > 0) {
        for (int L = 0; L < 2; L++) {
            float fL = float(L);
            float gs = 26.0 + 22.0 * fL;
            vec2 pp = p * gs + vec2(T * 0.25 * (1.0 + fL), -T * (0.35 + 0.2 * fL)) + cam * gs * 0.3 * fL;
            vec2 id = floor(pp);
            vec2 f = fract(pp);
            vec3 h = _hash32(id + fL * 31.0);
            if (h.z > 0.4) { continue; }
            vec2 c = 0.2 + 0.6 * h.xy;
            float d = length(f - c) * (1.0 / gs);
            float tw = 0.25 + 3.0 * high * pow(0.5 + 0.5 * sin(T * (3.0 + 6.0 * h.x) + h.y * TAU), 3.0) + 3.5 * reach;
            float s = exp(-d * d / (px * px * 3.0)) * tw * (0.3 + 0.7 * h.z * 1.5);
            col += mix(gA, vec3(0.6, 1.0, 0.9), 0.5 + 0.4 * reach) * s * 0.75 * plankton * (1.0 - 0.4 * fL);
        }
    }

    col *= brightness;
    col = col / (1.0 + 0.28 * col);
    col = 1.0 - exp(-col * 1.7);
    float vig = 1.0 - 0.45 * dot(_uvc, _uvc);
    float dith = (_hash12(_xy + fract(TIME) * 13.0) - 0.5) / 255.0;
    return vec4(max(col * vig + dith, 0.0), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return clockPass(); }
    return panel();
}
