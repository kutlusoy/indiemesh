//! A small QR code encoder for the own address (IM-Clients: simple mode).
//! Byte mode, error correction level L, versions 1 to 6 (up to 134 octets):
//! enough for an `indiemesh:` link, so no library is needed on any platform.

const EC: [(usize, usize, usize); 6] = [
    // (data codewords per block, ec codewords per block, blocks)
    (19, 7, 1),
    (34, 10, 1),
    (55, 15, 1),
    (80, 20, 1),
    (108, 26, 1),
    (68, 18, 2),
];
const ALIGN: [usize; 6] = [0, 18, 22, 26, 30, 34];

/// Largest image `decode` looks at (a 4 megapixel camera frame).
const MAX_PIXELS: usize = 4_000_000;

/// The text of the first QR code in a grey image: one octet per pixel, row
/// after row. For the camera of the Add screen; `None` when there is no
/// readable code.
pub fn decode(width: usize, height: usize, luma: &[u8]) -> Option<String> {
    let pixels = width.checked_mul(height)?;
    if width < 21 || height < 21 || pixels > MAX_PIXELS || luma.len() != pixels {
        return None;
    }
    let mut image =
        rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| luma[y * width + x]);
    image
        .detect_grids()
        .into_iter()
        .find_map(|grid| grid.decode().ok().map(|(_, text)| text))
}

pub struct Code {
    pub size: usize,
    modules: Vec<bool>,
}

impl Code {
    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }
}

/// `None` when the text does not fit version 6.
pub fn encode(text: &[u8]) -> Option<Code> {
    let version = (1..=6).find(|v| {
        let (data, _, blocks) = EC[v - 1];
        text.len() + 2 <= data * blocks
    })?;
    let (data_per, ec_per, blocks) = EC[version - 1];
    let total_data = data_per * blocks;
    let mut bits: Vec<bool> = Vec::new();
    let mut push = |value: usize, count: usize| {
        for i in (0..count).rev() {
            bits.push(value >> i & 1 == 1);
        }
    };
    push(0b0100, 4);
    push(text.len(), 8);
    for b in text {
        push(usize::from(*b), 8);
    }
    let room = total_data * 8 - bits.len();
    bits.extend(std::iter::repeat_n(false, room.min(4)));
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut data: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0u8, |a, b| a << 1 | u8::from(*b)))
        .collect();
    let mut pad = [0xECu8, 0x11].into_iter().cycle();
    while data.len() < total_data {
        data.extend(pad.next());
    }
    // Reed-Solomon per block, then interleave.
    let generator = generator(ec_per);
    let mut data_blocks = Vec::new();
    let mut ec_blocks = Vec::new();
    for chunk in data.chunks(data_per) {
        ec_blocks.push(remainder(chunk, &generator));
        data_blocks.push(chunk.to_vec());
    }
    let mut stream: Vec<u8> = Vec::new();
    for i in 0..data_per {
        for block in &data_blocks {
            stream.push(block[i]);
        }
    }
    for i in 0..ec_per {
        for block in &ec_blocks {
            stream.push(block[i]);
        }
    }
    let size = 17 + 4 * version;
    let mut grid = Grid::new(size, version);
    grid.place(&stream);
    let (mask, modules) = (0..8)
        .map(|m| (m, grid.masked(m)))
        .min_by_key(|(_, g)| penalty(g, size))?;
    let mut modules = modules;
    grid.format(&mut modules, mask);
    Some(Code { size, modules })
}

fn mul(a: u8, b: u8) -> u8 {
    let mut r = 0u16;
    for i in 0..8 {
        if b >> i & 1 == 1 {
            r ^= u16::from(a) << i;
        }
    }
    for i in (8..16).rev() {
        if r >> i & 1 == 1 {
            r ^= 0x11D << (i - 8);
        }
    }
    r as u8
}

fn generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; poly.len() + 1];
        for (i, c) in poly.iter().enumerate() {
            next[i] ^= *c;
            next[i + 1] ^= mul(*c, root);
        }
        poly = next;
        root = mul(root, 2);
    }
    poly
}

fn remainder(data: &[u8], generator: &[u8]) -> Vec<u8> {
    let degree = generator.len() - 1;
    let mut rest = vec![0u8; degree];
    for b in data {
        let factor = b ^ rest[0];
        rest.rotate_left(1);
        rest[degree - 1] = 0;
        for (r, g) in rest.iter_mut().zip(&generator[1..]) {
            *r ^= mul(*g, factor);
        }
    }
    rest
}

struct Grid {
    size: usize,
    /// Function patterns: never data, never masked.
    fixed: Vec<bool>,
    base: Vec<bool>,
    data: Vec<bool>,
}

