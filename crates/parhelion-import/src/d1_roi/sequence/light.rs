//! Source light events become native light events that play Shadowkeep's own light.
//!
//! Source `80801A6D` (kind 30, `50` bytes) and native `80806F49` (kind 33, `150` bytes) name an
//! expensive light (source `80801BD9`, native `80807140`; Charm `SSequenceLight`). Both lights
//! share their first `88` bytes, the bounds, light-to-world matrix and range, and differ in the
//! shading technique and parameter buffers after them. The private light is a copy of the stock
//! light in [`STOCK`] nearest the source's colour, intensity and range ([`Light::read`]), so it
//! shades with Shadowkeep's technique, as Bungie's own light events do, and keeps that light's
//! bounds: a light technique bakes its light's range into its constants (`815B8F88` holds `6`
//! beside light `815B8F89`'s range 6, `815B9026` holds `3` beside 3 m `815B9027`), so source
//! bounds on another range draw a hard-edged box. Young Wolf's Howl's 2.7 m full-energy slam flash
//! on the 6 m `815B8F89` lit a flat orange square (in game 2026-11-28 to 2026-11-30), as its 10 m
//! burn light had on the 2 m `81533F21`.
//!
//! Source and stock light techniques compute the same thing, a colour times an intensity times a
//! curve of the light's age, with the colour and intensity as constants. Bungie ported Rise of
//! Iron lights with their colour and intensity: Raze-Lighter's heavy flash `80AB0043` (technique
//! `80AACF44`: colour `1, 0.584, 0.332, 0.681`, intensity 100) is globals `815B8F0C` and `815B9049`
//! (same colour, 100); the single mode-7 template `815B8F89` (intensity 500, colour fading to white)
//! made every converted flash several times brighter than in Rise of Iron (in game 2026-11-30).
//! Even at Rise of Iron's values the flashes looked too bright beside Shadowkeep's own sword slam
//! flash (sandbox `81533C8F`, intensity 100, 3 m, sequence `80EFB4D8`, found live 2026-11-30), whose
//! technique also tints by an object channel a private light's owner lacks; so each private light
//! shades with a private copy of its stock technique at [`BRIGHTNESS`] of the stock intensity
//! (user's choice, 2026-11-30). Those copies still looked too bright and the user chose that slam
//! flash itself for every flash (mode 7): [`FLASH`] at its own intensity, its element read
//! replaced by the element nearest the source colour ([`ELEMENTS`], [`element_constant`]).
//! The white that drowned those tests turned out to be the screen flash, not these lights, and the
//! user chose Rise of Iron's own lights (2026-12-07): on PS4 the private technique keeps the stock
//! one's shading and takes the source light's colour program, its colour, intensity and curve of
//! the light's age, with the source range and bounds ([`Colour`]). A light whose colour reads
//! anything else, such as Howling Flames' burn light reading its owner's burn input, keeps the
//! stock light chosen above.
//!
//! | Field | Source | Native |
//! | --- | --- | --- |
//! | Light resource | `+20` | `+40` |
//! | Locator ordinal | `+24` | `+44` |
//! | Offset from the locator (four floats) | `+30` | `+50` |
//! | Mode (2, 7, 9 or 11 in the source; 2 or 7 in stock events) | `+40` | `+70` |
//!
//! Stock native events keep the rotation `(0, 0, 0, 1)` at `+60` and three constant-one programs
//! at `+78`, `+C0` and `+108`. The event writer copies only the envelope's header, so both are
//! written here: with empty programs the light draws at scale zero.
use super::*;
use crate::d1_roi::{Source, dependency};

