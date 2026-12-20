// Ink Bloom: Strobe, original work.
//
// READING. Coloured ink let into clear water, shot like a macro photograph:
// plumes that roll up into mushrooms and curl into filaments, soft shading
// from their thickness, a shallow depth of field and out-of-focus specks, on
// a luminous pale ground or a deep black one (four palettes, two of each).
//
// ARCHETYPE. A simulation in buffer passes. Vorticity is the state, not
// velocity: velocity is rebuilt from it each frame by summing its rings of
// vorticity (a Biot-Savart sum), which is divergence free by construction, so
// there is no pressure solve to drift or blow up. Vorticity and the ink
// densities are advected semi-Lagrangian (stable at any frame rate: every
// step is scaled by the real frame time) and both decay, so fresh water
// always wins in quiet passages. Ink is three densities, one per pigment;
// the picture takes them through absorption (pale) or emission (black).
//
// MOTION. Each kick lets a plume out of a new place: a vortex pair that
// drives a jet, with ink in its core. Bass stirs a large swirl and turbulence,
// highs flick fine pigment dust into the thick ink and brighten the specks.
// A slow ambient source keeps plumes coming in quiet music. A drop (the
// detonate bang, the timer, or the music jumping from quiet to loud) sets off
// five plumes at once and turns the palette over.
//
// Passes: clock (3 texels), vel, omega, dye, then the picture.

const float TAU = 6.2831853;
const float ASP = 1.7777778;
const vec2 DYE_TEXEL = vec2(1.0 / 1024.0, 1.0 / 576.0);

float bangPulse(float counter) {
    float f = counter - floor(counter + 0.05);
    return f > 0.0 ? 1.0 - smoothstep(0.0, 0.95, f) : 0.0;
}

float stepDt(float prevTime) {
    float d = TIME - prevTime;
    return (d > 0.0 && d < 0.1) ? d : 1.0 / 60.0;
}

