//! Object selection bounds from installed classic COF and DCC headers.
//!
//! # Classic selection rules
//!
//! D2R parity is unconfirmed. For objects without `IsDoor` or `CollisionSubst`, apply two tests.
//!
//! 1. Expand the mode's COF bounds (`xmin`, `xmax`, `ymin`, `ymax`) by 16 classic pixels on every side
//!    around the unit's screen point. The click must lie inside this box.
//! 2. When objects.txt `TotalPieces` is at least 2, the click must also hit a piece. Each cell starts at its
//!    x offset and extends upward from its bottom row (y offset). Expand by 12 pixels on every side and
//!    centre the result in a box of at least 32 x 32.
//!
//! So the class-429 Harrogath waypoint (token `yy`, 2 pieces TR and S1) is picked on its own sprite. The stone
//! platform around it is not an object piece (classic: floor tiles; HD: the town environment model
//! `waypoint01_01`), so the original rule does not make a platform press select the waypoint.
//!
//! # Host approximations (labelled)
//!
//! - The piece box is the union over all frames of direction 0: the live animation frame is not modelled (the
//!   object mode feed 0x0E is not decoded either). Objects draw direction 0 here.
//! - The pieces' boxes are joined into one rectangle, because the shared pick takes one rectangle per candidate.
//! - The cell style is `lit`, the only one installed for the waypoint tokens.
//!
//! # Formats (public documentation)
//!
//! - COF: 28-byte header (layers, frames, directions, version, 4 unknown bytes, then `i32` xmin, xmax, ymin, ymax),
//!   then 9 bytes per layer (component, shadow, selectable, transparency, draw effect, weapon class).
//! - DCC: signature 0x74, version, directions, `u32` frames per direction, tag, final size, then `u32` direction
//!   offsets. A direction starts with an LSB-first bit stream: 32 bits coded size, 2 bits compression, seven 4-bit
//!   width codes, then per frame: variable0, width, height, signed x offset, signed y offset, optional bytes, coded
//!   bytes, bottom-up flag (Paul Siramy's DCC notes).

/// Composite codes by COF component index.
const COMPONENTS: [&str; 16] = ["hd", "tr", "lg", "ra", "la", "rh", "lh", "sh", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8"];
/// Object mode codes by mode index (objects.txt `Mode0..7`).
const OBJECT_MODES: [&str; 8] = ["nu", "op", "on", "s1", "s2", "s3", "s4", "s5"];
/// Margin around the COF box in classic pixels.
const COF_MARGIN: i32 = 16;
/// Margin around a cell box and its minimum extent.
const CELL_MARGIN: i32 = 12;
const CELL_MIN: i32 = 32;

/// A box in classic pixels around the unit's screen point: x right, y down, inclusive bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicBox {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ClassicBox {
    fn union(self, o: Self) -> Self {
        Self { left: self.left.min(o.left), top: self.top.min(o.top), right: self.right.max(o.right), bottom: self.bottom.max(o.bottom) }
    }
    fn intersect(self, o: Self) -> Option<Self> {
        let b = Self { left: self.left.max(o.left), top: self.top.max(o.top), right: self.right.min(o.right), bottom: self.bottom.min(o.bottom) };
        (b.left <= b.right && b.top <= b.bottom).then_some(b)
    }
    fn grown(self, by: i32) -> Self {
        Self { left: self.left - by, top: self.top - by, right: self.right + by, bottom: self.bottom + by }
    }
    /// Grow by 12 pixels per side and centre in a box of at least 32 x 32.
    fn cell_select(self) -> Self {
        let mut b = self.grown(CELL_MARGIN);
        let w = b.right - b.left;
        if w < CELL_MIN {
            let pad = (CELL_MIN - w) >> 1;
            b.left -= pad;
            b.right += pad;
        }
        let h = b.bottom - b.top;
        if h < CELL_MIN {
            let pad = (CELL_MIN - h) >> 1;
            b.top -= pad;
            b.bottom += pad;
        }
        b
    }
}