thread_local! {
    static FLASH_ELEMENT: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// While alive, every mode 7 flash [`Light::read`] converts takes `element` ([`ELEMENTS`] order:
/// kinetic, solar, arc, void) instead of the element nearest its source colour. A sword's
/// closures play flashes of the sword's own element: Young Wolf's Howl's full-energy slam flash
/// is bluish in the source and took arc, and with its element read live-set to solar it lit the
/// slam as solar weapons do (2026-12-02). Dropping it restores the previous element.
pub(crate) struct FlashElement(Option<u32>);

impl FlashElement {
    pub(crate) fn set(element: Option<u32>) -> Self {
        Self(FLASH_ELEMENT.with(|cell| cell.replace(element)))
    }
}

impl Drop for FlashElement {
    fn drop(&mut self) {
        FLASH_ELEMENT.with(|cell| cell.set(self.0));
    }
}

/// The native expensive light class and the class template of private lights: globals light
/// `815B8F89`.
pub(crate) const CLASS: u32 = 0x8080_7140;
pub(crate) const TEMPLATE: u32 = 0x815B_8F89;
/// The class of a light's technique (`+90`).
pub(crate) const TECHNIQUE_CLASS: u32 = 0x8080_71E8;
/// A private light's intensity against its stock light's.
const BRIGHTNESS: f32 = 0.5;
/// Shadowkeep's sword slam flash (sandbox, sequence `80EFB4D8`, mode 7, 3 m, intensity 100), the
/// light of every private flash. Its technique (`81533C8E`) and buffers (`80BC8326`, `81A6B7F3`)
/// read object channel 1 (`4D 01`), the sword's element: `x / 3` picks a colour of a four-stop
/// gradient (`3A`, thresholds `0, 1/3, 2/3, 1`).
const FLASH: u32 = 0x8153_3C8F;
/// [`FLASH`]'s gradient colour at each element (base plus the summed deltas of its gradient
/// constants): kinetic, solar, arc, void.
const ELEMENTS: [[f32; 3]; 4] = [
    [0.806, 0.882, 1.],
    [1., 0.202, 0.038],
    [0.117, 0.533, 1.],
    [0.156, 0.117, 1.],
];

/// A stock light a private light can copy: the mode its stock events play it with, the light,
/// its range (`+80`) and its technique's colour and intensity constants.
struct Stock {
    mode: u32,
    light: u32,
    range: f32,
    colour: [f32; 4],
    intensity: f32,
}

const fn stock(mode: u32, light: u32, range: f32, colour: [f32; 4], intensity: f32) -> Stock {
    Stock {
        mode,
        light,
        range,
        colour,
        intensity,
    }
}

/// The stock lights a private light copies (`techdump lightsafe --colours`, 2026-11-30). Every
/// stock light plays with one mode in Shadowkeep's own events, and a source light takes one of
/// its own mode; a source light with a mode none has keeps its timing as a delay. Each entry, its
/// technique and buffers are in the always-loaded sandbox and globals packages, and their bytecode
/// reads neither object channels nor the frame time. Mode 7 flashes take [`FLASH`] instead; the
/// mode 7 ports they took before (Raze-Lighter's heavy flash `815B8F0C`/`815B9049`, the strike
/// flash blue-white `80BC34E3`/`815B380F`/`80EF8F0A`/`8157970A`, red `815B31BE`, the solar
/// detonation `815B8F89`) drew too bright beside it. Mode 2:
/// - `80BC4224`: the burn light of Howling Flames (`80AAFB62`: `1, 0.289, 0.073, 0.478`).
/// - `81A6AB6C`: `816568F6` exactly (`0.461, 0.715, 1, 0.671`, intensity 20, 2 m).
/// - sandbox `81533F21`, a solar weapon flash, the former single mode 2 template.
///
/// Rejected templates:
/// - globals `80BFD004`: its technique (`80BFD003`) reads the frame time (`3C 01 00`, extern 1
///   field 0), and Rise of Iron's sword flashes strobed with it (in game 2026-11-28).
/// - sandbox `81579ADA`, the mode 2 light of Shadowkeep's sword strike flash (sequence
///   `81A6AB21`): its technique (`81579AD9`) and buffers (`80C0EE8E`, `815B99E9`) read object
///   channel 0 (`4D 00`), which a Shadowkeep sword supplies and a private light's owner does not.
///   The VM reads the owner's object channel block without a null check, and the game crashed
///   (exe `+125E78E`, buffer `815B99E9`, 2026-11-28). Every stock sword flash light reads it.
///
/// The light of witness `80B6E241` shades from the environments package.
const STOCK: [Stock; 3] = [
    stock(2, 0x81A6_AB6C, 2., [0.461, 0.715, 1., 0.671], 20.),
    stock(2, 0x80BC_4224, 4., [1., 0.289, 0.073, 0.478], 80.),
    stock(2, 0x8153_3F21, 2., [1., 0.307, 0.053, 1.], 120.),
];

/// The element of [`FLASH`] nearest a source flash's colours (kinetic without one). Only rows
/// with an alpha below one count when there are any: Rise of Iron flash techniques also hold curve
/// constants such as `0.25, 0.75, 1, 1` and `0, 0.02, 1, 1`, and their colour has an alpha
/// (Raze-Lighter's heavy flash `1, 0.584, 0.332, 0.681`, the strike flash `0.319, 0.509, 1,
/// 0.506`).
fn element(colours: &[[f32; 4]]) -> u32 {
    let translucent = colours.iter().any(|c| c[3] < 1.);
    let distance = |element: &[f32; 3]| {
        colours
            .iter()
            .filter(|c| !translucent || c[3] < 1.)
            .map(|c| {
                c.iter()
                    .zip(element)
                    .map(|(a, b)| (a - b) * (a - b))
                    .sum::<f32>()
            })
            .fold(f32::INFINITY, f32::min)
    };
    (0..ELEMENTS.len())
        .min_by(|&a, &b| distance(&ELEMENTS[a]).total_cmp(&distance(&ELEMENTS[b])))
        .map_or(0, |element| element as u32)
}

/// The stock light nearest a source light of `mode`: colour first (the nearest colour constant of
/// the source technique, ten times its distance), then intensity and range (log ratios). A
/// technique without an intensity constant leaves intensity out of the choice.
fn nearest(mode: u32, colours: &[[f32; 4]], intensity: Option<f32>, range: f32) -> Option<u32> {
    let score = |stock: &Stock| {
        let colour = colours
            .iter()
            .map(|c| {
                c.iter()
                    .zip(stock.colour)
                    .map(|(a, b)| (a - b) * (a - b))
                    .sum::<f32>()
                    .sqrt()
            })
            .fold(2., f32::min);
        let intensity = intensity.map_or(0., |i| (stock.intensity / i).ln().abs());
        10. * colour + intensity + (stock.range / range).ln().abs()
    };
    STOCK
        .iter()
        .filter(|stock| stock.mode == mode)
        .min_by(|a, b| score(a).total_cmp(&score(b)))
        .map(|stock| stock.light)
}

/// The colour-like (`xyz` in `[0, 1]` with a component of one, `w` in `(0, 1]`) and the first
/// intensity-like (`[k > 1, 1, 1, 1]`) rows of a source light technique's float arrays
/// (`80800090`).
fn tint(technique: &Payload) -> Result<(Vec<[f32; 4]>, Option<f32>)> {
    let (mut colours, mut intensity) = (Vec::new(), None);
    for marker in (8..technique.0.len().saturating_sub(8)).step_by(4) {
        if technique.u32(marker)? != 0x80800090 {
            continue;
        }
        let count = usize::try_from(technique.u64(marker - 8)?)?;
        for row in 0..count.min(256) {
            let at = marker + 8 + row * 16;
            if at + 16 > technique.0.len() {
                break;
            }
            let v: [f32; 4] =
                std::array::from_fn(|i| technique.f32(at + i * 4).unwrap_or(f32::NAN));
            let rgb = &v[..3];
            if rgb.iter().all(|x| (0.0..=1.0).contains(x))
                && rgb.contains(&1.)
                && rgb.iter().any(|x| *x < 0.999)
                && !(v[1] == 1. && v[2] == 1.)
                && v[3] > 0.
                && v[3] <= 1.
            {
                colours.push(v);
            } else if intensity.is_none() && v[0] > 1. && v[1..] == [1., 1., 1.] {
                intensity = Some(v[0]);
            }
        }
    }
    Ok((colours, intensity))
}
const SOURCE_CLASS: u32 = 0x8080_1BD9;
/// The shared leading bytes of both lights.
const SHARED: usize = 0x88;

pub struct Light {
    offset: usize,
    resource: u32,
    locator: u8,
    position: [u8; 16],
    mode: u32,
    asset: dependency::Asset,
}

fn symbol(tag: u32, mode: u32) -> String {
    format!("light-{tag:08X}-{mode}")
}

impl Light {
    pub fn read(source: &Source, owner: &Payload, at: usize) -> Result<Self> {
        ensure!(
            owner.u32(at.checked_sub(4).context("Source light marker")?)? == 0x80801A6D
                && crate::d1_roi::platform::event_kind(owner, at)? == 30,
            "Source light class or kind differs"
        );
        owner.bytes::<0x50>(at)?;
        ensure!(
            owner.0[at + 0x28..at + 0x30].iter().all(|b| *b == 0)
                && owner.u32(at + 0x3C)? == 0
                && owner.0[at + 0x44..at + 0x50].iter().all(|b| *b == 0),
            "Source light event has fields without a native counterpart"
        );
        let resource = owner.u32(at + 0x20)?;
        ensure!(
            source.reference(resource)? == SOURCE_CLASS,
            "Source light event does not name an expensive light"
        );
        let locator = owner.u32(at + 0x24)?;
        let count = owner
            .array(
                owner.pointer(24)? + crate::d1_roi::platform::sequence(0x1B0),
                5,
                Some(0x80800429),
            )?
            .len();
        ensure!(
            usize::try_from(locator)? < count,
            "Source light locator is undeclared"
        );
        let light = source.read(resource)?;
        ensure!(light.0.len() == 0xB0, "Source light extent differs");
        let position = owner.bytes::<16>(at + 0x30)?;
        ensure!(
            light.0[..SHARED]
                .chunks_exact(4)
                .chain(position.chunks_exact(4))
                .all(|b| f32::from_le_bytes(b.try_into().unwrap()).is_finite()),
            "Source light is nonfinite"
        );
        let mode = owner.u32(at + 0x40)?;
        let range = light.f32(0x80)?;
        ensure!(range > 0., "Source light range differs");
        let technique = source.read(light.u32(0x90)?)?;
        let (colours, intensity) = tint(&technique)?;
        // A PS4 light shades in its own colour, intensity and curve ([`source_colour`]).
        let colour = if crate::d1_roi::platform::ps4() {
            source_colour(&technique)?
        } else {
            None
        };
        let (template, element) = if mode == 7 {
            let forced = FLASH_ELEMENT.with(std::cell::Cell::get);
            (FLASH, forced.unwrap_or_else(|| element(&colours)))
        } else {
            let template = nearest(mode, &colours, intensity, range)
                .with_context(|| format!("Source light mode {mode} has no stock template"))?;
            (template, u32::MAX)
        };
        source.unchanged()?;
        Ok(Self {
            offset: at,
            resource,
            locator: u8::try_from(locator)?,
            position,
            mode,
            // The leading bytes, the stock light, the flash element (`FFFFFFFF` for another
            // light) and on PS4 the source colour program ([`Colour::bytes`]);
            // [`native_resource`] completes them on it.
            asset: dependency::Asset {
                symbol: symbol(resource, mode),
                class: CLASS,
                payload: Payload(
                    light.0[..SHARED]
                        .iter()
                        .copied()
                        .chain(template.to_le_bytes())
                        .chain(element.to_le_bytes())
                        .chain(colour.map_or_else(Vec::new, |colour| colour.bytes(resource)))
                        .collect(),
                ),
                patches: Vec::new(),
            },
        })
    }

    pub fn mapping(&self) -> (usize, NativeEvent) {
        (
            self.offset,
            NativeEvent {
                source_class: 0x80801A6D,
                source_kind: 30,
                class: 0x80806F49,
            },
        )
    }

    pub fn locator(&self) -> u8 {
        self.locator
    }

    pub fn asset(&self) -> &dependency::Asset {
        &self.asset
    }

    pub fn write(
        &self,
        target: &mut Payload,
        event: usize,
        locators: &BTreeMap<u8, u8>,
    ) -> Result<ResourcePatch> {
        target.bytes::<0x150>(event)?;
        let instance = usize::try_from(target.u64(event + 8)?)?;
        ensure!(
            target.u32(event.checked_sub(4).context("Native light marker")?)? == 0x80806F49
                && target.u32(event + 0x30)? == 33
                && target.u32(event + 4)? == 0x80806F48
                && target.u32(
                    instance
                        .checked_sub(4)
                        .context("Native light runtime marker")?
                )? == 0x80806F48
                && target.u64(instance + 8)? == event as u64,
            "Native light event pair, kind or class differs"
        );
        let locator = *locators
            .get(&self.locator)
            .context("Native light locator mapping is absent")?;
        let mut output = target.clone();
        put(&mut output.0, event + 0x40, &u32::MAX.to_le_bytes())?;
        put(
            &mut output.0,
            event + 0x44,
            &u32::from(locator).to_le_bytes(),
        )?;
        put(&mut output.0, event + 0x50, &self.position)?;
        put(&mut output.0, event + 0x60, &[0; 12])?;
        put(&mut output.0, event + 0x6C, &1f32.to_le_bytes())?;
        put(&mut output.0, event + 0x70, &self.mode.to_le_bytes())?;
        unit_programs(&mut output, event, &[0x78, 0xC0, 0x108])?;
        *target = output;
        Ok(ResourcePatch {
            offset: event + 0x40,
            symbol: self.asset.symbol.clone(),
            source: self.resource,
            source_class: SOURCE_CLASS,
            native_class: CLASS,
        })
    }
}

/// Write the constant-one program every stock light and decal event holds at each of `offsets`:
/// code `34 00 3E 00`, one constant of four ones, one input and one output, as particle events'
/// expression slots (`tiger::sequence::particle`).
pub(super) fn unit_programs(payload: &mut Payload, event: usize, offsets: &[usize]) -> Result<()> {
    for &offset in offsets {
        crate::presentation::append(
            &mut payload.0,
            event + offset,
            0x80800009,
            &[0x34, 0, 0x3E, 0],
            1,
        )?;
        let values = [1f32; 4]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        crate::presentation::append(&mut payload.0, event + offset + 16, 0x80800090, &values, 16)?;
        put(&mut payload.0, event + offset + 32, &1u64.to_le_bytes())?;
        put(&mut payload.0, event + offset + 40, &1u64.to_le_bytes())?;
    }
    Ok(())
}

/// A private light completed on the stock light [`Light::read`] chose ([`STOCK`] or [`FLASH`]),
/// with that light's bounds, whose range its technique bakes. A light asset's payload holds the
/// source's leading bytes, that light's tag and the flash element until its closure has the
/// native packages.
pub(crate) struct Native {
    /// The light, the words of its private shading unresolved.
    pub light: Payload,
    /// The private shading: the light word each replaces, the asset and its stock template.
    pub shading: Vec<(usize, dependency::Asset, u32)>,
}

pub(crate) fn native_resource(
    native: &mut crate::tiger::reader::Reader,
    leading: &Payload,
) -> Result<Native> {
    ensure!(
        leading.0.len() >= SHARED + 8,
        "Private light holds other leading bytes"
    );
    let template = leading.u32(SHARED)?;
    let element = leading.u32(SHARED + 4)?;
    let colour = Colour::read(&leading.0[SHARED + 8..])?;
    let flash = template == FLASH;
    ensure!(
        if flash {
            (element as usize) < ELEMENTS.len()
        } else {
            element == u32::MAX && STOCK.iter().any(|stock| stock.light == template)
        },
        "Private light names another stock light"
    );
    let mut light = (*native.tag(template, None)?).clone();
    ensure!(
        light.0.len() >= 0xC0 && light.u32(0x90)? != u32::MAX,
        "Stock light template differs"
    );
    let range = light.f32(0x80)?;
    ensure!(
        range.is_finite() && range > 0.,
        "Stock light template range differs"
    );
    let mut shading = Vec::new();
    // Whether the technique now bakes the source light's range, so the light takes the source
    // bounds too.
    let mut source_bounds = false;
    for at in [0x90, 0xA0, 0xA4] {
        let tag = light.u32(at)?;
        if tag == u32::MAX {
            continue;
        }
        let stock = native.tag(tag, None)?;
        let mut payload = (*stock).clone();
        let symbol = if flash {
            if element_constant(&mut payload, 1, element)? == 0 {
                continue;
            }
            let spliced = match &colour {
                Some((source, colour)) if at == 0x90 => colour
                    .splice(&mut payload, range, leading.f32(0x80)?)?
                    .map(|bounds| (bounds, *source)),
                _ => None,
            };
            match spliced {
                Some((bounds, source)) => {
                    source_bounds |= bounds;
                    format!("light-shading-{tag:08X}-{source:08X}")
                }
                None => format!("light-shading-{tag:08X}-{element}"),
            }
        } else if at == 0x90 {
            let spliced = match &colour {
                Some((source, colour)) => colour
                    .splice(&mut payload, range, leading.f32(0x80)?)?
                    .map(|bounds| (bounds, *source)),
                None => None,
            };
            match spliced {
                Some((bounds, source)) => {
                    source_bounds |= bounds;
                    format!("light-technique-{tag:08X}-{source:08X}")
                }
                None => {
                    dim(&mut payload)?;
                    format!("light-technique-{tag:08X}")
                }
            }
        } else {
            payload = Payload(Vec::new());
            String::new()
        };
        ensure!(
            !reads_object_channel(if symbol.is_empty() { &stock } else { &payload })?,
            "Stock light template {template:08X} shades with {tag:08X}, which reads an object channel"
        );
        if symbol.is_empty() {
            continue;
        }
        ensure!(
            at != 0x90 || native.reference(tag)? == TECHNIQUE_CLASS,
            "Stock light technique class differs"
        );
        put(&mut light.0, at, &u32::MAX.to_le_bytes())?;
        shading.push((
            at,
            dependency::Asset {
                symbol,
                class: native.reference(tag)?,
                payload,
                patches: Vec::new(),
            },
            tag,
        ));
    }
    ensure!(
        !flash || shading.iter().any(|(at, ..)| *at == 0x90),
        "Stock flash technique no longer reads the element"
    );
    if source_bounds {
        put(&mut light.0, 0, &leading.0[..SHARED])?;
    }
    Ok(Native { light, shading })
}

/// Replaces each element read of a stock technique's bytecode, `4D c 22 00 34 k 03` (object
/// channel `channel`'s `x` times constant `k`, whose `x` is a third), with `34 t 22 p 21 21 21`:
/// the threshold of `element` ([`ELEMENTS`] order) from the row `t` of the gradient (`3A g`,
/// `t = g + 5`) the program then evaluates, broadcast (`22 p`, then three one-byte `xxxx` permutes
/// to keep the length). [`FLASH`] reads the element from channel 1, the sword overlay
/// ([`super::overlay::SWORD_OVERLAY`]) from channel 0. Returns how many reads it replaced.
pub(super) fn element_constant(payload: &mut Payload, channel: u8, element: u32) -> Result<usize> {
    let mut replaced = 0;
    for marker in (8..payload.0.len().saturating_sub(8)).step_by(4) {
        if payload.u32(marker)? != 0x80800009 {
            continue;
        }
        let start = marker + 8;
        let count = usize::try_from(payload.u64(marker - 8)?)?;
        let Some(code) = payload.0.get(start..start.saturating_add(count)) else {
            continue;
        };
        let mut ops = Vec::new();
        let mut at = 0;
        while let Some(&op) = code.get(at) {
            ops.push(at);
            at += 1 + match op {
                0x01..=0x21 | 0x23..=0x33 => 0,
                0x22 | 0x34..=0x3B | 0x42..=0x4E => 1,
                0x3C..=0x41 | 0x51..=0x53 => 2,
                _ => anyhow::bail!("Unsupported stock light opcode {op:02X}"),
            };
        }
        if !ops.iter().any(|&op| code[op] == 0x4D) {
            continue;
        }
        // The program's constants: the first float array after its code.
        let constants = ((start + count).next_multiple_of(4)..payload.0.len().saturating_sub(8))
            .step_by(4)
            .find(|&m| payload.u32(m).ok() == Some(0x80800090))
            .context("Stock technique program has no constants")?;
        let rows = usize::try_from(payload.u64(constants - 8)?)?;
        let row = |payload: &Payload, index: u8| -> Result<[f32; 4]> {
            ensure!(
                usize::from(index) < rows,
                "Stock technique constant is absent"
            );
            let at = constants + 8 + usize::from(index) * 16;
            Ok(std::array::from_fn(|i| {
                payload.f32(at + i * 4).unwrap_or(f32::NAN)
            }))
        };
        let mut patches = Vec::new();
        for (i, &op) in ops.iter().enumerate() {
            if code[op] != 0x4D {
                continue;
            }
            let read = code
                .get(op..op + 7)
                .context("Stock technique element read is cut")?;
            ensure!(
                read[1] == channel && read[2..4] == [0x22, 0] && read[4] == 0x34 && read[6] == 0x03,
                "Stock technique reads its object channel otherwise"
            );
            ensure!(
                (row(payload, read[5])?[0] - 1. / 3.).abs() < 1e-3,
                "Stock technique element scale differs"
            );
            let gradient = ops[i..]
                .iter()
                .find(|&&o| code[o] == 0x3A)
                .map(|&o| code[o + 1])
                .context("Stock technique program has no gradient")?;
            let threshold = gradient + 5;
            let thresholds = row(payload, threshold)?;
            ensure!(
                thresholds
                    .iter()
                    .zip([0., 1. / 3., 2. / 3., 1.])
                    .all(|(a, b)| (a - b).abs() < 1e-3),
                "Stock technique gradient thresholds differ"
            );
            let permute = *[0x00, 0x55, 0xAA, 0xFF]
                .get(element as usize)
                .context("Element is out of range")?;
            patches.push((
                start + op,
                [0x34, threshold, 0x22, permute, 0x21, 0x21, 0x21],
            ));
        }
        for (at, bytes) in patches {
            put(&mut payload.0, at, &bytes)?;
            replaced += 1;
        }
    }
    Ok(replaced)
}

/// A source light's colour program: the instructions of its technique's pixel stage that store
/// the colour row, the one row whose value reads the light's age (extern 4 field `42`), with the
/// stage's constants. Rise of Iron light techniques compute that row as Shadowkeep's do, a colour
/// times an intensity times a curve of the age (Young Wolf's Howl's strike flash `8165E23A`:
/// `1, 0.117, 0.032, 0.373` times 50 times a spline and a cubic, into row 13; its swing flash
/// `80AA9F78`: `0.319, 0.509, 1, 0.506` times 50 times a cubic), and Shadowkeep's light techniques
/// read it from their own colour row (the slam flash `81533C8E` and the burn light `80BC4223` from
/// row 9, the latter with the same instructions as `80AA9F78`). The other rows feed each build's
/// own light shader, so a private light keeps its stock technique and takes only this program
/// ([`Colour::splice`]). Opcodes are the native ones; constant operands index the source
/// constants.
pub(crate) struct Colour {
    code: Vec<u8>,
    constants: Vec<u8>,
}

/// Rise of Iron technique pixel stage (`2A8`): expression code (`+28`) and constants (`+38`).
const SOURCE_PIXEL: (usize, usize) = (0x2A8 + 0x28, 0x2A8 + 0x38);
/// Shadowkeep technique pixel stage (`2C8`): expression code (`+20`) and constants (`+30`).
const NATIVE_PIXEL: (usize, usize) = (0x2C8 + 0x20, 0x2C8 + 0x30);
/// The light age a colour program reads (extern 4 field `42`), in both builds.
const AGE: [u8; 3] = [0x3C, 4, 0x42];

/// The instructions of `code` as `(start, end)` byte ranges, with operand sizes from `operands`.
fn instructions(
    code: &[u8],
    operands: impl Fn(u8) -> Result<usize>,
) -> Result<Vec<(usize, usize)>> {
    let mut list = Vec::new();
    let mut at = 0;
    while let Some(&op) = code.get(at) {
        let end = at + 1 + operands(op)?;
        ensure!(end <= code.len(), "Light technique expression is cut");
        list.push((at, end));
        at = end;
    }
    Ok(list)
}

/// The instruction runs of `code` that end in a store: each run starts after the previous store
/// (an instruction whose opcode is in `stores`) and ends with its own.
fn segments(code: &[u8], list: &[(usize, usize)], stores: &[u8]) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut first = 0;
    for (index, &(start, _)) in list.iter().enumerate() {
        if stores.contains(&code[start]) {
            runs.push((first, index));
            first = index + 1;
        }
    }
    runs
}

