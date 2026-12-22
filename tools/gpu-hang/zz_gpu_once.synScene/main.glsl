// HANGS THE GPU ON PURPOSE from 23.5 s: see ../README.md. Not a scene.
vec4 renderMain(void) {
    float a = fract(_uvc.x + TIME * 0.1);
    if (TIME > 23.5 && TIME < 24.0) {
        int outer = 4000 + int(TIME * 0.0);
        for (int i = 0; i < outer; i++) {
            for (int j = 0; j < 1000000; j++) {
                a = fract(a * 1.0001 + 0.1234);
            }
        }
    }
    return vec4(vec3(a), 1.0);
}