// Texel 0: x scene time, y flow time, z turbulence phase, w frame time.
// Texel 1: x slow loudness, y epoch, z TIME of the last drop, w bang step.
// Texel 2: x last kick level, y kicks counted, z, w free.
// Texel 3: x frame time, y frame count, z the previous frame's time.
vec4 clockPass() {
    vec4 prev0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 prev1 = texelFetch(clock, ivec2(1, 0), 0);
    vec4 prev2 = texelFetch(clock, ivec2(2, 0), 0);
    vec4 prev3 = texelFetch(clock, ivec2(3, 0), 0);
    bool fresh = prev0.x <= 0.0;
    float dt = stepDt(prev0.x);
    float kickRaw = clamp(syn_BassHits, 0.0, 1.0);
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    float loud = clamp(syn_Level, 0.0, 2.0);
    float stepNow = floor(detonate + 0.05);
    int x = int(_xy.x);
    if (x == 0) {
        if (fresh) { return vec4(TIME, TIME * speed, 0.0, dt); }
        return vec4(TIME, prev0.y + dt * speed, mod(prev0.z + dt * speed * (0.25 + 1.5 * bass), 1000.0 * TAU), dt);
    }
    if (x == 1) {
        if (fresh) { return vec4(loud, 0.0, TIME - 20.0, stepNow); }
        float since = TIME - prev1.z;
        float slow = prev1.x + (loud - prev1.x) * (1.0 - exp(-dt / 8.0));
        bool pressed = stepNow != prev1.w;
        bool jump = loud > slow * 1.7 + 0.25 && since > 14.0;
        bool timer = change_every > 0.5 && since > change_every;
        bool go = (pressed || jump || timer) && since > 1.6;
        return vec4(slow, prev1.y + (go ? 1.0 : 0.0), go ? TIME : prev1.z, stepNow);
    }
    if (x == 3) {
        if (fresh) { return vec4(dt, 0.0, dt, 0.0); }
        return vec4(dt, mod(prev3.y + 1.0, 1000000.0), prev3.x, 0.0);
    }
    if (fresh) { return vec4(kickRaw, 0.0, 0.0, 0.0); }
    float edge = (kickRaw > 0.2 && kickRaw > prev2.x + 0.06) ? 1.0 : 0.0;
    return vec4(kickRaw, mod(prev2.y + edge, 4096.0), 0.0, 0.0);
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

// ---------------------------------------------------------------- sources

float gDt;
float gT;
float gKicks;
float gDropAge;
bool gSim;
float gEpoch;

float gaussian(vec2 d, float s) {
    return exp(-dot(d, d) / (s * s));
}

// How strong source s is right now, 0..1: cheap, so a pixel can skip the
// sources that are off before it works out where they are.
float sourceEnv(int s) {
    if (s == 0) { return smoothstep(0.12, 0.7, clamp(syn_BassHits, 0.0, 1.0)) * reactivity; }
    if (s == 1) {
        float ph = fract(gT / 3.2);
        return 0.55 * smoothstep(0.0, 0.04, ph) * (1.0 - smoothstep(0.08, 0.2, ph));
    }
    return smoothstep(0.0, 0.03, gDropAge) * (1.0 - smoothstep(0.12, 0.42, gDropAge));
}

// Source s: 0 the kick's plume, 1 the ambient plume, 2 to 6 the drop's five.
// Gives the plume's position (frame heights from the middle), jet direction,
// strength 0..1 and which pigment it carries.
void source(int s, out vec2 c, out vec2 dir, out float env, out float ink) {
    if (s == 0) {
        vec2 h = _hash22(vec2(gKicks, 3.3));
        float h3 = _hash12(vec2(gKicks, 9.1));
        c = vec2((h.x - 0.5) * 1.5, (h.y - 0.5) * 0.7);
        float a = atan(-c.y, -c.x) + (h3 - 0.5) * 2.2;
        dir = vec2(cos(a), sin(a));
        env = smoothstep(0.12, 0.7, clamp(syn_BassHits, 0.0, 1.0)) * reactivity;
        ink = mod(floor(h3 * 2.99 + gKicks * 0.37), 3.0);
        return;
    }
    if (s == 1) {
        float idx = floor(gT / 3.2);
        float ph = fract(gT / 3.2);
        vec2 h = _hash22(vec2(idx, 17.7));
        c = vec2((h.x - 0.5) * 1.4, (h.y - 0.5) * 0.66);
        float a = atan(-c.y, -c.x) + (h.x - h.y) * 2.0;
        dir = vec2(cos(a), sin(a));
        env = 0.55 * smoothstep(0.0, 0.04, ph) * (1.0 - smoothstep(0.08, 0.2, ph));
        ink = floor(h.y * 2.99);
        return;
    }
    float k = float(s - 2);
    float a = k * TAU / 5.0 + 0.3 + gEpoch * 0.7;
    c = vec2(0.40 * ASP * cos(a), 0.38 * sin(a));
    float b = atan(-c.y, -c.x) + 0.7;
    dir = vec2(cos(b), sin(b));
    env = smoothstep(0.0, 0.03, gDropAge) * (1.0 - smoothstep(0.12, 0.42, gDropAge));
    ink = mod(k, 3.0);
}

// ------------------------------------------------------------------ passes

vec4 velPass() {
    vec2 uv = _uv;
    vec2 sum = vec2(0.0);
    float rings = quality > 0.5 ? 5.0 : 3.0;
    for (int k = 0; k < 5; k++) {
        if (float(k) >= rings) { break; }
        float R = 0.011 * exp2(float(k)) * (quality > 0.5 ? 1.0 : 1.7);
        float off = 0.5 * float(k - 2 * (k / 2));
        for (int j = 0; j < 6; j++) {
            float a = (float(j) + off) * (TAU / 6.0);
            vec2 r = R * vec2(cos(a), sin(a));
            float w = texture(omega, uv + r * vec2(1.0 / ASP, 1.0)).r;
            sum += w * vec2(r.y, -r.x);
        }
    }
    float wgt = quality > 0.5 ? 0.125 : 0.125 * 1.7;
    return vec4(sum * wgt * flow, 0.0, 0.0);
}

vec4 omegaPass() {
    vec2 uv = _uv;
    vec2 p = (uv - 0.5) * vec2(ASP, 1.0);
    vec2 u = texture(vel, uv).xy;
    float w = texture(omega, uv - u * gDt * vec2(1.0 / ASP, 1.0)).r;
    w *= exp(-gDt * 0.42);
    // Stirring: bass drives a large slow swirl and turbulence; quiet music
    // still turns the water over gently.
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    float stir = swirl * (0.35 + 1.6 * bass);
    float tt = gT * 0.15;
    float noise = vnoise(p * 5.0 + vec2(tt, -tt * 0.7)) - 0.5 + 0.5 * (vnoise(p * 11.0 - vec2(tt * 1.3, 0.0)) - 0.5) + 0.45 * (vnoise(p * 23.0 + vec2(0.0, tt * 1.7)) - 0.5);
    float gyre = sin(p.x * 3.1 + gT * 0.31) * cos(p.y * 4.3 - gT * 0.23);
    w += gDt * stir * (5.0 * noise + 3.0 * gyre);
    // Plumes: a vortex pair that drives a jet along the source's direction.
    for (int s = 0; s < 7; s++) {
        if (sourceEnv(s) < 0.002) { continue; }
        vec2 c;
        vec2 dir;
        float env;
        float ink;
        source(s, c, dir, env, ink);
        if (env > 0.002) {
            vec2 n = vec2(-dir.y, dir.x);
            float sep = 0.05;
            float g = gaussian(p - c - n * sep, 0.042) - gaussian(p - c + n * sep, 0.042);
            w += g * env * gDt * 340.0 * vigor * (s >= 2 ? 1.4 : 1.0);
        }
    }
    float edgeFade = smoothstep(0.0, 0.05, min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y)));
    return vec4(clamp(w, -60.0, 60.0) * edgeFade, 0.0, 0.0, 0.0);
}