/// Operand sizes of Shadowkeep's expression interpreter ([`reads_object_channel`]).
fn native_operands(op: u8) -> Result<usize> {
    Ok(match op {
        0x01..=0x21 | 0x23..=0x33 => 0,
        0x22 | 0x34..=0x3B | 0x42..=0x4E => 1,
        0x3C..=0x41 | 0x51..=0x53 => 2,
        _ => anyhow::bail!("Unsupported stock light opcode {op:02X}"),
    })
}

/// The colour program of a source light technique, or `None` when the technique has no single
/// colour row computed from constants, the light's age and the frame inputs both builds share.
fn source_colour(technique: &Payload) -> Result<Option<Colour>> {
    let code = &technique.0[technique.array_range(SOURCE_PIXEL.0, 1, Some(0x80800009))?];
    let constants =
        technique.0[technique.array_range(SOURCE_PIXEL.1, 16, Some(0x80800090))?].to_vec();
    let list = instructions(code, crate::d1_roi::expression::operand_bytes)?;
    // Source stores: rows `42`, matrices `43`, temporaries `45`, textures `46`, samplers `47`.
    let runs = segments(code, &list, &[0x42, 0x43, 0x45, 0x46, 0x47]);
    let mut found = runs.iter().filter(|&&(first, last)| {
        code[list[last].0] == 0x42 && list[first..last].iter().any(|&(s, e)| code[s..e] == AGE)
    });
    let (Some(&(first, last)), None) = (found.next(), found.next()) else {
        return Ok(None);
    };
    let mut translated = Vec::new();
    for &(start, end) in &list[first..last] {
        let instruction = &code[start..end];
        let shared = match instruction[0] {
            0x01..=0x21 | 0x23..=0x33 | 0x22 => true,
            0x34..=0x3B => usize::from(instruction[1]) < constants.len() / 16,
            // The light's age and exposure (extern 4 fields `40`, `42`) and the frame's time and
            // exposure scalars (extern 1 fields 0, 1, 4 and 7) keep their fields
            // (`expression::translate`).
            0x3C => matches!(instruction[1..], [4, 0x40 | 0x42] | [1, 0 | 1 | 4 | 7]),
            _ => false,
        };
        if !shared {
            return Ok(None);
        }
        translated.extend_from_slice(instruction);
    }
    ensure!(
        constants
            .chunks_exact(4)
            .all(|b| f32::from_le_bytes(b.try_into().expect("Float32 lane")).is_finite()),
        "Source light technique constants are nonfinite"
    );
    Ok(Some(Colour {
        code: translated,
        constants,
    }))
}

