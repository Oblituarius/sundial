//! The environment reflection Rise of Iron gear surfaces bake into their albedo.
//!
//! D1 gear surface programs, such as `80A38A95` (Gjallarhorn and Iron Gjallarhorn), sample a
//! cube map and add the reflection to the albedo they write to the G-buffer, before lighting:
//! for `80A38A95`, `refl = cube.rgb * cube.a * (row6.x + row5.x * B) * lerp(row7, row8, B) *
//! (1 - R)` with R and B the gearstack's red and blue, and `albedo += refl * (albedo * row9.x +
//! row9.y)`. A PS4 surface draw borrows a stock Shadowkeep gear program, which has no such term,
//! so chrome items (Iron Gjallarhorn) drew dark. 3,556 D1 programs sample cubes, the rows differ
//! between them, and many add more terms, so the reflection is measured rather than recognized:
//! the material's own GCN program runs on the CPU ([`crate::d1_roi::gcn::eval`]) over a lattice
//! of gearstack and albedo values, once with the cube at its mean colour and once black. The
//! difference of the albedo target is the reflection.
//!
//! Shadowkeep draws a reflection as metal: the stock gear program `81532DEA` writes metalness
//! `sat(alpha * 255 / 32)` for an undyed texel (gearstack alpha below 40/255) and takes the
//! albedo as its specular colour, so the deferred lighting reflects the scene by view. On the
//! undyed texels (the stock gearstack's alpha is the D1 dye mask, red), the albedo `d` and the
//! reflection `Δ` become albedo `d + Δ` with metalness `Δ / (d + Δ)` by luminance: the diffuse
//! part `(d + Δ)(1 - m)` stays `d` and the specular colour is the reflection. Both go to private
//! copies of the albedo plate and the stock-convention gearstack. Dyed texels keep their plates:
//! the dye supplies their metalness.
//!
//! The sharpness of the reflection is the cube level the source samples (`80A38A95` reads
//! level `3 * B`): over the cube's level count it gives a smoothness, top level 1, last 0, which
//! a metal texel takes in the gearstack's green where it is smoother than the texel's own (the
//! source's own green, its light highlight smoothness, is often near 0.25 on chrome).
use super::material::{Draw, Equipment};
use super::*;
use crate::d1_roi::gcn::eval;

/// How a source surface program discards pixels ([`Assembly::cutout`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Cutout {
    /// It never discards by its plates.
    None,
    /// It discards where gearstack blue is below this value, as a Shadowkeep cutout does.
    Blue(f32),
    /// It discards by something else, so only its own program reproduces it.
    Other,
}

/// What a source pixel program's texture slot holds.
#[derive(Clone, Copy, Debug)]
pub(super) enum Slot {
    /// A material texture.
    Texture(u32),
    /// A material cube map.
    Cube(u32),
    /// Equipment plate 0 (albedo), 1 (normal) or 2 (gearstack).
    Plate(usize),
}

/// Lattice steps of gearstack red (the dye mask), blue, green, and the albedo level.
const STEPS: [usize; 4] = [17, 17, 5, 9];
/// A reflection below this (linear, any channel, anywhere on the lattice) leaves the plate.
const VISIBLE: f32 = 1.0 / 255.0;

/// The albedo change at each lattice point (index `((r * B + b) * G + g) * T + t`), and the
/// smoothness of the cube level the source samples at each gearstack point (index
/// `(r * B + b) * G + g`, NaN where it samples no cube).
struct Lattice(Vec<[f32; 3]>, Vec<f32>);

impl Lattice {
    fn index(r: usize, b: usize, g: usize, t: usize) -> usize {
        ((r * STEPS[1] + b) * STEPS[2] + g) * STEPS[3] + t
    }

    /// The change for gearstack `stack` (red, green, blue) and linear albedo `albedo`,
    /// bilinear in red and blue, nearest in green and linear in the albedo level per channel.
    fn change(&self, stack: [f32; 3], albedo: [f32; 3]) -> [f32; 3] {
        let axis = |value: f32, steps: usize| {
            let x = value.clamp(0.0, 1.0) * (steps - 1) as f32;
            let low = (x.floor() as usize).min(steps - 2);
            (low, x - low as f32)
        };
        let (r, fr) = axis(stack[0], STEPS[0]);
        let (b, fb) = axis(stack[2], STEPS[1]);
        let g = (stack[1].clamp(0.0, 1.0) * (STEPS[2] - 1) as f32).round() as usize;
        std::array::from_fn(|c| {
            let (t, ft) = axis(albedo[c], STEPS[3]);
            let mut sum = 0.0;
            for (dr, wr) in [(0, 1.0 - fr), (1, fr)] {
                for (db, wb) in [(0, 1.0 - fb), (1, fb)] {
                    for (dt, wt) in [(0, 1.0 - ft), (1, ft)] {
                        sum += wr * wb * wt * self.0[Self::index(r + dr, b + db, g, t + dt)][c];
                    }
                }
            }
            sum
        })
    }