vec4 dyePass() {
    vec2 uv = _uv;
    vec2 p = (uv - 0.5) * vec2(ASP, 1.0);
    vec2 k = vec2(1.0 / ASP, 1.0) * gDt;
    vec2 u1 = texture(vel, uv).xy;
    vec2 um = texture(vel, uv - 0.5 * u1 * k).xy;
    vec2 ub = uv - um * k;
    vec3 d = vec3(0.0);
    if (ub.x > 0.0 && ub.x < 1.0 && ub.y > 0.0 && ub.y < 1.0) {
        d = texture(dye, ub).rgb;
        // Keep the filaments from melting: a little unsharp mask.
        if (quality > 0.5) {
        vec3 b = 0.25 * (texture(dye, ub + vec2(DYE_TEXEL.x, 0.0)).rgb + texture(dye, ub - vec2(DYE_TEXEL.x, 0.0)).rgb
                       + texture(dye, ub + vec2(0.0, DYE_TEXEL.y)).rgb + texture(dye, ub - vec2(0.0, DYE_TEXEL.y)).rgb);
        d = max(d + 0.09 * (d - b), 0.0);
        }
    }
    d *= smoothstep(0.0, 0.035, min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y)));
    float dsum = d.r + d.g + d.b;
    d *= exp(-gDt * wash * (0.55 + 0.22 * dsum));
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    for (int s = 0; s < 7; s++) {
        if (sourceEnv(s) < 0.002) { continue; }
        vec2 c;
        vec2 dir;
        float env;
        float ink;
        source(s, c, dir, env, ink);
        if (env > 0.002) {
            vec2 rel = p - c;
            float al = dot(rel, dir);
            float ac = dot(rel, vec2(-dir.y, dir.x));
            float g = exp(-(al * al) / 0.0064 - (ac * ac) / 0.0006);
            float amt = g * env * gDt * 52.0 * ink_amount * (s >= 2 ? 1.6 : 1.0);
            vec3 sel = vec3(ink < 0.5 ? 1.0 : 0.15, (ink > 0.5 && ink < 1.5) ? 1.0 : 0.15, ink > 1.5 ? 1.0 : 0.15);
            d += sel * amt;
        }
    }
    // Pigment dust: a few bright flecks inside thick ink on the highs.
    vec2 cell = floor(uv * vec2(512.0, 288.0));
    float hs = _hash12(cell + floor(gT * 24.0) * 7.31);
    float fleck = step(1.0 - 0.0035 * high * dust, hs) * smoothstep(0.12, 0.5, dsum);
    d += fleck * normalize(d + 0.001) * 0.9;
    return vec4(min(d, 4.0), 0.0);
}