impl Colour {
    /// The bytes a light asset carries after its flash element: the source light tag, the code
    /// length, the code and the constants.
    fn bytes(&self, source: u32) -> Vec<u8> {
        let mut bytes = source.to_le_bytes().to_vec();
        bytes.extend(
            u32::try_from(self.code.len())
                .unwrap_or(u32::MAX)
                .to_le_bytes(),
        );
        bytes.extend(&self.code);
        bytes.extend(&self.constants);
        bytes
    }

    /// The source light tag and colour program [`Colour::bytes`] wrote, if any.
    fn read(bytes: &[u8]) -> Result<Option<(u32, Self)>> {
        if bytes.is_empty() {
            return Ok(None);
        }
        let word = |at: usize| -> Result<u32> {
            Ok(u32::from_le_bytes(
                bytes
                    .get(at..at + 4)
                    .context("Private light colour program is cut")?
                    .try_into()?,
            ))
        };
        let (source, length) = (word(0)?, usize::try_from(word(4)?)?);
        let code = bytes
            .get(8..8 + length)
            .context("Private light colour program is cut")?
            .to_vec();
        let constants = bytes[8 + length..].to_vec();
        ensure!(
            constants.len().is_multiple_of(16),
            "Private light colour constants are cut"
        );
        Ok(Some((source, Self { code, constants })))
    }

