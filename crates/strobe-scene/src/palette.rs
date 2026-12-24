// ============================================================================
// Module:       strobe_scene::palette
// Description:  Palettes: up to five colours the output is put into, the
//               built-in ones, which one a session asked for, and taking one
//               out of a picture's pixels.
//
// Dependencies: std
// ============================================================================

//! Palettes (D1270).
//!
//! A [`Palette`] is a name and up to [`MAX_COLOURS`] colours. The output's
//! post stage draws the picture in them (`strobe_gfx::post`): the picture's
//! brightness picks a place on a ramp that runs from black through the
//! colours, darkest first. It is Strobe's own step, beside Synesthesia's
//! Limit Colors and not a change to it.
//!
//! **Chosen by name.** A preset, a cue and the operator name a palette;
//! [`Choice`] holds that name and the [`Ramp`] it was found to mean. The
//! names are looked up in a [`Library`]: the built-in palettes, then the
//! operator's own. [`NONE`] is the reserved name for no palette, so a cue
//! can turn one off. A name the library does not have is no palette, and
//! the caller is told once so it can say so.
//!
//! **From a picture.** [`extract`] takes RGBA pixels and returns the
//! palette's colours. It is k-means in Oklab over a histogram, started from
//! the picture's own most common and most different colours, so the same
//! pixels always give the same palette (D1273). It allocates and takes a few
//! milliseconds, so it belongs on a worker thread, never on the frame loop.

/// The most colours a palette holds.
pub const MAX_COLOURS: usize = 5;

/// The most stops a [`Ramp`] has. A palette's sit at equal steps, 1 to 5 of
/// them, and 60 divides by each: two palettes mixed on 60 steps have every
/// bend of both, so the mix is exact (D1345).
pub const MAX_STOPS: usize = 60;

/// The longest palette name, in characters.
pub const MAX_NAME: usize = 48;

/// The name that means no palette, in a preset or a cue.
pub const NONE: &str = "none";

/// An sRGB colour, a byte a channel, as it is written in a file.
pub type Rgb8 = [u8; 3];

/// A named set of one to [`MAX_COLOURS`] colours, in the order written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    name: String,
    colours: Vec<Rgb8>,
}

/// Why a palette could not be made or kept.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PaletteError {
    /// The name is blank, too long, has a control character, or is reserved.
    #[error(
        "\"{0}\" cannot be a palette's name: use up to {MAX_NAME} characters, and not \"none\""
    )]
    BadName(String),
    /// A palette has one to five colours.
    #[error("a palette has 1 to {MAX_COLOURS} colours, not {0}")]
    BadCount(usize),
    /// A built-in palette has the name.
    #[error("\"{0}\" is a built-in palette; choose another name")]
    BuiltIn(String),
    /// No palette of the operator's has the name.
    #[error("there is no saved palette called \"{0}\"")]
    Missing(String),
}

impl Palette {
    /// A palette called `name` (trimmed) of `colours`.
    pub fn new(name: &str, colours: &[Rgb8]) -> Result<Self, PaletteError> {
        let name = name.trim();
        if !valid_name(name) {
            return Err(PaletteError::BadName(name.to_string()));
        }
        if colours.is_empty() || colours.len() > MAX_COLOURS {
            return Err(PaletteError::BadCount(colours.len()));
        }
        Ok(Self {
            name: name.to_string(),
            colours: colours.to_vec(),
        })
    }

    /// The name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The colours, in the order written.
    pub fn colours(&self) -> &[Rgb8] {
        &self.colours
    }
}

/// Whether `name`, trimmed, can name a palette.
pub fn valid_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.chars().count() <= MAX_NAME
        && !name.chars().any(char::is_control)
        && !same_name(name, NONE)
}

/// Whether two names mean the same palette: case and the spaces around do
/// not count.
pub fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    a == b || a.to_lowercase() == b.to_lowercase()
}

/// `#RRGGBB`, the form a palette file holds.
pub fn to_hex([r, g, b]: Rgb8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Reads `#RRGGBB`, with or without the `#`.
pub fn from_hex(text: &str) -> Option<Rgb8> {
    let digits = text.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    Some([r, g, b])
}

/// The colours as the post stage draws them: darkest first, `0..1` a
/// channel, a fixed size so a frame copies it and allocates nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ramp {
    stops: [[f32; 3]; MAX_STOPS],
    count: u8,
}