    /// The smoothness of the cube level the source samples for gearstack `stack`, bilinear in
    /// red and blue and nearest in green, or `None` where it samples no cube.
    fn smoothness(&self, stack: [f32; 3]) -> Option<f32> {
        let x = |value: f32, steps: usize| value.clamp(0.0, 1.0) * (steps - 1) as f32;
        let (r, b) = (x(stack[0], STEPS[0]), x(stack[2], STEPS[1]));
        let (r0, b0) = (
            (r.floor() as usize).min(STEPS[0] - 2),
            (b.floor() as usize).min(STEPS[1] - 2),
        );
        let (fr, fb) = (r - r0 as f32, b - b0 as f32);
        let g = x(stack[1], STEPS[2]).round() as usize;
        let mut sum = 0.0;
        for (dr, wr) in [(0, 1.0 - fr), (1, fr)] {
            for (db, wb) in [(0, 1.0 - fb), (1, fb)] {
                let value = *self
                    .1
                    .get(((r0 + dr) * STEPS[1] + b0 + db) * STEPS[2] + g)?;
                if value.is_nan() {
                    return None;
                }
                sum += wr * wb * value;
            }
        }
        Some(sum)
    }
}

/// The inputs of one lattice point.
struct Probe<'a> {
    rows: &'a [[f32; 4]],
    slots: &'a BTreeMap<u32, Slot>,
    means: &'a BTreeMap<u32, [f32; 4]>,
    stack: [f32; 3],
    albedo: f32,
    cube: bool,
    /// The last cube sampled and its level.
    level: std::cell::Cell<Option<(u32, f32)>>,
}

impl eval::Inputs for Probe<'_> {
    fn interpolant(&self, attribute: u8, lane: u8) -> f32 {
        // Any unit frame works: the reflection takes the cube's mean, which no direction changes.
        let k = f32::from(attribute);
        [0.3 + 0.05 * k, 0.5, 0.7 - 0.05 * k, 1.0][usize::from(lane & 3)]
    }

    fn constant(&self, slot: u8, dword: u32) -> u32 {
        let (row, lane) = ((dword / 4) as usize, (dword % 4) as usize);
        match slot {
            0 => self.rows.get(row).map_or(0, |row| row[lane].to_bits()),
            // Other buffers (view, bones, model rows) take zero.
            _ => 0,
        }
    }

    fn sample(&self, slot: u8, op: u8, address: [f32; 4]) -> [f32; 4] {
        if let Some(Slot::Cube(tag)) = self.slots.get(&u32::from(slot)) {
            // A level (36) follows the face coordinates and face; a bias (37) comes first; the
            // other samples of one lane read the top level.
            let level = match op {
                36 => address[3],
                37 => address[0],
                _ => 0.0,
            };
            self.level.set(Some((*tag, level)));
        }
        match self.slots.get(&u32::from(slot)) {
            Some(Slot::Plate(0)) => [self.albedo, self.albedo, self.albedo, 1.0],
            // A flat normal in the BC5 plate's unsigned encoding.
            Some(Slot::Plate(1)) => [0.5, 0.5, 0.0, 1.0],
            Some(Slot::Plate(_)) => [self.stack[0], self.stack[1], self.stack[2], 1.0],
            Some(Slot::Cube(tag)) if self.cube => self.means[tag],
            Some(Slot::Cube(_)) => [0.0; 4],
            Some(Slot::Texture(tag)) => self.means[tag],
            // An unbound slot reads zero.
            None => [0.0; 4],
        }
    }
}