    /// Replace the colour row program of a stock light technique with this one, its constants
    /// appended after the stock ones. Returns `None`, leaving the technique unchanged, when the
    /// technique has no single colour row. A technique that bakes its light's range as a
    /// constant `(0, range, 1, 1)` scaled by the light's scale (extern 4 field `43`; the slam
    /// flash `81533C8E` holds `0, 3` beside its 3 m light) takes the source range there, and the
    /// light then takes the source's bounds (`Some(true)`): a technique's range and its light's
    /// bounds must agree, or the light draws a hard-edged box.
    fn splice(
        &self,
        technique: &mut Payload,
        stock_range: f32,
        source_range: f32,
    ) -> Result<Option<bool>> {
        let code =
            technique.0[technique.array_range(NATIVE_PIXEL.0, 1, Some(0x80800009))?].to_vec();
        let mut constants =
            technique.0[technique.array_range(NATIVE_PIXEL.1, 16, Some(0x80800090))?].to_vec();
        let list = instructions(&code, native_operands)?;
        // Native stores: rows `43`, matrices `44`, temporaries `46`, textures `47`, samplers `49`.
        let runs = segments(&code, &list, &[0x43, 0x44, 0x46, 0x47, 0x49]);
        let mut found = runs.iter().filter(|&&(first, last)| {
            code[list[last].0] == 0x43 && list[first..last].iter().any(|&(s, e)| code[s..e] == AGE)
        });
        let (Some(&(first, last)), None) = (found.next(), found.next()) else {
            return Ok(None);
        };
        let offset = constants.len() / 16;
        ensure!(
            offset + self.constants.len() / 16 <= 256,
            "Private light technique has too many constants"
        );
        // The baked range: `34 k` then `3C 04 43`, constant `k` = `(0, stock range, 1, 1)`.
        let mut baked = None;
        for pair in list.windows(2) {
            let ((s, e), (t, u)) = (pair[0], pair[1]);
            if code[s] == 0x34 && e - s == 2 && code[t..u] == [0x3C, 4, 0x43] {
                let at = usize::from(code[s + 1]) * 16;
                let row: [f32; 4] = std::array::from_fn(|i| {
                    constants
                        .get(at + i * 4..at + i * 4 + 4)
                        .map_or(f32::NAN, |b| {
                            f32::from_le_bytes(b.try_into().expect("lane"))
                        })
                });
                if row == [0., stock_range, 1., 1.] {
                    baked = Some(at);
                }
            }
        }
        let mut spliced = code[..list[first].0].to_vec();
        let mut at = 0;
        while at < self.code.len() {
            let op = self.code[at];
            let size = native_operands(op)?;
            spliced.push(op);
            if (0x34..=0x3B).contains(&op) {
                spliced.push(u8::try_from(offset + usize::from(self.code[at + 1]))?);
            } else {
                spliced.extend(&self.code[at + 1..at + 1 + size]);
            }
            at += 1 + size;
        }
        spliced.extend(&code[list[last].0..]);
        constants.extend(&self.constants);
        if let Some(at) = baked {
            put(&mut constants, at + 4, &source_range.to_le_bytes())?;
        }
        crate::presentation::append(&mut technique.0, NATIVE_PIXEL.0, 0x80800009, &spliced, 1)?;
        crate::presentation::append(&mut technique.0, NATIVE_PIXEL.1, 0x80800090, &constants, 16)?;
        Ok(Some(baked.is_some()))
    }
}