impl Ramp {
    /// The ramp through `colours`, sorted from dark to light so the
    /// picture's shading survives whatever order they were written in.
    /// `None` for no colours; more than [`MAX_COLOURS`] are cut off.
    pub fn new(colours: &[Rgb8]) -> Option<Self> {
        if colours.is_empty() {
            return None;
        }
        let mut sorted: Vec<Rgb8> = colours.iter().copied().take(MAX_COLOURS).collect();
        sorted.sort_by(|a, b| luminance(*a).total_cmp(&luminance(*b)));
        let mut stops = [[0.0; 3]; MAX_STOPS];
        for (stop, colour) in stops.iter_mut().zip(&sorted) {
            *stop = colour.map(|c| f32::from(c) / 255.0);
        }
        Some(Self {
            stops,
            count: sorted.len() as u8,
        })
    }

    /// Every stop; those past [`Self::count`] are black and not drawn.
    pub fn stops(&self) -> &[[f32; 3]; MAX_STOPS] {
        &self.stops
    }

    /// How many stops it has: a palette's colours, 1 to [`MAX_COLOURS`], or
    /// [`MAX_STOPS`] for a mix of two.
    pub fn count(&self) -> usize {
        usize::from(self.count)
    }

    /// The colour at `t`, `0..1`, as the post stage works it out.
    pub fn at(&self, t: f32) -> [f32; 3] {
        let place = t.clamp(0.0, 1.0) * f32::from(self.count);
        let index = (place.floor() as usize).min(self.count().saturating_sub(1));
        let stop = |index: usize| self.stops.get(index).copied().unwrap_or_default();
        let from = index.checked_sub(1).map_or([0.0; 3], stop);
        let to = stop(index);
        let part = place - index as f32;
        std::array::from_fn(|c| from[c] + (to[c] - from[c]) * part)
    }
}

/// A ramp and how far the picture is put into it, above 0 and up to 1.
pub type Drawn = (Ramp, f32);

/// What draws the picture `share` of the way from being put into `from` to
/// being put into `to`, either of which may be no palette at all.
///
/// Drawing with a palette mixes the picture with a colour looked up by its
/// luminance, so the mix of two such pictures is one of the same kind: a
/// looked-up colour, and how far. No allocation.
pub fn blend(from: Option<Drawn>, to: Option<Drawn>, share: f32) -> Option<Drawn> {
    let share = if share.is_nan() {
        1.0
    } else {
        share.clamp(0.0, 1.0)
    };
    if from == to || share >= 1.0 {
        return to;
    }
    if share <= 0.0 {
        return from;
    }
    let part = |drawn: &Option<Drawn>, share: f32| drawn.map_or(0.0, |(_, amount)| amount * share);
    let (before, after) = (part(&from, 1.0 - share), part(&to, share));
    let amount = before + after;
    if amount <= 0.0 {
        return None;
    }
    match (from, to) {
        // One palette fading in or out is itself, by less.
        (Some((ramp, _)), None) | (None, Some((ramp, _))) => Some((ramp, amount)),
        (Some((old, _)), Some((new, _))) => {
            let stops = std::array::from_fn(|index| {
                let t = (index + 1) as f32 / MAX_STOPS as f32;
                let (old, new) = (old.at(t), new.at(t));
                std::array::from_fn(|c| (old[c] * before + new[c] * after) / amount)
            });
            let count = MAX_STOPS as u8;
            Some((Ramp { stops, count }, amount))
        }
        (None, None) => None,
    }
}

/// The palette on the output while scenes change (D1345).
///
/// A change of scene starts from what the output was last drawn with, which
/// may itself have been half-way between two, and goes to the new scene's
/// palette as the picture does.
#[derive(Debug, Clone, Default)]
pub struct Crossing {
    /// What the last frame was drawn with.
    shown: Option<Drawn>,
    /// What it was when the change under way began.
    from: Option<Drawn>,
    /// Which change that is.
    change: Option<u64>,
}

impl Crossing {
    /// What to draw this frame with, `to` being the live scene's palette and
    /// `change` the change of scene under way: a number of its own and how
    /// much of the picture is the new scene's.
    pub fn step(&mut self, change: Option<(u64, f32)>, to: Option<Drawn>) -> Option<Drawn> {
        let id = change.map(|(id, _)| id);
        if id != self.change {
            self.change = id;
            self.from = self.shown;
        }
        self.shown = change.map_or(to, |(_, share)| blend(self.from, to, share));
        self.shown
    }
}

