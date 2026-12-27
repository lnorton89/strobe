// ESCHA Aether: the aether fluid from ESCHA, rebuilt as a Strobe scene.
//
// Pass 0 ("aether") is the memory: how much aether is at each point. Every
// frame it is carried along by the swirl, thinned, and topped up.
// The final pass is the picture: it colours that amount.
//
// Distances are in CELLS, as in ESCHA. The screen is 180 cells tall.

const float ROWS = 180.0;

vec2 screenCells() { return vec2(ROWS * 16.0 / 9.0, ROWS); }

// ---- 1. Noise: ESCHA's churnHash and aeNoiseGrad (fluid.frag) -----------

float churnHash(ivec2 c) {
    uint h = uint(c.x) * 73856093u ^ uint(c.y) * 19349663u;
    h = (h ^ (h >> 13)) * 1274126177u;
    return float(h ^ (h >> 16)) * (1.0 / 4294967296.0);
}

// Smooth random hills. x is the height, yz is the slope.
// The fade curve is one step smoother than ESCHA's (quintic, not cubic): at
// this size the cubic's crease along every lattice line shows in the eddy glow.
vec3 noiseGrad(vec2 p) {
    ivec2 i = ivec2(floor(p));
    vec2 f = fract(p);
    vec2 u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    vec2 du = 30.0 * f * f * (1.0 - f) * (1.0 - f);
    float a = churnHash(i),               b = churnHash(i + ivec2(1, 0));
    float c = churnHash(i + ivec2(0, 1)), d = churnHash(i + ivec2(1, 1));
    float n = mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
    return vec3(n, du.x * mix(b - a, d - c, u.y), du.y * mix(c - a, d - b, u.x));
}

// ---- 2. Swirl: ESCHA's stream function ----------------------------------

// Flow in cells per second. Walking ACROSS the slope of the hills, never up or
// down it, goes round and round: that is a swirl, and it can't pile fluid up.
// The two layers are tilted, or the noise's square grid shows as boxy swirls.
const mat2 TILT_A = mat2(0.88, 0.48, -0.48, 0.88);
const mat2 TILT_B = mat2(0.28, 0.96, -0.96, 0.28);

vec2 swirlAt(vec2 q) {
    vec3 big   = noiseGrad(TILT_A * q / swirl_size + vec2(53.7, -TIME * 0.12));
    vec3 small = noiseGrad(TILT_B * q / (swirl_size * 0.41) + vec2(11.3 + TIME * 0.17, 7.9));
    // vector * matrix tilts each slope back to screen directions.
    vec2 slope = big.yz * TILT_A + 0.45 * small.yz * TILT_B;
    return vec2(slope.y, -slope.x) * churn * (1.0 + 1.5 * react * syn_BassLevel);
}

// ---- 3. Pass 0: move the aether ------------------------------------------

float blob(vec2 q, vec2 centre, float radius) {
    vec2 d = (q - centre) / radius;
    return exp(-dot(d, d));
}

// Read the aether between pixels without softening it. Plain texture() averages
// neighbours, and doing that 60 times a second melts all detail. This is a
// Catmull-Rom filter: it fits a curve through 4x4 pixels (in 9 reads).
float sharpRead(vec2 uv) {
    vec2 res = vec2(textureSize(aether, 0));
    vec2 pos = uv * res;
    vec2 mid = floor(pos - 0.5) + 0.5;
    vec2 f = pos - mid;
    vec2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    vec2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    vec2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    vec2 w3 = f * f * (-0.5 + 0.5 * f);
    vec2 w12 = w1 + w2;
    vec2 a = (mid - 1.0) / res, b = (mid + w2 / w12) / res, c = (mid + 2.0) / res;
    float sum =
        (texture(aether, vec2(a.x, a.y)).r * w0.x + texture(aether, vec2(b.x, a.y)).r * w12.x + texture(aether, vec2(c.x, a.y)).r * w3.x) * w0.y +
        (texture(aether, vec2(a.x, b.y)).r * w0.x + texture(aether, vec2(b.x, b.y)).r * w12.x + texture(aether, vec2(c.x, b.y)).r * w3.x) * w12.y +
        (texture(aether, vec2(a.x, c.y)).r * w0.x + texture(aether, vec2(b.x, c.y)).r * w12.x + texture(aether, vec2(c.x, c.y)).r * w3.x) * w3.y;
    return max(sum, 0.0);
}

// Poured aether is streaky, so the swirl has threads to draw out.
float streaks(vec2 q) {
    float n = noiseGrad(q / 4.0 + vec2(0.0, TIME * 1.5)).x * 0.6 + noiseGrad(TILT_B * q / 1.8).x * 0.4;
    return 2.2 * smoothstep(0.42, 0.62, n);
}