// ---------------------------------------------------------------- picture

// One palette: ground centre, ground edge, three pigments, black (1) or pale
// (0). The pigments are transmission colours when pale and glow when black.
void palette(float id, out vec3 g0, out vec3 g1, out vec3 pa, out vec3 pb, out vec3 pc, out float black) {
    if (id < 0.5) {
        g0 = vec3(1.0, 0.975, 0.93); g1 = vec3(0.84, 0.80, 0.78);
        pa = vec3(1.0, 0.52, 0.10); pb = vec3(0.95, 0.12, 0.45); pc = vec3(0.42, 0.15, 0.85);
        black = 0.0;
    } else if (id < 1.5) {
        g0 = vec3(0.020, 0.010, 0.016); g1 = vec3(0.004, 0.003, 0.006);
        pa = vec3(1.0, 0.36, 0.05); pb = vec3(1.0, 0.07, 0.38); pc = vec3(1.0, 0.80, 0.30);
        black = 1.0;
    } else if (id < 2.5) {
        g0 = vec3(0.95, 1.0, 0.98); g1 = vec3(0.76, 0.84, 0.86);
        pa = vec3(0.06, 0.62, 0.62); pb = vec3(0.07, 0.26, 0.78); pc = vec3(0.50, 0.82, 0.18);
        black = 0.0;
    } else {
        g0 = vec3(0.004, 0.012, 0.022); g1 = vec3(0.002, 0.003, 0.008);
        pa = vec3(0.06, 0.95, 0.68); pb = vec3(0.40, 0.22, 1.0); pc = vec3(0.05, 0.60, 1.0);
        black = 1.0;
    }
}