/// Rec. 709 luminance of the sRGB values as stored, `0..1`: the weights
/// Limit Colors uses, on the same values the stage reads.
pub fn luminance([r, g, b]: Rgb8) -> f32 {
    (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0
}

/// The built-in palettes, by name: Strobe's own, drawn up for this list.
const BUILT_IN: [(&str, &[Rgb8]); 10] = [
    (
        "Ember",
        &[
            [0x3B, 0x0A, 0x0A],
            [0x8C, 0x1C, 0x13],
            [0xD9, 0x48, 0x1C],
            [0xF5, 0x9A, 0x23],
            [0xFF, 0xE9, 0xA8],
        ],
    ),
    (
        "Deep water",
        &[
            [0x04, 0x14, 0x2E],
            [0x0B, 0x3C, 0x6F],
            [0x12, 0x77, 0xA8],
            [0x35, 0xC2, 0xC9],
            [0xD6, 0xFF, 0xF2],
        ],
    ),
    (
        "Dusk",
        &[
            [0x1B, 0x10, 0x36],
            [0x5B, 0x1F, 0x69],
            [0xB5, 0x33, 0x6F],
            [0xF2, 0x6B, 0x4E],
            [0xFF, 0xD0, 0x8A],
        ],
    ),
    (
        "Night signs",
        &[
            [0x12, 0x08, 0x2B],
            [0x5A, 0x12, 0xC9],
            [0xFF, 0x1F, 0x8F],
            [0x18, 0xD6, 0xE8],
            [0xF4, 0xFF, 0x61],
        ],
    ),
    (
        "Forest",
        &[
            [0x0C, 0x1E, 0x14],
            [0x1F, 0x4D, 0x2E],
            [0x5C, 0x8A, 0x3A],
            [0xB5, 0xC9, 0x5A],
            [0xF3, 0xF2, 0xC4],
        ],
    ),
    (
        "Ice",
        &[
            [0x0A, 0x1A, 0x2F],
            [0x2C, 0x5C, 0x8F],
            [0x6F, 0xA8, 0xD6],
            [0xB7, 0xE0, 0xF2],
            [0xFF, 0xFF, 0xFF],
        ],
    ),
    (
        "Candy",
        &[
            [0x3D, 0x11, 0x52],
            [0xA2, 0x32, 0x7F],
            [0xFF, 0x6F, 0xA5],
            [0xFF, 0xB7, 0xA8],
            [0xFF, 0xF3, 0xD9],
        ],
    ),
    (
        "Copper and teal",
        &[
            [0x06, 0x26, 0x2B],
            [0x13, 0x66, 0x6B],
            [0xC0, 0x62, 0x2D],
            [0xF0, 0xA4, 0x5D],
            [0xFB, 0xE9, 0xCF],
        ],
    ),
    (
        "Black and gold",
        &[[0x4A, 0x2E, 0x06], [0xD9, 0xA5, 0x20], [0xFF, 0xF1, 0xC2]],
    ),
    ("Red and white", &[[0xB8, 0x0F, 0x1E], [0xFF, 0xFF, 0xFF]]),
];

/// Every palette there is to choose from: the built-in ones, then the
/// operator's own by name.
#[derive(Debug, Clone, PartialEq)]
pub struct Library {
    palettes: Vec<Palette>,
    built_in: usize,
    /// Moves with every change, so a [`Choice`] knows to look again.
    rev: u64,
}

impl Default for Library {
    fn default() -> Self {
        let palettes: Vec<Palette> = BUILT_IN
            .iter()
            .filter_map(|(name, colours)| Palette::new(name, colours).ok())
            .collect();
        Self {
            built_in: palettes.len(),
            palettes,
            rev: 1,
        }
    }
}

impl Library {
    /// A number that moves with every change to what is here.
    pub fn revision(&self) -> u64 {
        self.rev
    }

    /// The built-in palettes and `own`, the operator's. One of theirs with a
    /// built-in palette's name, or a name used twice, is left out and
    /// returned as why.
    pub fn with(own: Vec<Palette>) -> (Self, Vec<PaletteError>) {
        let mut library = Self::default();
        let mut problems = Vec::new();
        for palette in own {
            let taken = library.find(palette.name()).is_some();
            if taken && library.is_built_in(palette.name()) {
                problems.push(PaletteError::BuiltIn(palette.name));
            } else {
                library.put(palette);
            }
        }
        (library, problems)
    }

    /// Every palette, the built-in ones first.
    pub fn all(&self) -> &[Palette] {
        &self.palettes
    }

    /// The operator's own palettes.
    pub fn own(&self) -> &[Palette] {
        self.palettes.get(self.built_in..).unwrap_or_default()
    }

    /// The palette called `name`, whatever its case.
    pub fn find(&self, name: &str) -> Option<&Palette> {
        self.palettes.iter().find(|p| same_name(p.name(), name))
    }

    /// Whether `name` is a built-in palette's.
    pub fn is_built_in(&self, name: &str) -> bool {
        self.palettes
            .iter()
            .take(self.built_in)
            .any(|p| same_name(p.name(), name))
    }

    /// Adds `palette`, or puts it in the place of the operator's one of the
    /// same name. A built-in palette is never replaced.
    pub fn save(&mut self, palette: Palette) -> Result<(), PaletteError> {
        if self.is_built_in(palette.name()) {
            return Err(PaletteError::BuiltIn(palette.name));
        }
        self.put(palette);
        Ok(())
    }

    fn put(&mut self, palette: Palette) {
        match self
            .palettes
            .iter_mut()
            .find(|p| same_name(p.name(), palette.name()))
        {
            Some(slot) => *slot = palette,
            None => {
                self.palettes.push(palette);
                if let Some(own) = self.palettes.get_mut(self.built_in..) {
                    own.sort_by_key(|p| p.name().to_lowercase());
                }
            }
        }
        self.rev += 1;
    }

    /// Removes the operator's palette called `name`.
    pub fn remove(&mut self, name: &str) -> Result<(), PaletteError> {
        if self.is_built_in(name) {
            return Err(PaletteError::BuiltIn(name.to_string()));
        }
        let before = self.palettes.len();
        self.palettes.retain(|p| !same_name(p.name(), name));
        if self.palettes.len() == before {
            return Err(PaletteError::Missing(name.to_string()));
        }
        self.rev += 1;
        Ok(())
    }

    /// The palette after the one called `name`, for a pad or a key that
    /// steps through them: the first from none or from a name that is not
    /// here, and none after the last.
    pub fn after(&self, name: Option<&str>) -> Option<&Palette> {
        let next = name
            .and_then(|name| self.palettes.iter().position(|p| same_name(p.name(), name)))
            .map_or(0, |at| at + 1);
        self.palettes.get(next)
    }
}

/// The palette one session's output is drawn in: the name asked for, and
/// the colours it was last found to have.
///
/// Setting it needs no library, so a cue can be prepared anywhere;
/// [`Self::resolve`] looks the name up before the frame is drawn, once per
/// name and once more when the library changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choice {
    name: Option<String>,
    /// A cue said [`NONE`], so the palette before it does not carry over.
    refused: bool,
    ramp: Option<Ramp>,
    /// The library revision `ramp` was read at; 0 before the first look.
    seen: u64,
}

