//! A private Havok shape for a cone query that no stock cone matches.
//!
//! Shadowkeep's cone query (`808092AB`, type 4) names a baked Havok packfile at `+28` (file type
//! 26, subtype 7, no reference class): an hk_2012 `hkpConvexVerticesShape` of 25 vertices in seven
//! transposed blocks and 25 planes, without connectivity. The stock cones of every examined size
//! share one layout. The shape's local x is the distance from the cone apex less the start:
//!
//! | Ring | Points | x | Radius |
//! | --- | --- | --- | --- |
//! | back | 8, 45° apart | 0 | start · tan θ |
//! | front | 8 | end · cos θ − start | end · sin θ |
//! | cap | 8 | end · cos θ/2 − start | end · sin θ/2 |
//! | tip | 1 | end − start | 0 |
//!
//! The faces are eight side quads, eight cap quads, eight tip triangles and the back plane. A
//! private shape is the template `80BC8408` (Phoenix Uppercut's 1, 3.5, 17°, from Shadowkeep's
//! Adaptive uppercut `81A6B5EF`) with every vertex moved to the same role and point at the source
//! dimensions, each plane recomputed on the template face's vertices, and the bounds measured.
//! Rebuilt this way, `80BC8408` itself and stock cone `80EF586E` (2, 12, 20°) come back within
//! 3e-4 of their stock values: Shadowkeep's own trigonometry is slightly off (its 45° points sit
//! at 0.70698). `tools/python/sk/skcone.py` is the same generator for inspection.
//!
//! The word at `+2C` is not a tag any installed package holds. Its role is not known, so each
//! private shape takes its own value ([`name`]).
use super::*;
use crate::d1_roi::dependency;

/// The stock template and its dimensions.
pub(crate) const TEMPLATE: u32 = 0x80BC8408;
const TEMPLATE_DIMENSIONS: [f64; 3] = [1.0, 3.5, 17.0];
/// The pseudo class private shapes carry in a typed closure: Havok packfiles have no reference
/// class. It maps to [`TEMPLATE`].
pub(crate) const CLASS: u32 = 0x0000_1A07;

const SIZE: usize = 0x4C0;
/// The packfile's data section, the shape object and its arrays within it.
const DATA: usize = 0x140;
const VERTICES: usize = DATA + 0x80;
const PLANES: usize = DATA + 0x1D0;
const COUNT: usize = 25;
const BLOCKS: usize = 7;

/// The private symbol of the shape for `dimensions` (start, end, half-angle in degrees).
pub(crate) fn symbol(dimensions: [f32; 3]) -> String {
    format!(
        "d1-cone-{:08X}-{:08X}-{:08X}",
        dimensions[0].to_bits(),
        dimensions[1].to_bits(),
        dimensions[2].to_bits()
    )
}