/// Scales a stock light technique's intensity, its first `[k > 1, 1, 1, 1]` constant row (the
/// row [`tint`] reads), by [`BRIGHTNESS`].
fn dim(technique: &mut Payload) -> Result<()> {
    for marker in (8..technique.0.len().saturating_sub(8)).step_by(4) {
        if technique.u32(marker)? != 0x80800090 {
            continue;
        }
        let count = usize::try_from(technique.u64(marker - 8)?)?;
        for row in 0..count.min(256) {
            let at = marker + 8 + row * 16;
            if at + 16 > technique.0.len() {
                break;
            }
            let k = technique.f32(at)?;
            if k > 1. && (1..4).all(|i| technique.f32(at + i * 4).ok() == Some(1.)) {
                return put(&mut technique.0, at, &(k * BRIGHTNESS).to_le_bytes());
            }
        }
    }
    anyhow::bail!("Stock light technique has no intensity constant")
}

/// Whether any bytecode array (`80800009`) of a stock technique or light buffer pushes an object
/// channel (`4D`). Operand sizes are the stock expression reader's (`native::material`).
pub(super) fn reads_object_channel(payload: &Payload) -> Result<bool> {
    for marker in (8..payload.0.len().saturating_sub(8)).step_by(4) {
        if payload.u32(marker)? != 0x80800009 {
            continue;
        }
        let start = marker + 8;
        let Some(code) = usize::try_from(payload.u64(marker - 8)?)
            .ok()
            .and_then(|count| payload.0.get(start..start.checked_add(count)?))
        else {
            continue;
        };
        let mut at = 0;
        while let Some(&op) = code.get(at) {
            if op == 0x4D {
                return Ok(true);
            }
            at += 1 + match op {
                0x01..=0x21 | 0x23..=0x33 => 0,
                0x22 | 0x34..=0x3B | 0x42..=0x4E => 1,
                0x3C..=0x41 | 0x51..=0x53 => 2,
                _ => anyhow::bail!("Unsupported stock light opcode {op:02X}"),
            };
        }
    }
    Ok(false)
}