impl Choice {
    /// Asks for the palette called `name`; `None`, a blank name or
    /// [`NONE`] is no palette, open to what carries over.
    pub fn set(&mut self, name: Option<&str>) {
        let name = name
            .map(str::trim)
            .filter(|name| !name.is_empty() && !same_name(name, NONE));
        if self.name.as_deref() != name {
            self.name = name.map(str::to_string);
            self.ramp = None;
            self.seen = 0;
        }
        self.refused = false;
    }

    /// As [`Self::set`] for a cue, whose [`NONE`] also keeps the palette
    /// before it from carrying over.
    pub fn set_by_cue(&mut self, name: &str) {
        self.set(Some(name));
        self.refused = same_name(name, NONE);
    }

    /// The name asked for, whether or not a palette has it.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// What a preset saves: the name, or [`NONE`].
    pub fn saved(&self) -> &str {
        self.name.as_deref().unwrap_or(NONE)
    }

    /// The colours to draw with, as last resolved.
    pub fn ramp(&self) -> Option<Ramp> {
        self.ramp
    }

    /// The colours the output would be drawn with if this scene took over
    /// from one with `before`: what [`Self::carry_from`] would leave.
    pub fn ramp_after(&self, before: &Self) -> Option<Ramp> {
        if self.name.is_none() && !self.refused {
            before.ramp
        } else {
            self.ramp
        }
    }

    /// Takes the palette of the scene before, unless this one names its own
    /// or a cue asked for none: the hand-over the meta controls make (D207).
    pub fn carry_from(&mut self, before: &Self) {
        if self.name.is_none() && !self.refused {
            self.clone_from(before);
            self.refused = false;
        }
    }

    /// Looks the name up in `library` if it has not been since the last
    /// change of either. Returns a name that is not there, the one time it
    /// is found missing: the picture is then drawn with no palette. With
    /// nothing changed this is one comparison.
    pub fn resolve(&mut self, library: &Library) -> Option<&str> {
        if self.seen == library.rev {
            return None;
        }
        self.seen = library.rev;
        let name = self.name.as_deref()?;
        self.ramp = library
            .find(name)
            .and_then(|palette| Ramp::new(palette.colours()));
        if self.ramp.is_none() {
            return Some(name);
        }
        None
    }
}