/// The `+2C` word of a private shape: the FNV-1a hash of its symbol, in the high range the
/// stock words use (`8242E9D0`..`8251A7E8`) but past every installed package.
pub(crate) fn name(dimensions: [f32; 3]) -> u32 {
    let hash = symbol(dimensions).bytes().fold(0x811C_9DC5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    0x82F0_0000 | (hash & 0x000F_FFFF)
}

/// Whether a private shape can stand for these source cone dimensions: a plain cone with a start
/// before its end and an angle below a right angle. The three further words stay zero.
pub(crate) fn supported(dimensions: &[f32; 6]) -> bool {
    let [start, end, angle, a, b, c] = *dimensions;
    start > 0.0
        && end > start
        && angle > 0.0
        && angle < 90.0
        && [a, b, c].iter().all(|v| v.to_bits() == 0)
}

fn point(role: (u8, u8), [start, end, angle]: [f64; 3]) -> [f64; 3] {
    let theta = angle.to_radians();
    let phi = (45.0 * f64::from(role.1)).to_radians();
    let (x, r) = match role.0 {
        0 => (0.0, start * theta.tan()),
        1 => (end * theta.cos() - start, end * theta.sin()),
        2 => (end * (theta / 2.0).cos() - start, end * (theta / 2.0).sin()),
        _ => return [end - start, 0.0, 0.0],
    };
    [x, r * phi.cos(), r * phi.sin()]
}

fn vertices(p: &Payload) -> Result<Vec<[f64; 3]>> {
    let mut out = Vec::with_capacity(BLOCKS * 4);
    for block in 0..BLOCKS {
        let at = VERTICES + block * 48;
        for lane in 0..4 {
            out.push([
                f64::from(p.f32(at + lane * 4)?),
                f64::from(p.f32(at + 16 + lane * 4)?),
                f64::from(p.f32(at + 32 + lane * 4)?),
            ]);
        }
    }
    out.truncate(COUNT);
    Ok(out)
}

/// Each template vertex's ring (0 back, 1 front, 2 cap, 3 tip) and azimuth step.
fn roles(vertices: &[[f64; 3]]) -> Result<Vec<(u8, u8)>> {
    let [_, end, angle] = TEMPLATE_DIMENSIONS;
    let front = end * angle.to_radians().sin();
    let roles = vertices
        .iter()
        .map(|&[x, y, z]| {
            let r = y.hypot(z);
            if r < 1e-6 {
                return (3, 0);
            }
            let step = ((z.atan2(y).to_degrees() / 45.0).round() as i32).rem_euclid(8) as u8;
            let ring = if x.abs() < 1e-6 {
                0
            } else if (r - front).abs() < 1e-3 {
                1
            } else {
                2
            };
            (ring, step)
        })
        .collect::<Vec<_>>();
    let mut seen = roles.clone();
    seen.sort_unstable();
    seen.dedup();
    ensure!(
        seen.len() == COUNT && (0..3).all(|ring| roles.iter().filter(|r| r.0 == ring).count() == 8),
        "Stock cone shape vertices differ from the known cone"
    );
    Ok(roles)
}

/// The template vertices on each template plane.
fn faces(p: &Payload, vertices: &[[f64; 3]]) -> Result<Vec<Vec<usize>>> {
    (0..COUNT)
        .map(|plane| {
            let at = PLANES + plane * 16;
            let n = [p.f32(at)?, p.f32(at + 4)?, p.f32(at + 8)?, p.f32(at + 12)?].map(f64::from);
            let on = vertices
                .iter()
                .enumerate()
                .filter(|(_, v)| (n[0] * v[0] + n[1] * v[1] + n[2] * v[2] + n[3]).abs() < 1e-3)
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            ensure!(on.len() >= 3, "Stock cone shape plane has no face");
            Ok(on)
        })
        .collect()
}

/// The outward plane through three points of a face.
fn plane(a: [f64; 3], b: [f64; 3], c: [f64; 3], inside: [f64; 3]) -> Result<[f64; 4]> {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [
        u[1] * w[2] - u[2] * w[1],
        u[2] * w[0] - u[0] * w[2],
        u[0] * w[1] - u[1] * w[0],
    ];
    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    ensure!(length > 1e-9, "Private cone face is degenerate");
    let n = n.map(|v| v / length);
    let d = -(n[0] * a[0] + n[1] * a[1] + n[2] * a[2]);
    Ok(
        if n[0] * inside[0] + n[1] * inside[1] + n[2] * inside[2] + d > 0.0 {
            [-n[0], -n[1], -n[2], -d]
        } else {
            [n[0], n[1], n[2], d]
        },
    )
}

/// The private shape for `dimensions`, from the stock template payload.
pub(crate) fn asset(template: &Payload, dimensions: [f32; 3]) -> Result<dependency::Asset> {
    ensure!(
        template.0.len() == SIZE
            && template.0.get(0x28..0x36) == Some(&b"hk_2012.2.0-r1"[..])
            && template.u32(DATA + 0x58)? == BLOCKS as u32
            && template.u32(DATA + 0x60)? == COUNT as u32
            && template.u32(DATA + 0x70)? == COUNT as u32
            && template.u64(DATA + 0x78)? == 0,
        "Stock cone shape layout differs"
    );
    let stock = vertices(template)?;
    let roles = roles(&stock)?;
    let faces = faces(template, &stock)?;
    let dimensions = dimensions.map(f64::from);
    let moved = roles
        .iter()
        .map(|&role| point(role, dimensions))
        .collect::<Vec<_>>();
    let inside = [(dimensions[1] - dimensions[0]) / 2.0, 0.0, 0.0];
    let mut payload = template.clone();
    for (index, face) in faces.iter().enumerate() {
        let n = plane(moved[face[0]], moved[face[1]], moved[face[2]], inside)?;
        ensure!(
            moved
                .iter()
                .all(|v| n[0] * v[0] + n[1] * v[1] + n[2] * v[2] + n[3] < 1e-4),
            "Private cone shape is not convex"
        );
        for (lane, value) in n.iter().enumerate() {
            put(
                &mut payload.0,
                PLANES + index * 16 + lane * 4,
                &(*value as f32).to_le_bytes(),
            )?;
        }
    }
    // The last block repeats the last vertex, as stock shapes do.
    for block in 0..BLOCKS {
        for lane in 0..4 {
            let v = moved[(block * 4 + lane).min(COUNT - 1)];
            for (axis, value) in v.iter().enumerate() {
                put(
                    &mut payload.0,
                    VERTICES + block * 48 + axis * 16 + lane * 4,
                    &(*value as f32).to_le_bytes(),
                )?;
            }
        }
    }
    for axis in 0..3 {
        let low = moved.iter().map(|v| v[axis]).fold(f64::MAX, f64::min);
        let high = moved.iter().map(|v| v[axis]).fold(f64::MIN, f64::max);
        put(
            &mut payload.0,
            DATA + 0x30 + axis * 4,
            &(((high - low) / 2.0) as f32).to_le_bytes(),
        )?;
        put(
            &mut payload.0,
            DATA + 0x40 + axis * 4,
            &(((high + low) / 2.0) as f32).to_le_bytes(),
        )?;
    }
    let dimensions = dimensions.map(|v| v as f32);
    Ok(dependency::Asset {
        symbol: symbol(dimensions),
        class: CLASS,
        payload,
        patches: Vec::new(),
    })
}