fn linear(value: u8) -> f32 {
    let c = f32::from(value) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn encoded(value: f32) -> u8 {
    let c = value.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

fn decode_bc1(blocks: &[u8], edge: usize) -> Vec<[u8; 4]> {
    let columns = (edge / 4).max(1);
    let mut texels = vec![[0u8; 4]; edge * edge];
    for (index, block) in blocks.chunks_exact(8).enumerate() {
        let mut pixels = [0u8; 64];
        bcdec_rs::bc1(block, &mut pixels, 16);
        let (bx, by) = (index % columns * 4, index / columns * 4);
        for y in 0..4.min(edge) {
            for x in 0..4.min(edge) {
                let at = (y * 4 + x) * 4;
                texels[(by + y) * edge + bx + x] = pixels[at..at + 4].try_into().unwrap();
            }
        }
    }
    texels
}

/// A four-colour BC1 block for 16 RGB texels: endpoints at the extremes of the texels along
/// their principal axis, each texel the nearest of the four palette colours.
fn encode_bc1(texels: &[[f32; 3]; 16]) -> [u8; 8] {
    let mean: [f32; 3] = std::array::from_fn(|c| texels.iter().map(|t| t[c]).sum::<f32>() / 16.0);
    let mut covariance = [[0f32; 3]; 3];
    for t in texels {
        for i in 0..3 {
            for j in 0..3 {
                covariance[i][j] += (t[i] - mean[i]) * (t[j] - mean[j]);
            }
        }
    }
    // Start from the covariance column of the widest channel, which the principal axis never
    // leaves orthogonal (a start of (1, 1, 1) is when channels move against each other).
    let widest = (0..3)
        .max_by(|&a, &b| covariance[a][a].total_cmp(&covariance[b][b]))
        .unwrap_or(0);
    let mut axis = if covariance[widest][widest] > 1e-6 {
        covariance[widest]
    } else {
        [1.0, 1.0, 1.0]
    };
    let length = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
    axis = axis.map(|v| v / length);
    for _ in 0..8 {
        let next: [f32; 3] =
            std::array::from_fn(|i| (0..3).map(|j| covariance[i][j] * axis[j]).sum());
        let length = next.iter().map(|v| v * v).sum::<f32>().sqrt();
        if length < 1e-6 {
            break;
        }
        axis = next.map(|v| v / length);
    }
    let project = |t: &[f32; 3]| (0..3).map(|c| (t[c] - mean[c]) * axis[c]).sum::<f32>();
    let (low, high) = texels
        .iter()
        .map(project)
        .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p), h.max(p)));
    let quantize = |p: f32| -> u16 {
        let c: [f32; 3] = std::array::from_fn(|i| (mean[i] + p * axis[i]).clamp(0.0, 255.0));
        ((c[0] * 31.0 / 255.0).round() as u16) << 11
            | ((c[1] * 63.0 / 255.0).round() as u16) << 5
            | (c[2] * 31.0 / 255.0).round() as u16
    };
    let (mut e0, mut e1) = (quantize(high), quantize(low));
    if e0 < e1 {
        std::mem::swap(&mut e0, &mut e1);
    }
    let expand = |e: u16| -> [f32; 3] {
        let (r, g, b) = (e >> 11, e >> 5 & 63, e & 31);
        [
            f32::from(r << 3 | r >> 2),
            f32::from(g << 2 | g >> 4),
            f32::from(b << 3 | b >> 2),
        ]
    };
    let (p0, p1) = (expand(e0), expand(e1));
    let palette: [[f32; 3]; 4] = [
        p0,
        p1,
        std::array::from_fn(|c| (2.0 * p0[c] + p1[c]) / 3.0),
        std::array::from_fn(|c| (p0[c] + 2.0 * p1[c]) / 3.0),
    ];
    let mut indices = 0u32;
    if e0 != e1 {
        for (i, t) in texels.iter().enumerate() {
            let distance = |p: &[f32; 3]| (0..3).map(|c| (p[c] - t[c]).powi(2)).sum::<f32>();
            let nearest = (0..4)
                .min_by(|&a, &b| distance(&palette[a]).total_cmp(&distance(&palette[b])))
                .unwrap_or(0);
            indices |= (nearest as u32) << (2 * i);
        }
    }
    let mut block = [0u8; 8];
    block[..2].copy_from_slice(&e0.to_le_bytes());
    block[2..4].copy_from_slice(&e1.to_le_bytes());
    block[4..].copy_from_slice(&indices.to_le_bytes());
    block
}

/// Whether a D1 gearstack texel is dyed, as the stock-convention gearstack marks it.
fn dyed(stack: [u8; 4]) -> bool {
    stack[0] >= 128
}