// ------------------------------------------------------------- extraction

/// Bits a channel in the extraction's histogram: 32 steps, finer than two
/// colours of a palette ever need to be told apart.
const BITS: u32 = 5;

/// The most pixels extraction reads; a larger picture is read on an even
/// grid.
const MAX_SAMPLES: usize = 1 << 16;

/// Pixels less opaque than this are not part of the picture.
const OPAQUE: u8 = 128;

/// Rounds of k-means. It settles in well under this on real pictures.
const ROUNDS: usize = 24;

/// Two centres closer than this in Oklab are one colour to the eye.
const SAME_COLOUR: f32 = 0.045;

/// One occupied cell of the histogram, or a cluster's centre.
#[derive(Debug, Clone, Copy)]
struct Swatch {
    lab: [f32; 3],
    rgb: [f32; 3],
    weight: f32,
}

/// The palette of a picture given as RGBA8 pixels, darkest first: one to
/// [`MAX_COLOURS`] colours, fewer when it has fewer. Empty for no opaque
/// pixel. The same pixels always give the same colours.
pub fn extract(rgba: &[u8]) -> Vec<Rgb8> {
    let cells = histogram(rgba);
    let mut centres = seeds(&cells);
    for _ in 0..ROUNDS {
        if !refine(&cells, &mut centres) {
            break;
        }
    }
    merge_alike(&mut centres);
    let mut colours: Vec<Rgb8> = centres
        .iter()
        .map(|c| c.rgb.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8))
        .collect();
    colours.sort_by(|a, b| luminance(*a).total_cmp(&luminance(*b)).then(a.cmp(b)));
    colours
}

/// The picture's colours, counted into `2^BITS` steps a channel; each cell
/// holds the mean of what fell in it.
fn histogram(rgba: &[u8]) -> Vec<Swatch> {
    let pixels = rgba.len() / 4;
    let step = pixels.div_ceil(MAX_SAMPLES).max(1);
    let mut counts = vec![[0_u32; 4]; 1 << (3 * BITS)];
    let shift = 8 - BITS;
    for &[r, g, b, a] in rgba.as_chunks::<4>().0.iter().step_by(step) {
        if a < OPAQUE {
            continue;
        }
        let [cr, cg, cb] = [r, g, b].map(|c| usize::from(c >> shift));
        if let Some(cell) = counts.get_mut((cr << (2 * BITS)) | (cg << BITS) | cb) {
            cell[0] += u32::from(r);
            cell[1] += u32::from(g);
            cell[2] += u32::from(b);
            cell[3] += 1;
        }
    }
    counts
        .into_iter()
        .filter(|cell| cell[3] > 0)
        .map(|[r, g, b, count]| {
            let n = count as f32;
            let rgb = [r, g, b].map(|sum| sum as f32 / n / 255.0);
            Swatch {
                lab: oklab(rgb),
                rgb,
                weight: n,
            }
        })
        .collect()
}

/// Where the clusters start: the most common colour, then each time the
/// colour that is both common and unlike every one so far. The square root
/// of the count lets a small bright accent in beside a large background.
fn seeds(cells: &[Swatch]) -> Vec<Swatch> {
    let mut centres: Vec<Swatch> = Vec::with_capacity(MAX_COLOURS);
    while centres.len() < MAX_COLOURS {
        let mut best: Option<(f32, &Swatch)> = None;
        for cell in cells {
            let apart = nearest(&centres, cell.lab).map_or(1.0, |(_, d)| d);
            let score = cell.weight.sqrt() * apart;
            // Strictly greater, so a tie goes to the first cell in order.
            if score > best.map_or(0.0, |(score, _)| score) {
                best = Some((score, cell));
            }
        }
        match best {
            Some((_, cell)) => centres.push(*cell),
            None => break,
        }
    }
    centres
}

/// The centre nearest `lab` and its squared distance.
fn nearest(centres: &[Swatch], lab: [f32; 3]) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    for (index, centre) in centres.iter().enumerate() {
        let d = distance2(centre.lab, lab);
        if best.is_none_or(|(_, least)| d < least) {
            best = Some((index, d));
        }
    }
    best
}

fn distance2(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(&b).map(|(x, y)| (x - y) * (x - y)).sum()
}