/// The COF header box and its layers (component index, selectable flag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cof {
    pub bounds: ClassicBox,
    pub layers: Vec<u8>,
}

pub fn parse_cof(d: &[u8]) -> Option<Cof> {
    let i = |o: usize| Some(i32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?));
    let layers = usize::from(*d.first()?);
    let (xmin, xmax, ymin, ymax) = (i(8)?, i(12)?, i(16)?, i(20)?);
    let comps = (0..layers).map(|l| d.get(28 + 9 * l).copied()).collect::<Option<Vec<_>>>()?;
    Some(Cof { bounds: ClassicBox { left: xmin, top: ymin, right: xmax, bottom: ymax }, layers: comps })
}

struct Bits<'a> {
    d: &'a [u8],
    p: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u32;
        for i in 0..n {
            let b = (self.d.get(self.p >> 3)? >> (self.p & 7)) & 1;
            v |= u32::from(b) << i;
            self.p += 1;
        }
        Some(v)
    }
    fn signed(&mut self, n: u32) -> Option<i32> {
        let v = self.read(n)?;
        Some(if n > 0 && n < 32 && v & (1 << (n - 1)) != 0 { v as i32 - (1i32 << n) } else { v as i32 })
    }
}

const WIDTHS: [u32; 16] = [0, 1, 2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 26, 28, 30, 32];

/// The union of direction 0's frame boxes (classic pixels, y down).
pub fn dcc_direction0_box(d: &[u8]) -> Option<ClassicBox> {
    if *d.first()? != 0x74 || *d.get(2)? == 0 {
        return None;
    }
    let frames = u32::from_le_bytes(d.get(3..7)?.try_into().ok()?);
    let dir0 = u32::from_le_bytes(d.get(15..19)?.try_into().ok()?) as usize;
    let mut b = Bits { d, p: dir0 * 8 };
    b.read(32)?;
    b.read(2)?;
    let mut w = [0u32; 7];
    for x in &mut w {
        *x = WIDTHS[b.read(4)? as usize];
    }
    let mut out: Option<ClassicBox> = None;
    for _ in 0..frames.min(256) {
        b.read(w[0])?;
        let width = b.read(w[1])? as i32;
        let height = b.read(w[2])? as i32;
        let x = b.signed(w[3])?;
        let y = b.signed(w[4])?;
        b.read(w[5])?;
        b.read(w[6])?;
        let up = b.read(1)? != 0;
        if width == 0 || height == 0 {
            continue;
        }
        let (top, bottom) = if up { (y, y + height - 1) } else { (y - height + 1, y) };
        let f = ClassicBox { left: x, top, right: x + width - 1, bottom };
        out = Some(out.map_or(f, |o| o.union(f)));
    }
    out
}

/// The installed classic files of one object mode: the COF, then each layer's DCC.
pub fn classic_paths(token: &str, mode: u8) -> Option<(String, impl Fn(u8) -> Option<String>)> {
    let t = token.to_ascii_lowercase();
    let m = *OBJECT_MODES.get(usize::from(mode))?;
    let cof = format!("data/global/objects/{t}/cof/{t}{m}hth.cof");
    Some((cof, move |c: u8| COMPONENTS.get(usize::from(c)).map(|k| format!("data/global/objects/{t}/{k}/{t}{k}lit{m}hth.dcc"))))
}

/// The selection box (module rule) from the COF and the per-layer DCC bytes. `None` when no piece box exists.
pub fn select_box(cof: &Cof, pieces: &[Option<ClassicBox>]) -> Option<ClassicBox> {
    let gate = cof.bounds.grown(COF_MARGIN);
    let joined = pieces.iter().flatten().map(|b| b.cell_select()).reduce(ClassicBox::union)?;
    joined.intersect(gate)
}