/// The metal an undyed texel of linear albedo `base` with reflection `change` becomes: its
/// albedo, the specular colour of a metal, and its metalness.
fn metal(base: [f32; 3], change: [f32; 3]) -> ([f32; 3], f32) {
    let albedo: [f32; 3] = std::array::from_fn(|c| (base[c] + change[c]).clamp(0.0, 1.0));
    let luminance = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let added: [f32; 3] = std::array::from_fn(|c| (albedo[c] - base[c]).max(0.0));
    let total = luminance(albedo);
    let metalness = if total > 1e-4 {
        (luminance(added) / total).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (albedo, metalness)
}

/// BC3 alpha endpoints 0 and 32 in six-value mode: indices 0, 2, 3, 4, 5, 1 give 0, 6, 12, 19,
/// 25, 32 (metalness 0 to 1 in fifths) and index 7 gives 255, the dyed selector.
const METAL_INDICES: [u64; 6] = [0, 2, 3, 4, 5, 1];

/// One mip level of the stock-convention gearstack (BC3, `edge` texels square) with the
/// metalness of each undyed texel in alpha and, where that is smoother, the smoothness of the
/// cube level its source reflects in green. `stack` is the D1 gearstack level and `albedo` the
/// albedo plate level (`albedo_edge` square), both decoded.
fn metal_level(
    native: &[u8],
    edge: usize,
    stack: &[[u8; 4]],
    albedo: &[[u8; 4]],
    albedo_edge: usize,
    lattice: &Lattice,
) -> Vec<u8> {
    let columns = (edge / 4).max(1);
    let mut out = native.to_vec();
    for index in 0..native.len() / 16 {
        let (bx, by) = (index % columns * 4, index / columns * 4);
        let mut pixels = [0u8; 64];
        bcdec_rs::bc3(&native[index * 16..index * 16 + 16], &mut pixels, 16);
        let mut colours = [[0u32; 2]; 16];
        let (mut indices, mut any, mut smoother) = (0u64, false, false);
        for i in 0..16 {
            let (x, y) = ((bx + i % 4).min(edge - 1), (by + i / 4).min(edge - 1));
            let s = stack[y * edge + x];
            let (green, blue) = (u32::from(pixels[i * 4 + 1]), u32::from(pixels[i * 4 + 2]));
            colours[i] = [green, blue];
            let level = if dyed(s) {
                7
            } else {
                let a = albedo[(y * albedo_edge / edge) * albedo_edge + x * albedo_edge / edge];
                let base: [f32; 3] = std::array::from_fn(|c| linear(a[c]));
                let stack = [s[0], s[1], s[2]].map(|v| f32::from(v) / 255.0);
                let metalness = metal(base, lattice.change(stack, base)).1;
                // A metal takes the smoothness of the cube level the source reflects, which
                // sets how sharp its reflection is, where that is smoother than the texel's.
                if let Some(cube) = lattice.smoothness(stack) {
                    let own = green as f32 / 255.0;
                    let target = own + metalness * (cube.max(own) - own);
                    let value = ((target * 255.0).round() as u32).min(255);
                    smoother |= value > green;
                    colours[i][0] = value;
                }
                let step = (metalness * 5.0).round() as usize;
                any |= step > 0;
                METAL_INDICES[step.min(5)]
            };
            indices |= level << (3 * i);
        }
        if any {
            let block = &mut out[index * 16..index * 16 + 8];
            block[..2].copy_from_slice(&[0, 32]);
            block[2..].copy_from_slice(&indices.to_le_bytes()[..6]);
        }
        if smoother {
            out[index * 16 + 8..index * 16 + 16]
                .copy_from_slice(&super::plate::fit_green_blue(&colours));
        }
    }
    out
}

/// One mip level of the albedo plate (BC1 sRGB, `edge` texels square) with each undyed texel
/// the albedo of its metal, by the gearstack level (`stack`, `stack_edge` square).
fn bake_level(
    albedo: &[u8],
    edge: usize,
    stack: &[[u8; 4]],
    stack_edge: usize,
    lattice: &Lattice,
) -> Vec<u8> {
    let columns = (edge / 4).max(1);
    let mut out = albedo.to_vec();
    for (index, block) in albedo.chunks_exact(8).enumerate() {
        let mut pixels = [0u8; 64];
        bcdec_rs::bc1(block, &mut pixels, 16);
        let (bx, by) = (index % columns * 4, index / columns * 4);
        let mut texels = [[0f32; 3]; 16];
        let mut changed = false;
        for (i, texel) in texels.iter_mut().enumerate() {
            let (x, y) = ((bx + i % 4).min(edge - 1), (by + i / 4).min(edge - 1));
            let s = stack[(y * stack_edge / edge) * stack_edge + x * stack_edge / edge];
            let base: [f32; 3] = std::array::from_fn(|c| linear(pixels[i * 4 + c]));
            let albedo = if dyed(s) {
                base
            } else {
                let stack = [s[0], s[1], s[2]].map(|v| f32::from(v) / 255.0);
                metal(base, lattice.change(stack, base)).0
            };
            *texel = std::array::from_fn(|c| {
                let value = f32::from(encoded(albedo[c]));
                changed |= (value - f32::from(pixels[i * 4 + c])).abs() >= 1.0;
                value
            });
        }
        if changed {
            out[index * 8..index * 8 + 8].copy_from_slice(&encode_bc1(&texels));
        }
    }
    out
}

/// RGBA8 texels of a BC4 (format 80) or BC5 (83) level, as a sampler returns them: red, or red
/// and green, with blue zero and alpha one. Detail normal textures are BC5.
fn decode_bc4_bc5(data: &[u8], format: u32, width: usize, height: usize) -> Result<Vec<u8>> {
    let (block, lanes) = if format == 80 { (8, 1) } else { (16, 2) };
    let columns = width.div_ceil(4);
    ensure!(
        data.len() == columns * height.div_ceil(4) * block,
        "Compressed image size differs"
    );
    let mut rgba = vec![0u8; width * height * 4];
    for texel in rgba.chunks_exact_mut(4) {
        texel[3] = 255;
    }
    for (index, chunk) in data.chunks_exact(block).enumerate() {
        let mut pixels = [0u8; 32];
        if lanes == 1 {
            bcdec_rs::bc4(chunk, &mut pixels, 4, false);
        } else {
            bcdec_rs::bc5(chunk, &mut pixels, 8, false);
        }
        for y in 0..4 {
            for x in 0..4 {
                let (px, py) = ((index % columns) * 4 + x, (index / columns) * 4 + y);
                if px < width && py < height {
                    for lane in 0..lanes {
                        rgba[(py * width + px) * 4 + lane] = pixels[(y * 4 + x) * lanes + lane];
                    }
                }
            }
        }
    }
    Ok(rgba)
}

impl Assembly<'_> {
    /// The mean linear colour of a source texture's top level, every face of a cube, and its
    /// level count.
    fn texture_mean(&mut self, tag: u32) -> Result<([f32; 4], u8)> {
        let texture = self
            .source
            .linear_texture(tag, self.options.xg_library.as_deref())?;
        let (width, height) = (usize::from(texture.width), usize::from(texture.height));
        let (_, size) = super::super::texture::surface(texture.format, width, height)?;
        let srgb = matches!(texture.format, 29 | 72 | 75 | 78 | 99);
        let mut sum = [0f64; 4];
        let mut count = 0f64;
        for face in 0..usize::from(texture.layers) {
            let data = texture
                .bytes
                .get(face * size..(face + 1) * size)
                .context("Source texture top level is truncated")?
                .to_vec();
            let rgba = match texture.format {
                80 | 83 => decode_bc4_bc5(&data, texture.format, width, height)?,
                _ => crate::tiger::icon::decode(&crate::tiger::icon::Layer {
                    slot: 0,
                    texture: tag,
                    format: texture.format,
                    width: texture.width,
                    height: texture.height,
                    data,
                })?,
            };
            for texel in rgba.chunks_exact(4) {
                for c in 0..4 {
                    let value = if srgb && c < 3 {
                        linear(texel[c])
                    } else {
                        f32::from(texel[c]) / 255.0
                    };
                    sum[c] += f64::from(value);
                }
                count += 1.0;
            }
        }
        Ok((sum.map(|s| (s / count) as f32), texture.mips))
    }

    /// The albedo plate and stock-convention gearstack a PS4 surface draw binds in place of
    /// `equipment`'s, with the source program's environment reflection as metal, or `None`
    /// when the program adds none. A program that cannot run on the CPU keeps the plates and
    /// records why.
    pub(super) fn reflection_plate(
        &mut self,
        tag: u32,
        draw: &Draw,
        equipment: &Equipment,
    ) -> Result<Option<(String, String)>> {
        if draw.stage != 0
            || self.source.platform() != 7
            || equipment.plates[0].is_empty()
            || equipment.gear_stack.is_empty()
        {
            return Ok(None);
        }
        match self.measure_reflection(tag, draw, equipment) {
            Ok(plate) => Ok(plate),
            Err(error) => {
                crate::cancellation::check()?;
                self.evidence.push(
                    json!({"material":tag,"environment_reflection_error":format!("{error:#}")}),
                );
                Ok(None)
            }
        }
    }

    /// How a PS4 surface draw's pixel program discards pixels by its plates, run on the CPU over
    /// the gearstack (red, green, blue) and albedo levels. The Taikonaut's side lettering
    /// (`80A7268F`, program `80A070F7`) kills pixels whose gearstack blue is below a material
    /// row, so only the 曙光 glyphs draw over the helmet; the stock gear programs the draw
    /// borrowed never discard and drew the whole black square. A program that does not fold its
    /// constants reads as not discarding.
    pub(super) fn cutout(
        &mut self,
        tag: u32,
        draw: &Draw,
        equipment: &Equipment,
    ) -> Result<Cutout> {
        if draw.stage != 0 || self.source.platform() != 7 {
            return Ok(Cutout::None);
        }
        let source = self.source.read(tag)?;
        let Ok((rows, slots, _)) = self.pixel_reads(&source, draw, equipment) else {
            return Ok(Cutout::None);
        };
        let mut means = BTreeMap::new();
        for slot in slots.values() {
            if let Slot::Texture(texture) | Slot::Cube(texture) = *slot
                && !means.contains_key(&texture)
            {
                means.insert(texture, self.texture_mean(texture)?.0);
            }
        }
        let program = crate::d1_roi::gcn::pixel_program(self.source, source.u32(0x2A8)?)?;
        let kept = |stack: [f32; 3], albedo: f32| -> Result<bool> {
            let probe = Probe {
                rows: &rows,
                slots: &slots,
                means: &means,
                stack,
                albedo,
                cube: true,
                level: Default::default(),
            };
            Ok(program.run(&probe)?.is_some())
        };
        let mut any = false;
        for corner in 0..16u32 {
            let bit = |n: u32| (corner >> n & 1) as f32;
            any |= !kept([bit(0), bit(1), bit(2)], bit(3))?;
        }
        if !any {
            return Ok(Cutout::None);
        }
        // A cutout Shadowkeep draws is coverage = gearstack blue below one threshold. Each corner
        // of red, green and albedo must keep the pixel at blue 1, lose it at blue 0, and switch
        // once on a 1/64 grid of blue, at the same step.
        let mut threshold = None;
        for corner in 0..8u32 {
            let bit = |n: u32| (corner >> n & 1) as f32;
            let kept = (0..=64)
                .map(|step| kept([bit(0), bit(1), step as f32 / 64.0], bit(2)))
                .collect::<Result<Vec<_>>>()?;
            let Some(first) = kept.iter().position(|kept| *kept) else {
                return Ok(Cutout::Other);
            };
            if first == 0
                || !kept[first..].iter().all(|kept| *kept)
                || threshold.is_some_and(|t| t != first)
            {
                return Ok(Cutout::Other);
            }
            threshold = Some(first);
        }
        // The edge lies between the last lost step and the first kept one; refine it there.
        let first = threshold.context("cutout threshold")?;
        let (mut low, mut high) = ((first - 1) as f32 / 64.0, first as f32 / 64.0);
        for _ in 0..12 {
            let middle = (low + high) / 2.0;
            if kept([0.0, 0.0, middle], 0.0)? {
                high = middle;
            } else {
                low = middle;
            }
        }
        Ok(Cutout::Blue(high))
    }

    fn measure_reflection(
        &mut self,
        tag: u32,
        draw: &Draw,
        equipment: &Equipment,
    ) -> Result<Option<(String, String)>> {
        let source = self.source.read(tag)?;
        let pixel = source.u32(0x2A8)?;
        let (rows, slots, objects) = self.pixel_reads(&source, draw, equipment)?;
        if !slots.values().any(|slot| matches!(slot, Slot::Cube(_))) {
            return Ok(None);
        }
        ensure!(
            slots.values().any(|slot| matches!(slot, Slot::Plate(0)))
                && slots.values().any(|slot| matches!(slot, Slot::Plate(2))),
            "Source surface program reads no albedo or gearstack plate"
        );
        let (mut means, mut levels) = (BTreeMap::new(), BTreeMap::new());
        for slot in slots.values() {
            if let Slot::Texture(texture) | Slot::Cube(texture) = *slot
                && !means.contains_key(&texture)
            {
                let (mean, count) = self.texture_mean(texture)?;
                means.insert(texture, mean);
                levels.insert(texture, count);
            }
        }
        let program = crate::d1_roi::gcn::pixel_program(self.source, pixel)?;
        let level = |i: usize, steps: usize| i as f32 / (steps - 1) as f32;
        let mut lattice = Vec::with_capacity(STEPS.iter().product());
        let mut smoothness = Vec::with_capacity(STEPS[..3].iter().product());
        let mut peak = 0f32;
        for r in 0..STEPS[0] {
            crate::cancellation::check()?;
            for b in 0..STEPS[1] {
                for g in 0..STEPS[2] {
                    for t in 0..STEPS[3] {
                        let mut probe = Probe {
                            rows: &rows,
                            slots: &slots,
                            means: &means,
                            stack: [level(r, STEPS[0]), level(g, STEPS[2]), level(b, STEPS[1])],
                            albedo: level(t, STEPS[3]),
                            cube: true,
                            level: Default::default(),
                        };
                        let lit = program.run(&probe)?.and_then(|targets| targets[0]);
                        // The cube level as a smoothness over the cube's levels (the top level
                        // is the sharpest), once per gearstack point.
                        if t == 0 {
                            smoothness.push(probe.level.get().map_or(f32::NAN, |(cube, lod)| {
                                let last = f32::from(levels[&cube].max(2) - 1);
                                1.0 - (lod / last).clamp(0.0, 1.0)
                            }));
                        }
                        probe.cube = false;
                        let dark = program.run(&probe)?.and_then(|targets| targets[0]);
                        let change: [f32; 3] = match (lit, dark) {
                            (Some(lit), Some(dark)) => std::array::from_fn(|c| lit[c] - dark[c]),
                            _ => [0.0; 3],
                        };
                        ensure!(
                            change.iter().all(|v| v.is_finite()),
                            "Source surface program writes a non-finite albedo"
                        );
                        peak = change.iter().fold(peak, |p, v| p.max(v.abs()));
                        lattice.push(change);
                    }
                }
            }
        }
        if peak < VISIBLE {
            return Ok(None);
        }
        // Every target the source writes for an undyed, fully reflective texel by gearstack
        // green, which shows how the source draws its smoothness.
        let mut targets = Vec::new();
        for g in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let probe = Probe {
                rows: &rows,
                slots: &slots,
                means: &means,
                stack: [0.0, g, 1.0],
                albedo: 0.25,
                cube: true,
                level: Default::default(),
            };
            targets.push(json!({"green":g,"targets":program.run(&probe)?}));
        }
        let lattice = Lattice(lattice, smoothness);
        let (albedo, albedo_edge) = self
            .plate_blocks
            .get(&equipment.plates[0])
            .cloned()
            .context("Source albedo plate blocks are not retained")?;
        let (stack, stack_edge) = self
            .plate_blocks
            .get(&equipment.plates[2])
            .cloned()
            .context("Source gearstack plate blocks are not retained")?;
        // One plate pair per albedo plate, gearstack and reflection.
        let mut hash = 0xCBF29CE484222325u64;
        for byte in equipment.plates[0]
            .bytes()
            .chain(equipment.plates[2].bytes())
            .chain(
                lattice
                    .0
                    .iter()
                    .flatten()
                    .chain(&lattice.1)
                    .flat_map(|v| ((v * 4096.0).round() as i32).to_le_bytes()),
            )
        {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001B3);
        }
        let symbol = format!("{}-metal-{hash:016X}", equipment.plates[0]);
        let stack_symbol = format!("{}-metal-{hash:016X}", equipment.gear_stack);
        if !self.symbols.contains(&symbol) {
            let native = super::plate::native_gear_stack(&stack)?;
            let (mut bytes, mut stack_bytes) = (Vec::new(), Vec::new());
            let (mut from, mut stack_from, mut native_from) = (0, 0, 0);
            for level in 0..5 {
                crate::cancellation::check()?;
                let (edge, other) = ((albedo_edge >> level).max(4), (stack_edge >> level).max(4));
                let size = (edge / 4).pow(2) * 8;
                let stack_size = (other / 4).pow(2) * 8;
                let stack_level = decode_bc1(
                    stack
                        .get(stack_from..stack_from + stack_size)
                        .context("Source gearstack plate level is truncated")?,
                    other,
                );
                let albedo_level = albedo
                    .get(from..from + size)
                    .context("Source albedo plate level is truncated")?;
                bytes.extend(bake_level(
                    albedo_level,
                    edge,
                    &stack_level,
                    other,
                    &lattice,
                ));
                stack_bytes.extend(metal_level(
                    native
                        .get(native_from..native_from + stack_size * 2)
                        .context("Stock-convention gearstack level is truncated")?,
                    other,
                    &stack_level,
                    &decode_bc1(albedo_level, edge),
                    edge,
                    &lattice,
                ));
                from += size;
                stack_from += stack_size;
                native_from += stack_size * 2;
            }
            for (name, format, edge, bytes) in [
                (&symbol, 72, albedo_edge, bytes),
                (&stack_symbol, 77, stack_edge, stack_bytes),
            ] {
                self.texture_bytes(
                    name,
                    super::super::texture::Texture {
                        format,
                        width: edge as u16,
                        height: edge as u16,
                        depth: 1,
                        layers: 1,
                        mips: 5,
                        bytes,
                    },
                )?;
            }
        }
        self.evidence.push(json!({"material":tag,"pixel":pixel,"environment_reflection":{
            "plate":symbol,"gear_stack":stack_symbol,"source_plate":equipment.plates[0],"peak":peak,"undyed_targets":targets,"chrome_smoothness":lattice.smoothness([0.0, 0.5, 1.0]),"object_inputs_at_zero":objects,
            "cube_means":means.iter().filter(|(t, _)| slots.values().any(|s| matches!(s, Slot::Cube(c) if c == *t))).collect::<BTreeMap<_, _>>()}}));
        self.approximations.insert(
            "PS4 gear surfaces draw the environment reflection their source program bakes into the albedo, measured with the cube map's mean colour, as Shadowkeep metal on undyed texels: private albedo and gearstack plates hold its colour and metalness".to_owned(),
        );
        if objects > 0 {
            self.approximations.insert(
                "PS4 environment reflections are measured with the material's object inputs (runtime channels) at zero".to_owned(),
            );
        }
        Ok(Some((symbol, stack_symbol)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bc1_round_trip_keeps_a_gradient() {
        let texels: [[f32; 3]; 16] =
            std::array::from_fn(|i| [i as f32 * 16.0, 255.0 - i as f32 * 16.0, 128.0]);
        let block = encode_bc1(&texels);
        let mut pixels = [0u8; 64];
        bcdec_rs::bc1(&block, &mut pixels, 16);
        // Four colours across a 240 span: within a sixth of it plus quantization, and the
        // extremes on the endpoints.
        for (i, texel) in texels.iter().enumerate() {
            let limit = if i == 0 || i == 15 { 8.0 } else { 44.0 };
            for c in 0..3 {
                assert!(
                    (f32::from(pixels[i * 4 + c]) - texel[c]).abs() <= limit,
                    "texel {i} lane {c}: {} vs {}",
                    pixels[i * 4 + c],
                    texel[c]
                );
            }
        }
    }

    #[test]
    fn reflection_becomes_metal_that_keeps_the_diffuse_part() {
        let (albedo, metalness) = metal([0.1; 3], [0.3; 3]);
        assert!((albedo[0] - 0.4).abs() < 1e-6 && (metalness - 0.75).abs() < 1e-5);
        // Diffuse (1 - m) * albedo is the source albedo.
        assert!(((1.0 - metalness) * albedo[0] - 0.1).abs() < 1e-5);
        assert_eq!(metal([0.5; 3], [0.0; 3]).1, 0.0);
        // A bright reflection on a dark texel is nearly all metal.
        assert!(metal([0.02; 3], [1.4; 3]).1 > 0.95);
    }

    #[test]
    fn metal_level_writes_metalness_into_undyed_alpha() {
        // One D1 block: texel 0 dyed (red 1), the others undyed (red 0), blue 1.
        let d1 = [0x1F, 0xF8, 0x1F, 0x00, 0x54, 0x55, 0x55, 0x55];
        let stack = decode_bc1(&d1, 4);
        let native = super::super::plate::native_gear_stack(&d1).unwrap();
        let albedo = vec![[5u8, 5, 5, 255]; 16];
        let lattice = Lattice(
            vec![[1.0; 3]; STEPS.iter().product()],
            vec![f32::NAN; STEPS[..3].iter().product()],
        );
        let out = metal_level(&native, 4, &stack, &albedo, 4, &lattice);
        let mut pixels = [0u8; 64];
        bcdec_rs::bc3(&out, &mut pixels, 16);
        assert_eq!(pixels[3], 255, "the dyed texel keeps its selector");
        for i in 1..16 {
            // Stock metalness sat(alpha * 255 / 32 / 255) is one.
            assert_eq!(pixels[i * 4 + 3], 32, "texel {i}");
        }
        // Colour (occlusion, smoothness, decal coverage) is the stock conversion's.
        assert_eq!(out[8..], native[8..]);
    }

    #[test]
    fn metal_takes_the_smoothness_of_the_reflected_cube_level() {
        // Every texel undyed (red 0), green 0.25, blue 1.
        let d1 = [0x5F, 0x02, 0x5F, 0x02, 0, 0, 0, 0];
        let stack = decode_bc1(&d1, 4);
        let native = super::super::plate::native_gear_stack(&d1).unwrap();
        let albedo = vec![[5u8, 5, 5, 255]; 16];
        let lattice = Lattice(
            vec![[1.0; 3]; STEPS.iter().product()],
            vec![0.8; STEPS[..3].iter().product()],
        );
        let out = metal_level(&native, 4, &stack, &albedo, 4, &lattice);
        let (mut before, mut after) = ([0u8; 64], [0u8; 64]);
        bcdec_rs::bc3(&native, &mut before, 16);
        bcdec_rs::bc3(&out, &mut after, 16);
        for i in 0..16 {
            assert!(before[i * 4 + 1] < 80, "source green {}", before[i * 4 + 1]);
            // Nearly all metal: the cube level's smoothness, 0.8, within quantization.
            assert!(
                after[i * 4 + 1].abs_diff(204) <= 8,
                "texel {i}: {}",
                after[i * 4 + 1]
            );
            assert!(
                after[i * 4 + 2].abs_diff(before[i * 4 + 2]) <= 8,
                "texel {i} coverage"
            );
        }
    }

    #[test]
    fn lattice_interpolates_red_and_blue() {
        let mut points = vec![[0f32; 3]; STEPS.iter().product()];
        for r in 0..STEPS[0] {
            for b in 0..STEPS[1] {
                for g in 0..STEPS[2] {
                    for t in 0..STEPS[3] {
                        let v = (1.0 - r as f32 / 16.0) * (b as f32 / 16.0);
                        points[Lattice::index(r, b, g, t)] = [v; 3];
                    }
                }
            }
        }
        let change = Lattice(points, Vec::new()).change([0.25, 0.0, 0.5], [0.3; 3]);
        assert!((change[0] - 0.75 * 0.5).abs() < 1e-5);
    }
}