vec4 picture() {
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    float dtE = TIME - c1.z;
    float pin = floor(palette_id + 0.5);
    float idNew = pin > 0.5 ? pin - 1.0 : mod(c1.y + 400.0, 4.0);
    float idOld = pin > 0.5 ? pin - 1.0 : mod(c1.y - 1.0 + 400.0, 4.0);
    float mixA = smoothstep(0.1, 1.1, dtE);
    vec3 g0a; vec3 g1a; vec3 paa; vec3 pba; vec3 pca; float bka;
    vec3 g0b; vec3 g1b; vec3 pab; vec3 pbb; vec3 pcb; float bkb;
    palette(idOld, g0a, g1a, paa, pba, pca, bka);
    palette(idNew, g0b, g1b, pab, pbb, pcb, bkb);
    vec3 g0 = mix(g0a, g0b, mixA);
    vec3 g1 = mix(g1a, g1b, mixA);
    vec3 pa = mix(paa, pab, mixA);
    vec3 pb = mix(pba, pbb, mixA);
    vec3 pc = mix(pca, pcb, mixA);
    float black = mix(bka, bkb, mixA);

    vec2 uv = _uv;
    vec2 q = _uvc;
    float rad = length(uv - 0.5);
    float edge = smoothstep(0.15, 0.75, rad);
    vec2 e = DYE_TEXEL * (1.0 + focus * (0.4 + 5.0 * edge));
    vec3 dc = texture(dye, uv).rgb;
    vec3 d = dc;
    vec2 grad = vec2(0.0);
    if (quality > 0.5) {
        vec3 dxp = texture(dye, uv + vec2(e.x, 0.0)).rgb;
        vec3 dxm = texture(dye, uv - vec2(e.x, 0.0)).rgb;
        vec3 dyp = texture(dye, uv + vec2(0.0, e.y)).rgb;
        vec3 dym = texture(dye, uv - vec2(0.0, e.y)).rgb;
        d = (2.0 * dc + dxp + dxm + dyp + dym) * (1.0 / 6.0);
        grad = vec2((dxp.r + dxp.g + dxp.b) - (dxm.r + dxm.g + dxm.b), (dyp.r + dyp.g + dyp.b) - (dym.r + dym.g + dym.b)) * (0.6 / (1.0 + focus * 2.0 * edge));
    }
    d = d / (1.0 + 0.6 * d);
    float h = d.r + d.g + d.b;
    vec3 nrm = normalize(vec3(-grad * 2.2, 1.0));
    const vec3 LDIR = normalize(vec3(-0.5, 0.65, 0.6));
    float diff = dot(nrm, LDIR);
    float spec = pow(max(dot(nrm, normalize(LDIR + vec3(0.0, 0.0, 1.0))), 0.0), 36.0) * smoothstep(0.04, 0.5, h);

    vec3 ground = mix(g0, g1, smoothstep(0.0, 0.85, rad));
    vec3 pale = vec3(0.0);
    vec3 dark = vec3(0.0);
    // Only the model(s) the palette needs: black and pale are uniform choices.
    if (black < 0.98) {
        // Pale water: ink absorbs the light behind it.
        vec3 absorb = d.r * (-log(pa)) + d.g * (-log(pb)) + d.b * (-log(pc));
        vec3 tr = exp(-absorb * 1.5);
        pale = ground * tr * (0.84 + 0.30 * diff);
        pale += (1.0 - tr) * 0.05 * vec3(1.0, 0.9, 0.85);
        pale += spec * gloss * 0.28 * ground;
    }
    vec3 tint = vec3(1.0);
    if (black > 0.02) {
        // Black water: ink is lit from behind and glows, hottest where thick.
        vec3 glowc = pa * (1.0 - exp(-d.r * 2.0)) + pb * (1.0 - exp(-d.g * 2.0)) + pc * (1.0 - exp(-d.b * 2.0));
        tint = glowc / max(max(glowc.r, glowc.g), max(glowc.b, 0.05));
        dark = ground + glowc * (0.45 + 0.75 * diff) * 1.25;
        dark += tint * smoothstep(1.4, 3.6, h) * 0.45;
        dark += tint * length(grad) * 0.9 * smoothstep(0.02, 0.4, h);
        dark += spec * gloss * 0.6 * (0.5 * tint + 0.5);
    }
    vec3 col = mix(pale, dark, black);

    // Specks out of focus, two depths, drifting up the glass.
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    float specks = 0.0;
    for (int L = 0; L < 2; L++) {
        if (quality < 0.5) { break; }
        float sz = L == 0 ? 0.16 : 0.09;
        vec2 sp = q / sz + vec2(0.0, gT * (L == 0 ? 0.012 : 0.02)) + float(L) * 7.7;
        vec2 ci = floor(sp);
        vec2 hh = _hash22(ci + float(L) * 31.0);
        vec2 cc = ci + 0.2 + 0.6 * hh;
        float hr = _hash12(ci + 3.7 + float(L));
        float r = (0.12 + 0.2 * hr) * (L == 0 ? 1.0 : 0.7);
        float disc = 1.0 - smoothstep(r * 0.6, r, length(sp - cc));
        specks += disc * step(0.7, hr) * (L == 0 ? 0.035 : 0.05) * (0.6 + 1.6 * high);
    }
    specks *= dust * 0.8;
    vec3 speck_pale = col * (1.0 - 0.5 * specks);
    vec3 speck_dark = col + specks * (0.4 * pa + 0.4 * pb + 0.2) * 1.4;
    col = mix(speck_pale, speck_dark, black);

    float vig = 1.0 - mix(0.12, 0.35, black) * dot(q, q);
    col *= vig * brightness;
    return vec4(clamp(col, 0.0, 1.0), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return clockPass(); }
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    vec4 c2 = texelFetch(clock, ivec2(2, 0), 0);
    gT = c0.y;
    gDt = c0.w;
    vec4 c3 = texelFetch(clock, ivec2(3, 0), 0);
    // Below half quality the water is stepped every other frame, twice as far.
    gSim = quality > 0.5 || mod(c3.y, 2.0) < 0.5;
    if (quality <= 0.5) { gDt = c3.x + c3.z; }
    gKicks = c2.y;
    gEpoch = c1.y;
    gDropAge = TIME - c1.z;
    if (PASSINDEX == 1) { return gSim ? velPass() : texture(vel, _uv); }
    if (PASSINDEX == 2) { return gSim ? omegaPass() : texture(omega, _uv); }
    if (PASSINDEX == 3) { return gSim ? dyePass() : texture(dye, _uv); }
    return picture();
}