/// Read the installed classic files of `token` in `mode` through `read` and build the selection box.
pub fn load_select_box(token: &str, mode: u8, read: impl Fn(&str) -> Option<Vec<u8>>) -> Option<ClassicBox> {
    let (cof_path, dcc) = classic_paths(token, mode)?;
    let cof = parse_cof(&read(&cof_path)?)?;
    let pieces: Vec<_> = cof.layers.iter().map(|&c| dcc(c).and_then(|p| read(&p)).and_then(|d| dcc_direction0_box(&d))).collect();
    select_box(&cof, &pieces)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DCC with one direction and the given frames (width, height, x, y), every field coded in 8 bits.
    fn dcc(frames: &[(u32, u32, i32, i32)]) -> Vec<u8> {
        let mut bits: Vec<bool> = Vec::new();
        let mut put = |v: u32, n: u32, bits: &mut Vec<bool>| (0..n).for_each(|i| bits.push(v >> i & 1 != 0));
        put(0, 32, &mut bits);
        put(0, 2, &mut bits);
        for _ in 0..7 {
            put(5, 4, &mut bits); // width code 5 = 8 bits
        }
        for &(w, h, x, y) in frames {
            put(0, 8, &mut bits);
            put(w, 8, &mut bits);
            put(h, 8, &mut bits);
            put(x as u32 & 0xff, 8, &mut bits);
            put(y as u32 & 0xff, 8, &mut bits);
            put(0, 8, &mut bits);
            put(0, 8, &mut bits);
            put(0, 1, &mut bits);
        }
        let mut d = vec![0x74, 6, 1];
        d.extend((frames.len() as u32).to_le_bytes());
        d.extend(1u32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend(19u32.to_le_bytes());
        let mut bytes = vec![0u8; bits.len().div_ceil(8)];
        for (i, b) in bits.iter().enumerate() {
            if *b {
                bytes[i >> 3] |= 1 << (i & 7);
            }
        }
        d.extend(bytes);
        d
    }

    #[test]
    fn a_dcc_direction_box_is_the_union_of_its_frames() {
        let d = dcc(&[(98, 66, -52, 29), (40, 10, -60, -27)]);
        assert_eq!(dcc_direction0_box(&d), Some(ClassicBox { left: -60, top: -36, right: 45, bottom: 29 }));
    }

    #[test]
    fn the_select_box_pads_each_piece_and_keeps_inside_the_cof_gate() {
        // The installed class-429 Opened values: COF (-58, 48, -135, 29); TR union (-52,-36)..(45,29); S1 union
        // (-58,-62)..(47,11) (read locally on 2026-12-04; no asset in the repository).
        let cof = Cof { bounds: ClassicBox { left: -58, top: -135, right: 48, bottom: 29 }, layers: vec![1, 8] };
        let tr = ClassicBox { left: -52, top: -36, right: 45, bottom: 29 };
        let s1 = ClassicBox { left: -58, top: -62, right: 47, bottom: 11 };
        let b = select_box(&cof, &[Some(tr), Some(s1)]).unwrap();
        assert_eq!(b, ClassicBox { left: -70, top: -74, right: 59, bottom: 41 });
        // A small cell is centred on 32 x 32.
        let tiny = ClassicBox { left: 0, top: 0, right: 2, bottom: 2 }.cell_select();
        assert_eq!((tiny.right - tiny.left, tiny.bottom - tiny.top), (32, 32));
    }

    #[test]
    fn classic_paths_follow_token_component_and_mode() {
        let (cof, dcc) = classic_paths("YY", 2).unwrap();
        assert_eq!(cof, "data/global/objects/yy/cof/yyonhth.cof");
        assert_eq!(dcc(1).unwrap(), "data/global/objects/yy/tr/yytrlitonhth.dcc");
        assert_eq!(dcc(8).unwrap(), "data/global/objects/yy/s1/yys1litonhth.dcc");
    }
}