impl Grid {
    fn new(size: usize, version: usize) -> Self {
        let mut g = Self {
            size,
            fixed: vec![false; size * size],
            base: vec![false; size * size],
            data: vec![false; size * size],
        };
        for (cx, cy) in [(0i32, 0i32), (size as i32 - 7, 0), (0, size as i32 - 7)] {
            for dy in -1i32..=7 {
                for dx in -1i32..=7 {
                    let (x, y) = (cx + dx, cy + dy);
                    if x < 0 || y < 0 || x >= size as i32 || y >= size as i32 {
                        continue;
                    }
                    let inside = (0..=6).contains(&dx) && (0..=6).contains(&dy);
                    let edge = dx == 0 || dx == 6 || dy == 0 || dy == 6;
                    let core = (2..=4).contains(&dx) && (2..=4).contains(&dy);
                    g.set(x as usize, y as usize, inside && (edge || core));
                }
            }
        }
        for i in 8..size - 8 {
            g.set(i, 6, i % 2 == 0);
            g.set(6, i, i % 2 == 0);
        }
        if version >= 2 {
            let c = ALIGN[version - 1];
            for dy in 0..5 {
                for dx in 0..5 {
                    let edge = dx == 0 || dx == 4 || dy == 0 || dy == 4;
                    g.set(c - 2 + dx, c - 2 + dy, edge || (dx == 2 && dy == 2));
                }
            }
        }
        // Reserved format areas and the dark module.
        for i in 0..9 {
            g.reserve(i, 8);
            g.reserve(8, i);
        }
        for i in 0..8 {
            g.reserve(size - 1 - i, 8);
            g.reserve(8, size - 1 - i);
        }
        g.set(8, size - 8, true);
        g
    }

    fn set(&mut self, x: usize, y: usize, dark: bool) {
        self.fixed[y * self.size + x] = true;
        self.base[y * self.size + x] = dark;
    }

    fn reserve(&mut self, x: usize, y: usize) {
        self.fixed[y * self.size + x] = true;
    }

    fn place(&mut self, stream: &[u8]) {
        let size = self.size;
        let mut bit = 0;
        let mut x = size as i32 - 1;
        let mut up = true;
        while x > 0 {
            if x == 6 {
                x -= 1;
            }
            for step in 0..size {
                let y = if up { size - 1 - step } else { step };
                for dx in 0..2 {
                    let xx = x as usize - dx;
                    if self.fixed[y * size + xx] {
                        continue;
                    }
                    let dark = stream
                        .get(bit / 8)
                        .is_some_and(|byte| byte >> (7 - bit % 8) & 1 == 1);
                    self.data[y * size + xx] = dark;
                    bit += 1;
                }
            }
            up = !up;
            x -= 2;
        }
    }

    fn masked(&self, mask: usize) -> Vec<bool> {
        let size = self.size;
        (0..size * size)
            .map(|i| {
                if self.fixed[i] {
                    return self.base[i];
                }
                let (x, y) = (i % size, i / size);
                let flip = match mask {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (y / 2 + x / 3) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                };
                self.data[i] ^ flip
            })
            .collect()
    }

    /// Level L is `01`; BCH(15,5) and the fixed mask `101010000010010`.
    fn format(&self, modules: &mut [bool], mask: usize) {
        let data = (0b01 << 3 | mask) as u32;
        let mut rem = data;
        for _ in 0..10 {
            rem = (rem << 1) ^ ((rem >> 9) * 0x537);
        }
        let bits = (data << 10 | rem) ^ 0x5412;
        let size = self.size;
        let bit = |i: usize| bits >> i & 1 == 1;
        for i in 0..6 {
            modules[i * size + 8] = bit(i);
        }
        modules[7 * size + 8] = bit(6);
        modules[8 * size + 8] = bit(7);
        modules[8 * size + 7] = bit(8);
        for i in 9..15 {
            modules[8 * size + 14 - i] = bit(i);
        }
        for i in 0..8 {
            modules[8 * size + size - 1 - i] = bit(i);
        }
        for i in 8..15 {
            modules[(size - 15 + i) * size + 8] = bit(i);
        }
        modules[(size - 8) * size + 8] = true;
    }
}

/// Runs of five or more and 2x2 blocks: enough to pick a sound mask.
fn penalty(m: &[bool], size: usize) -> usize {
    let mut p = 0;
    for line in 0..size {
        for horizontal in [true, false] {
            let at = |i: usize| {
                if horizontal {
                    m[line * size + i]
                } else {
                    m[i * size + line]
                }
            };
            let mut run = 1;
            for i in 1..size {
                if at(i) == at(i - 1) {
                    run += 1;
                    if run == 5 {
                        p += 3;
                    } else if run > 5 {
                        p += 1;
                    }
                } else {
                    run = 1;
                }
            }
        }
    }
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = m[y * size + x];
            if c == m[y * size + x + 1]
                && c == m[(y + 1) * size + x]
                && c == m[(y + 1) * size + x + 1]
            {
                p += 3;
            }
        }
    }
    p
}

#[cfg(test)]
mod tests;