/// One round of k-means: every cell to its nearest centre, every centre to
/// the mean of its cells. Returns whether any centre moved.
fn refine(cells: &[Swatch], centres: &mut [Swatch]) -> bool {
    let mut sums = [([0.0_f64; 3], 0.0_f64); MAX_COLOURS];
    for cell in cells {
        let Some((index, _)) = nearest(centres, cell.lab) else {
            return false;
        };
        if let Some((sum, weight)) = sums.get_mut(index) {
            for (total, channel) in sum.iter_mut().zip(&cell.rgb) {
                *total += f64::from(*channel) * f64::from(cell.weight);
            }
            *weight += f64::from(cell.weight);
        }
    }
    let mut moved = false;
    for (centre, (sum, weight)) in centres.iter_mut().zip(&sums) {
        // A centre nothing is nearest to stays where it is; merging drops it.
        centre.weight = *weight as f32;
        if *weight <= 0.0 {
            continue;
        }
        let rgb = sum.map(|total| (total / weight) as f32);
        let lab = oklab(rgb);
        moved |= distance2(lab, centre.lab) > 1.0e-8;
        centre.rgb = rgb;
        centre.lab = lab;
    }
    moved
}

/// Drops centres with no pixels, and the smaller of any two that look the
/// same, so a two-colour picture gives two colours.
fn merge_alike(centres: &mut Vec<Swatch>) {
    centres.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    let mut kept: Vec<Swatch> = Vec::with_capacity(centres.len());
    for centre in centres.iter() {
        let alike = nearest(&kept, centre.lab).is_some_and(|(_, d)| d < SAME_COLOUR * SAME_COLOUR);
        if centre.weight > 0.0 && !alike {
            kept.push(*centre);
        }
    }
    *centres = kept;
}

