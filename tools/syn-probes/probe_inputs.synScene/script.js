// Strobe probe: passes three script globals to the shader, which declares
// nothing for them (the host declares script uniforms). Original work, MIT.
// A global that does not exist arrives as -99, drawn magenta.

function num(v) {
  return typeof v === "number" ? v : -99;
}

function update(dt) {
  setUniform("p_prime", num(typeof syn_PrimeBang !== "undefined" ? syn_PrimeBang : undefined));
  setUniform("p_input", num(typeof syn_InputLevel !== "undefined" ? syn_InputLevel : undefined));
  setUniform("p_expo", num(typeof syn_BassExpoCurve !== "undefined" ? syn_BassExpoCurve : undefined));
}