vec4 moveAether() {
    vec2 size = screenCells();
    vec2 q = _uv * size;

    // Green remembers the last frame's time, which gives the time step.
    float dt = clamp(TIME - texture(aether, _uv).g, 0.0, 0.05);

    // "What is here now was upstream a moment ago." Look half a step back
    // first, then use the flow there: that keeps the curls tight.
    vec2 middle = q - 0.5 * dt * swirlAt(q);
    vec2 from = q - dt * swirlAt(middle);
    float amount = sharpRead(from / size);
    amount *= exp(-fade * dt);

    float grain = streaks(q);

    // Four slow wandering springs, so it never runs dry.
    for (int k = 0; k < 4; k++) {
        float t = TIME * 0.23 + float(k) * 1.5708;
        vec2 c = size * (0.5 + vec2(0.34 * cos(t), 0.30 * sin(t * 1.7 + float(k))));
        amount += blob(q, c, 17.0) * supply * 2.2 * grain * dt;
    }

    // Each kick drops a blob somewhere new.
    float beat = floor(syn_BeatTime);
    vec2 spot = size * (0.15 + 0.7 * vec2(churnHash(ivec2(int(beat), 3)), churnHash(ivec2(int(beat), 8))));
    amount += blob(q, spot, 16.0) * syn_BassHits * react * supply * 5.0 * grain * dt;

    return vec4(min(amount, 1.4), TIME, 0.0, 1.0);
}

// ---- 4. The picture: ESCHA's aether look --------------------------------

float shimmerAt(vec2 q) {
    return noiseGrad(q / 9.0 + TIME * vec2(0.25, 0.14)).x * 0.55
         + noiseGrad(q / 3.4 + vec2(47.3, 83.1) + TIME * vec2(-0.37, 0.45)).x * 0.45;
}

// Turn a colour round the wheel; greys stay grey. 1.0 is a full turn.
vec3 turnHue(vec3 c, float turns) {
    float a = turns * 6.2831853;
    vec3 grey = vec3(0.57735);
    return c * cos(a) + cross(grey, c) * sin(a) + grey * dot(grey, c) * (1.0 - cos(a));
}

vec4 picture() {
    vec2 size = screenCells();
    vec2 q = _uv * size;
    if (pixel_size >= 0.5) { q = (floor(q / pixel_size) + 0.5) * pixel_size; }

    float amount = texture(aether, q / size).r;
    vec2 v = swirlAt(q);

    // Two copies of the shimmer ride the flow, half a cycle apart. Each fades
    // out before it stretches too far, so the pattern flows for ever.
    float phaseA = fract(TIME / 1.2 + noiseGrad(q / 40.0).x);
    float phaseB = fract(phaseA + 0.5);
    float useA = 1.0 - abs(2.0 * phaseA - 1.0);
    float shimmer = mix(shimmerAt(q - v * phaseB * 0.6), shimmerAt(q - v * phaseA * 0.6), useA);

    // Body: the silver substance, thicker where there is more aether.
    vec3 body = mix(vec3(0.28, 0.35, 0.32), vec3(0.78, 0.85, 0.82), smoothstep(0.22, 0.62, shimmer));
    float cover = smoothstep(0.05, 0.40, amount);

    // Treat the amount as a height and light it from the top left: the side of
    // a thread facing the light is bright, the far side dark.
    vec2 e = 0.35 / size;
    vec2 rise = vec2(texture(aether, q / size + vec2(e.x, 0.0)).r - texture(aether, q / size - vec2(e.x, 0.0)).r,
                     texture(aether, q / size + vec2(0.0, e.y)).r - texture(aether, q / size - vec2(0.0, e.y)).r);
    vec3 normal = normalize(vec3(-rise * 5.0, 1.0));
    float light = max(dot(normal, normalize(vec3(-0.5, 0.6, 0.65))), 0.0);
    vec3 col = mix(vec3(0.010, 0.020, 0.028), body * (0.12 + 0.35 * amount) * (0.35 + 1.3 * light), cover);
    col += vec3(0.75, 1.0, 0.9) * pow(light, 24.0) * cover * 0.35 * smoothstep(0.02, 0.2, length(rise));

    // Light: added on top, so it glows instead of tinting.
    vec3 mint = vec3(0.40, 1.00, 0.70);
    col += mint * smoothstep(0.66, 0.95, shimmer) * cover * (0.4 + 2.0 * react * syn_HighLevel);

    // Eddy cores: where the flow spins more than it shears (Okubo-Weiss). Only
    // the edges of threads light up there; filling the core in makes a disc.
    vec2 dx = (swirlAt(q + vec2(2.0, 0.0)) - swirlAt(q - vec2(2.0, 0.0))) * 0.25;
    vec2 dy = (swirlAt(q + vec2(0.0, 2.0)) - swirlAt(q - vec2(0.0, 2.0))) * 0.25;
    float spin = dx.y - dy.x;
    float shear = length(vec2(dx.x - dy.y, dx.y + dy.x));
    float core = max(spin * spin - shear * shear, 0.0);
    col += mint * (core * core / (core * core + 900.0)) * cover * smoothstep(0.03, 0.30, length(rise)) * eddy_glow;

    return vec4(max(turnHue(col, hue), 0.0), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return moveAether(); }
    return picture();
}