/// Oklab of an sRGB colour (Björn Ottosson's published matrices): a space
/// where equal distances look about equally different.
fn oklab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|c| {
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    fn pixels(runs: &[(Rgb8, usize)]) -> Vec<u8> {
        runs.iter()
            .flat_map(|([r, g, b], n)| std::iter::repeat_n([*r, *g, *b, 255], *n))
            .flatten()
            .collect()
    }

    fn close(a: Rgb8, b: Rgb8, by: u8) -> bool {
        a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= by)
    }

    #[test]
    fn every_built_in_palette_is_valid_named_once_and_written_dark_to_light() {
        let library = Library::default();
        assert_eq!(library.all().len(), BUILT_IN.len(), "none was refused");
        for (index, palette) in library.all().iter().enumerate() {
            let name = palette.name();
            let again = library
                .all()
                .iter()
                .skip(index + 1)
                .any(|p| same_name(p.name(), name));
            assert!(!again, "{name} is used once");
            assert!(
                palette
                    .colours()
                    .windows(2)
                    .all(|w| luminance(w[0]) < luminance(w[1])),
                "{name}'s swatches run the way they are drawn"
            );
        }
    }

    #[test]
    fn a_palette_needs_a_usable_name_and_one_to_five_colours() {
        let red = [255, 0, 0];
        for name in ["", "   ", "none", " NONE ", "a\nb", &"x".repeat(49)] {
            assert!(
                matches!(Palette::new(name, &[red]), Err(PaletteError::BadName(_))),
                "{name:?} is refused"
            );
        }
        assert_eq!(
            Palette::new("x", &[]),
            Err(PaletteError::BadCount(0)),
            "none is too few"
        );
        assert_eq!(
            Palette::new("x", &[red; 6]),
            Err(PaletteError::BadCount(6)),
            "six is too many"
        );
        let trimmed = Palette::new(" Été ", &[red]);
        assert_eq!(
            trimmed.as_ref().map(Palette::name),
            Ok("Été"),
            "any letters, trimmed"
        );
    }

    #[test]
    fn hex_round_trips_and_nonsense_is_refused() {
        assert_eq!(from_hex("#0A1bFf"), Some([10, 27, 255]), "either case");
        assert_eq!(from_hex(" 0A1BFF "), Some([10, 27, 255]), "no #, spaces");
        assert_eq!(to_hex([10, 27, 255]), "#0A1BFF", "written in capitals");
        for text in ["", "#fff", "#GG0000", "#+12345", "#é1234", "#0A1BFF00"] {
            assert_eq!(from_hex(text), None, "{text:?}");
        }
    }

    /// The picture's `input` drawn with `drawn`, as the post stage does it.
    fn draw(drawn: Option<Drawn>, input: [f32; 3], t: f32) -> [f32; 3] {
        drawn.map_or(input, |(ramp, amount)| {
            let colour = ramp.at(t);
            std::array::from_fn(|c| input[c] + (colour[c] - input[c]) * amount)
        })
    }

    #[test]
    fn a_blend_of_two_palettes_draws_the_mix_of_the_two_pictures() -> Result<()> {
        let of = |colours: &[Rgb8], amount: f32| Ramp::new(colours).map(|ramp| (ramp, amount));
        let sides = [
            None,
            of(&[[255, 0, 0]], 1.0),
            of(&[[0, 0, 90], [0, 200, 255], [255, 255, 255]], 0.6),
            of(
                &[[40, 0, 0], [90, 10, 0], [200, 60, 0], [255, 160, 20]],
                1.0,
            ),
            of(
                &[
                    [9, 9, 9],
                    [50, 0, 90],
                    [0, 160, 80],
                    [250, 90, 90],
                    [255, 255, 0],
                ],
                0.3,
            ),
        ];
        let input = [0.2, 0.5, 0.7];
        for from in sides {
            for to in sides {
                for share in [0.0, 0.25, 0.5, 0.9, 1.0] {
                    let blended = blend(from, to, share);
                    for step in 0..=97 {
                        let t = step as f32 / 97.0;
                        let (old, new) = (draw(from, input, t), draw(to, input, t));
                        let got = draw(blended, input, t);
                        for c in 0..3 {
                            let want = old[c] + (new[c] - old[c]) * share;
                            assert!(
                                (got[c] - want).abs() < 1e-4,
                                "{from:?} to {to:?} at {share}, t {t}: {} for {want}",
                                got[c]
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn a_change_cut_short_goes_on_from_the_palette_on_screen() -> Result<()> {
        let of = |colour: Rgb8| Ramp::new(&[colour]).map(|ramp| (ramp, 1.0));
        let (red, green, blue) = (of([255, 0, 0]), of([0, 255, 0]), of([0, 0, 255]));
        let mut crossing = Crossing::default();
        assert_eq!(crossing.step(None, red), red, "no change under way");
        assert_eq!(crossing.step(Some((1, 0.0)), green), red, "it starts there");
        let half = crossing.step(Some((1, 0.5)), green);
        assert_eq!(
            half.map(|(ramp, _)| ramp.at(1.0)),
            Some([0.5, 0.5, 0.0]),
            "half-way lies between"
        );
        // Next, pressed half-way: another change, from the mix.
        assert_eq!(crossing.step(Some((2, 0.0)), blue), half, "no jump");
        assert_eq!(crossing.step(None, blue), blue, "and it ends on the new");
        // A palette picked with nothing changing is there at once.
        assert_eq!(crossing.step(None, None), None, "at once");
        Ok(())
    }

    #[test]
    fn a_ramp_runs_from_dark_to_light_whatever_order_was_written() -> Result<()> {
        let ramp = Ramp::new(&[[255, 255, 255], [0, 0, 255], [255, 0, 0]])
            .ok_or_else(|| anyhow!("a ramp"))?;
        assert_eq!(ramp.count(), 3, "three colours");
        assert_eq!(
            ramp.stops()[..3],
            [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
            "blue is darker than red, which is darker than white"
        );
        assert_eq!(Ramp::new(&[]), None, "no colours, no ramp");
        Ok(())
    }

    #[test]
    fn a_library_keeps_the_operators_own_after_the_built_in_ones() -> Result<()> {
        let mut library = Library::default();
        let built_in = library.all().len();
        library.save(Palette::new("Zebra", &[[0, 0, 0]])?)?;
        library.save(Palette::new("apple", &[[9, 9, 9]])?)?;
        library.save(Palette::new("ZEBRA", &[[7, 7, 7]])?)?;
        let own: Vec<&str> = library.own().iter().map(Palette::name).collect();
        assert_eq!(own, ["apple", "ZEBRA"], "sorted, the same name replaced");
        assert_eq!(library.all().len(), built_in + 2, "after the built-in ones");
        assert_eq!(
            library.save(Palette::new("ember", &[[1, 2, 3]])?),
            Err(PaletteError::BuiltIn("ember".to_string())),
            "a built-in one is not replaced"
        );
        assert!(library.remove("Ember").is_err(), "nor removed");
        library.remove("Apple")?;
        assert!(library.find("apple").is_none(), "removed by any case");
        assert_eq!(
            library.remove("apple"),
            Err(PaletteError::Missing("apple".to_string())),
            "once"
        );
        Ok(())
    }

    #[test]
    fn stepping_visits_every_palette_and_wraps() -> Result<()> {
        let library = Library::default();
        let first = library.after(None).ok_or_else(|| anyhow!("one"))?.name();
        let mut at = first.to_string();
        for _ in 1..library.all().len() {
            let next = library
                .after(Some(&at))
                .ok_or_else(|| anyhow!("a next one"))?;
            assert!(!same_name(next.name(), first), "not back at the start yet");
            at = next.name().to_string();
        }
        assert_eq!(library.after(Some(&at)), None, "past the last is none");
        let lost = library.after(Some("gone")).map(Palette::name);
        assert_eq!(lost, Some(first), "a name that is not here starts over");
        Ok(())
    }

    #[test]
    fn a_choice_is_looked_up_once_and_again_when_the_library_changes() -> Result<()> {
        let mut library = Library::default();
        let mut choice = Choice::default();
        assert_eq!(choice.resolve(&library), None, "nothing asked for");
        choice.set(Some("EMBER"));
        assert_eq!(choice.ramp(), None, "not before it is looked up");
        assert_eq!(choice.resolve(&library), None, "found");
        assert!(choice.ramp().is_some(), "with its colours");

        choice.set(Some("Mine"));
        assert_eq!(choice.resolve(&library), Some("Mine"), "missing, said");
        assert_eq!(choice.ramp(), None, "no palette is drawn");
        assert_eq!(choice.resolve(&library), None, "said once");
        assert_eq!(choice.name(), Some("Mine"), "the name is kept");

        library.save(Palette::new("Mine", &[[1, 2, 3]])?)?;
        assert_eq!(choice.resolve(&library), None, "saved since");
        assert!(choice.ramp().is_some(), "so it is found");
        library.remove("Mine")?;
        assert_eq!(choice.resolve(&library), Some("Mine"), "and lost again");
        assert_eq!(choice.ramp(), None, "a deleted palette is not drawn");
        Ok(())
    }

    #[test]
    fn a_palette_carries_over_unless_the_next_scene_says_otherwise() {
        let chosen = |name: &str| {
            let mut choice = Choice::default();
            choice.set(Some(name));
            choice
        };
        let live = chosen("Ember");

        let mut quiet = Choice::default();
        quiet.carry_from(&live);
        assert_eq!(quiet.name(), Some("Ember"), "nothing said: it carries");

        let mut preset = chosen("none");
        preset.carry_from(&live);
        assert_eq!(
            preset.name(),
            Some("Ember"),
            "a preset saved with none is neutral, like the meta values it saves"
        );

        let mut own = chosen("Ice");
        own.carry_from(&live);
        assert_eq!(own.name(), Some("Ice"), "its own wins");

        let mut cue = Choice::default();
        cue.set_by_cue("None");
        cue.carry_from(&live);
        assert_eq!(cue.name(), None, "a cue can turn it off");
        let mut after = Choice::default();
        after.carry_from(&cue);
        assert_eq!(after.name(), None, "and off stays off after it");
    }

    #[test]
    fn a_picture_of_flat_colours_gives_back_those_colours() {
        let picture = pixels(&[
            ([200, 30, 40], 500),
            ([20, 40, 160], 300),
            ([250, 240, 200], 200),
        ]);
        assert_eq!(
            extract(&picture),
            [[20, 40, 160], [200, 30, 40], [250, 240, 200]],
            "exactly, darkest first, and no more than it has"
        );
    }

    #[test]
    fn a_small_accent_is_not_lost_in_a_large_background() {
        // A dark noisy ground and 1% of vivid orange.
        let mut runs: Vec<(Rgb8, usize)> = (0..99)
            .map(|i| ([20 + i % 30, 24 + i % 20, 40], 100))
            .collect();
        runs.push(([255, 120, 0], 100));
        let colours = extract(&pixels(&runs));
        assert!(
            colours.iter().any(|c| close(*c, [255, 120, 0], 2)),
            "the accent is one of {colours:?}"
        );
    }

    #[test]
    fn extraction_is_the_same_every_time_and_bounded() {
        // A smooth spread of colours: nothing to snap to.
        let picture: Vec<u8> = (0..90_000_u32)
            .flat_map(|i| {
                let (x, y) = (i % 300, i / 300);
                [(x * 255 / 299) as u8, (y * 255 / 299) as u8, 90, 255]
            })
            .collect();
        let first = extract(&picture);
        assert_eq!(first, extract(&picture), "deterministic");
        assert_eq!(first.len(), MAX_COLOURS, "a full palette");
        assert!(
            first.windows(2).all(|w| luminance(w[0]) <= luminance(w[1])),
            "darkest first: {first:?}"
        );
    }

    #[test]
    fn a_picture_with_nothing_in_it_gives_nothing() {
        assert!(extract(&[]).is_empty(), "no pixels");
        assert!(extract(&[255, 0, 0, 0]).is_empty(), "none opaque");
        assert!(extract(&[1, 2, 3]).is_empty(), "not a whole pixel");
        assert_eq!(extract(&[9, 8, 7, 255]), [[9, 8, 7]], "one pixel is one");
    }
}
