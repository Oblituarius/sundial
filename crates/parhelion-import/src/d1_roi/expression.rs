//! Preserve D1 material arithmetic and bind its source equipment inputs explicitly.
use super::*;
use crate::tiger::reader::Reader;

pub(super) struct Globals {
    pub channels: BTreeMap<u8, Channel>,
    pub scopes: BTreeMap<u8, u8>,
    pub dyes: [DyeScope; 3],
    /// Scope index of the gear plates, which only the gear renderer's own code binds. Only
    /// PS4 draws, which borrow stock gear programs, need it.
    pub plated: Option<u32>,
    pub depth: Depth,
    pub advanced: Advanced,
    /// Pixel texture slots of the three light-sample results, which both transparent scopes
    /// bind from their extern fields 1 to 3.
    pub light_samples: [u32; 3],
    /// The `decal` scope, when both builds fill it alike ([`decal_scope`]).
    pub decal: Option<DecalScope>,
}

/// The `decal` scope, which render quads (`sequence::quad`) draw with. Both builds bind the
/// same decal textures and rows from their decal extern (source `2F`, native `2C`) and the
/// view's matrix, into source buffer 11 and native buffer 9.
#[derive(Clone, Copy)]
pub(super) struct DecalScope {
    /// Source scope ordinal, the material dependency-mask bit.
    pub index: u32,
    pub source: u32,
    pub native: u32,
    /// Rows the source scope fills in each of its stages; the native scope fills them too.
    pub rows: u32,
}

/// The `decal` scope's two stage programs, which bind its textures and fill its buffer. The
/// source program becomes the native one with the native opcode and extern numbers: push
/// extern texture `3F` and matrix `3E`, vector `3D`, bind texture `46`/`47`, pop row `42`/`43`
/// and matrix `43`/`44`, decal extern `2F`/`2C`. Each native stage must start with its source
/// stage's program, fill at least its rows and both builds use one buffer for both stages. The
/// native vertex stage adds two rows from extern `2D` after the source's.
fn decal_scope(source: &Payload, native: &Payload, index: usize) -> Result<Option<DecalScope>> {
    let mut slots = (
        std::collections::BTreeSet::new(),
        std::collections::BTreeSet::new(),
    );
    let mut rows = 0;
    for stage in 0..2 {
        let (from, to) = (0x30 + stage * 0x90, 0x50 + stage * 0x98);
        let code = &source.0[source.array_range(from + 8, 1, Some(0x80800009))?];
        let native_code = &native.0[native.array_range(to + 8, 1, Some(0x80800009))?];
        let mut translated = Vec::new();
        let mut at = 0;
        while let Some(&op) = code.get(at) {
            let (to_op, operands) = match op {
                0x3D | 0x3E | 0x3F => (op, 2),
                0x42 => (0x43, 1),
                0x43 => (0x44, 1),
                0x46 => (0x47, 1),
                _ => return Ok(None),
            };
            let Some(args) = code.get(at + 1..at + 1 + operands) else {
                return Ok(None);
            };
            translated.push(to_op);
            for (n, &arg) in args.iter().enumerate() {
                translated.push(
                    if n == 0 && op != 0x42 && op != 0x43 && op != 0x46 && arg == 0x2F {
                        0x2C
                    } else {
                        arg
                    },
                );
            }
            at += 1 + operands;
        }
        let (count, native_count) = (
            source.array(from + 0x38, 16, Some(0x80800090))?.len(),
            native.array(to + 0x38, 16, Some(0x80800090))?.len(),
        );
        if !native_code.starts_with(&translated) || native_count < count {
            return Ok(None);
        }
        rows = rows.max(u32::try_from(count)?);
        slots.0.insert(source.u32(from + 0x60)?);
        slots.1.insert(native.u32(to + 0x68)?);
    }
    let (Some(&from), Some(&to)) = (slots.0.first(), slots.1.first()) else {
        return Ok(None);
    };
    if slots.0.len() != 1 || slots.1.len() != 1 || !(1..=13).contains(&to) {
        return Ok(None);
    }
    Ok(Some(DecalScope {
        index: u32::try_from(index)?,
        source: from,
        native: to,
        rows,
    }))
}

/// The `transparent_advanced` scope. Both builds fill its eight rows per draw (source
/// `008D0D70`, native `01224DD0`) into the same pixel buffer, and both stored scope programs
/// are empty.
#[derive(Clone, Copy)]
pub(super) struct Advanced {
    /// Source scope ordinal, the material dependency-mask bit.
    pub index: u32,
    pub slot: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Depth {
    pub index: u32,
    pub source: u32,
    pub native: u32,
    pub vectors: u8,
}

// Depth, irradiance and the common zero field have qualified producers. Validate the
// complete scope instruction boundaries before admitting an individual output row.
fn depth_producer(scope: &Payload, field: usize, write: u8) -> Result<()> {
    let range = scope.array_range(field, 1, Some(0x80800009))?;
    let code = &scope.0[range];
    ensure!(
        code.len().is_multiple_of(5),
        "Transparent scope program differs"
    );
    let mut found = false;
    for pair in code.chunks_exact(5) {
        match (pair[0], pair[3]) {
            (0x3F, op) if op == write + 4 => {}
            (0x3D, op) if op == write => {
                if pair[4] == 0 {
                    ensure!(
                        !found && pair[1..3] == [3, 0],
                        "Transparent depth vector producer differs"
                    );
                    found = true;
                }
            }
            _ => anyhow::bail!("Unsupported transparent scope instruction"),
        }
    }
    ensure!(found, "Transparent depth vector has no producer");
    Ok(())
}

fn irradiance_producer(scope: &Payload, field: usize, source: bool) -> Result<()> {
    let range = scope.array_range(field, 1, Some(0x80800009))?;
    let code = &scope.0[range];
    for row in 2..=4 {
        let expected = [
            0x3D,
            if source { 41 } else { 39 },
            row + if source { 1 } else { 4 },
            if source { 0x42 } else { 0x43 },
            row,
        ];
        let writes = code
            .chunks_exact(5)
            .filter(|pair| pair[3] == expected[3] && pair[4] == row)
            .collect::<Vec<_>>();
        ensure!(
            writes.len() == 1 && writes[0] == expected,
            "Transparent irradiance vector producer differs"
        );
    }
    let expected = [
        0x3D,
        if source { 41 } else { 39 },
        if source { 6 } else { 9 },
        if source { 0x42 } else { 0x43 },
        5,
    ];
    let writes = code
        .chunks_exact(5)
        .filter(|pair| pair[3] == expected[3] && pair[4] == 5)
        .collect::<Vec<_>>();
    ensure!(
        writes.len() == 1 && writes[0] == expected,
        "Transparent zero-vector producer differs"
    );
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct DyeScope {
    pub tag: u32,
    pub index: u32,
    pub slot: u32,
    /// Pixel texture slots of the detail diffuse and detail normal its program binds, when
    /// that program is the two extern texture pushes PS4 draws rely on.
    pub textures: Option<[u32; 2]>,
}

/// The two pixel texture slots a native dye scope binds, each from one extern texture push.
fn dye_textures(scope: &Payload) -> Option<[u32; 2]> {
    let code = &scope.0[scope.array_range(0x58, 1, Some(0x80800009)).ok()?];
    (code.len() == 10
        && code
            .chunks_exact(5)
            .all(|row| row[0] == 0x3F && row[3] == 0x47 && row[4] >> 5 == 1))
    .then(|| [u32::from(code[4] & 31), u32::from(code[9] & 31)])
}

pub(super) enum Channel {
    Native(u8),
    SourceDefault([u8; 16]),
}

fn scopes(data: &Payload) -> Result<Vec<String>> {
    data.array(0x10, 16, None)?
        .into_iter()
        .map(|row| {
            let start = data.pointer(row)?;
            let tail = data.0.get(start..).context("Render scope name")?;
            let length = tail
                .iter()
                .position(|byte| *byte == 0)
                .context("Unterminated render scope")?;
            ensure!(length <= 128, "Render scope name is too long");
            Ok(std::str::from_utf8(&tail[..length])?.to_owned())
        })
        .collect()
}

impl Globals {
    pub fn read(source: &Source, native: &mut Reader) -> Result<Self> {
        let bootstrap = source.read(source.named("client_bootstrap_patchable")?)?;
        let from = source.read(bootstrap.u32(0x3C)?)?;
        let defaults = source.read(from.u32(0x34)?)?;
        let tag = native
            .manager
            .lookup
            .named_tags
            .iter()
            .find(|tag| tag.name == "client_bootstrap_patchable")
            .context("Native render bootstrap")?
            .hash
            .0;
        let bootstrap = native.tag(tag, None)?;
        let to = native.tag(bootstrap.u32(0x4C)?, None)?;
        let native_defaults = native.tag(to.u32(0x34)?, None)?;
        let native_names = native_defaults
            .array(8, 4, None)?
            .into_iter()
            .enumerate()
            .map(|(i, row)| Ok((native_defaults.u32(row)?, u8::try_from(i)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let names = defaults.array(8, 4, None)?;
        let values = defaults.array(24, 16, None)?;
        ensure!(
            names.len() == values.len(),
            "Source global channel arrays differ"
        );
        let mut channels = BTreeMap::new();
        for (i, (name, value)) in names.into_iter().zip(values).enumerate() {
            let channel = match native_names.get(&defaults.u32(name)?) {
                Some(index) => Channel::Native(*index),
                None => Channel::SourceDefault(defaults.bytes(value)?),
            };
            channels.insert(u8::try_from(i)?, channel);
        }
        let native_scopes = scopes(&to)?;
        let scope_rows = to.array(0x10, 16, None)?;
        let mut dyes = Vec::new();
        for channel in 0..3 {
            let index = native_scopes
                .iter()
                .position(|name| *name == format!("gear_dye_{channel}"))
                .context("Native armor dye scope is missing")?;
            ensure!(index < 32, "Native armor dye scope index exceeds its mask");
            let tag = to.u32(scope_rows[index] + 12)?;
            let scope = native.tag(tag, Some(0x808071F3))?;
            ensure!(
                scope.array(0x88, 16, Some(0x80800090))?.len() == 27,
                "Native armor dye vectors differ"
            );
            let slot = scope.u32(0xB8)?;
            ensure!(
                (1..=9).contains(&slot) && !dyes.iter().any(|d: &DyeScope| d.slot == slot),
                "Native armor dye buffer conflicts with another bank"
            );
            dyes.push(DyeScope {
                tag,
                index: index as u32,
                slot,
                textures: dye_textures(&scope),
            });
        }
        let plated = native_scopes
            .iter()
            .position(|name| name == "gear_plated_textures")
            .and_then(|index| u32::try_from(index).ok())
            .filter(|index| *index < 32);
        let source_scopes = scopes(&from)?;
        let source_index = source_scopes
            .iter()
            .position(|name| name == "transparent")
            .context("Source transparent scope is missing")?;
        let native_index = native_scopes
            .iter()
            .position(|name| name == "transparent")
            .context("Native transparent scope is missing")?;
        ensure!(
            source_index < 32 && native_index < 32,
            "Transparent scope exceeds its mask"
        );
        let source_rows = from.array(0x10, 16, None)?;
        let source_depth = source.read(from.u32(source_rows[source_index] + 12)?)?;
        let native_depth = native.tag(to.u32(scope_rows[native_index] + 12)?, Some(0x808071F3))?;
        ensure!(
            source_depth.array(0x68, 16, Some(0x80800090))?.len() == 6
                && native_depth.array(0x88, 16, Some(0x80800090))?.len() == 6,
            "Transparent scope vector bank differs"
        );
        depth_producer(&source_depth, 0x38, 0x42)?;
        depth_producer(&native_depth, 0x58, 0x43)?;
        irradiance_producer(&source_depth, 0x38, true)?;
        irradiance_producer(&native_depth, 0x58, false)?;
        for (scope, field, texture, bind) in [
            (&source_depth, 0x38, 2, 0x46),
            (native_depth.as_ref(), 0x58, 7, 0x47),
        ] {
            let code = scope.array_range(field, 1, Some(0x80800009))?;
            ensure!(
                scope.0[code]
                    .chunks_exact(5)
                    .any(|row| row[..4] == [0x3F, 3, texture, bind] && row[4] >> 5 == 1),
                "Transparent scene-depth texture producer differs"
            );
        }
        let depth = Depth {
            index: source_index as u32,
            source: source_depth.u32(0x90)?,
            native: native_depth.u32(0xB8)?,
            vectors: 0b0011_1101,
        };
        ensure!(
            (1..=9).contains(&depth.source)
                && (1..=9).contains(&depth.native)
                && !dyes.iter().any(|d| d.slot == depth.native),
            "Transparent depth buffer conflicts with another bank"
        );
        // The transparent scopes bind the light-sample results from extern fields 1 to 3 to
        // pixel textures 12 to 14: source `3F 29 n 46 2B+n`, native `3F 27 n 47 2B+n`.
        let light_samples = [12, 13, 14];
        for (scope, field, extern_, bind) in [
            (&source_depth, 0x38, 0x29, 0x46),
            (native_depth.as_ref(), 0x58, 0x27, 0x47),
        ] {
            let code = scope.array_range(field, 1, Some(0x80800009))?;
            let rows = scope.0[code].chunks_exact(5).collect::<Vec<_>>();
            for (index, slot) in (1u8..).zip(light_samples) {
                ensure!(
                    rows.contains(&&[0x3F, extern_, index, bind, 0x20 | slot as u8][..]),
                    "Transparent light-sample texture producer differs"
                );
            }
        }
        let position = |names: &[String]| names.iter().position(|n| n == "transparent_advanced");
        let source_index =
            position(&source_scopes).context("Source advanced transparent scope is missing")?;
        let native_index =
            position(&native_scopes).context("Native advanced transparent scope is missing")?;
        ensure!(
            source_index < 32 && native_index < 32,
            "Advanced transparent scope exceeds its mask"
        );
        let source_advanced = source.read(from.u32(source_rows[source_index] + 12)?)?;
        let native_advanced =
            native.tag(to.u32(scope_rows[native_index] + 12)?, Some(0x808071F3))?;
        let slot = source_advanced.u32(0x90)?;
        ensure!(
            source_advanced
                .array_range(0x38, 1, Some(0x80800009))?
                .is_empty()
                && native_advanced
                    .array_range(0x58, 1, Some(0x80800009))?
                    .is_empty()
                && source_advanced.array(0x68, 16, Some(0x80800090))?.len() == 8
                && native_advanced.array(0x88, 16, Some(0x80800090))?.len() == 8
                && native_advanced.u32(0xB8)? == slot,
            "Advanced transparent scope differs"
        );
        ensure!(
            (1..=13).contains(&slot)
                && slot != depth.native
                && slot != depth.source
                && !dyes.iter().any(|d| d.slot == slot),
            "Advanced transparent buffer conflicts with another bank"
        );
        let advanced = Advanced {
            index: source_index as u32,
            slot,
        };
        let decal = match (
            source_scopes.iter().position(|name| name == "decal"),
            native_scopes.iter().position(|name| name == "decal"),
        ) {
            (Some(source_index), Some(native_index)) if source_index < 32 => decal_scope(
                &source.read(from.u32(source_rows[source_index] + 12)?)?,
                &*native.tag(to.u32(scope_rows[native_index] + 12)?, Some(0x808071F3))?,
                source_index,
            )?
            .filter(|scope| scope.native != depth.native && scope.native != slot),
            _ => None,
        };
        let scopes = source_scopes
            .into_iter()
            .enumerate()
            .filter_map(|(i, name)| {
                native_scopes
                    .iter()
                    .position(|n| *n == name)
                    .map(|n| (i as u8, n as u8))
            })
            .collect();
        Ok(Self {
            channels,
            scopes,
            dyes: dyes.try_into().ok().context("Native dye banks")?,
            plated,
            depth,
            advanced,
            light_samples,
            decal,
        })
    }

    pub fn scope_mask(&self, source: u32) -> Result<u32> {
        let mut result = 0;
        for bit in 0..32 {
            if source & (1 << bit) != 0 {
                result |= 1
                    << self
                        .scopes
                        .get(&bit)
                        .context("Source render scope has no native equivalent")?;
            }
        }
        Ok(result)
    }
}

/// Channels carrying the Power level: `2C0A60A9` is the level itself under namespace
/// `5F6317D5`, and `0E36F79F` is what the stock rocket launcher bank `8152A4F7` computes from
/// it (0.65 times the level), the same way D1's `80AA2D66` does. D1 sight glows and armor
/// glows read these as object inputs through curves authored for D1's cap.
const POWER_CHANNELS: [u32; 2] = [0x0E36_F79F, 0x2C0A_60A9];
/// D1 Rise of Iron's Power cap over Shadowkeep's current level (400 over 1060).
const POWER_SCALE: f32 = 400.0 / 1060.0;

/// What the source gear-dye extern holds when a draw reads it.
#[derive(Clone, Copy)]
pub(super) enum Dye<'a> {
    /// The draw's own local slot writes every field, storing this color lane at `+40`.
    Selected { dye: &'a Payload, secondary: bool },
    /// The draw's local slot is unset. Source `00885547` writes specular `(0, 0, 1, 0)` and
    /// `00885560` normal W one, over the fields an earlier draw wrote or the zeroed allocation.
    Unset(Option<(&'a Payload, bool)>),
    /// Which earlier draws precede this one depends on the view, so its fields are unknown.
    Unresolved,
}

pub(super) struct Inputs<'a> {
    pub globals: &'a Globals,
    pub dye: Dye<'a>,
    pub plates: &'a [String; 3],
    pub detail: &'a [String; 2],
    pub objects: usize,
    /// The drawing component's input names in order, which object inputs index.
    pub object_channels: &'a [u32],
    pub outputs: usize,
    pub samplers: usize,
    pub stage: u8,
    pub reticle: bool,
    /// Standalone light parameters use the paired source and native light exposure inputs.
    pub light: bool,
}

pub(super) struct Program {
    pub code: Vec<u8>,
    pub constants: Vec<u8>,
    pub textures: BTreeMap<u32, String>,
    /// Renderer globals absent from Shadowkeep retain their source default.
    pub defaulted_globals: Vec<u8>,
    /// Frame extern fields, as texture or vector field operands, that take their source value
    /// without a Shadowkeep producer.
    pub defaulted_frame: Vec<[u8; 2]>,
    /// The texture register that takes the reticle mask, when the stage binds it.
    pub reticle_mask: Option<u32>,
}

impl Program {
    pub(super) fn initialize(&mut self, values: &[u8]) -> Result<()> {
        if self.code.is_empty() && !values.is_empty() {
            // Native 011D8900 returns before mapping or copying the initial bank
            // when the expression is empty. Preserve vector zero while ensuring
            // that the complete initial bank reaches the writable buffer.
            self.constant(
                values
                    .get(..16)
                    .context("Truncated initial material vector")?
                    .try_into()?,
            )?;
            self.code.extend([0x43, 0]);
        }
        Ok(())
    }

    /// The output bank after one evaluation, when the program reads only its own constants.
    /// `values` is the initial bank. Returns `None` for any input, binding or unknown
    /// operation. Arithmetic follows the native interpreter (as `src/expression.rs` in the
    /// application crate): operands in push order, `right` the most recent.
    pub(super) fn constant_outputs(&self, values: &[u8]) -> Option<Vec<[f32; 4]>> {
        self.outputs(values, false, &mut None, &mut 0)
    }

    /// [`Self::constant_outputs`] for a program that also binds textures and samplers, which
    /// leave the vector outputs alone: a texture or sampler load (3F, 4C) pushes a placeholder
    /// that its binding (47, 49) pops.
    /// An object (4D) or global (4E) channel input, or a frame or scope scalar (3C), reads zero,
    /// the value of a channel nothing publishes, and counts in `objects`. `stop` receives the first operation the evaluation does not support.
    pub(super) fn bound_outputs(
        &self,
        values: &[u8],
        stop: &mut Option<u8>,
        objects: &mut usize,
    ) -> Option<Vec<[f32; 4]>> {
        self.outputs(values, true, stop, objects)
    }

    fn outputs(
        &self,
        values: &[u8],
        bindings: bool,
        stop: &mut Option<u8>,
        objects: &mut usize,
    ) -> Option<Vec<[f32; 4]>> {
        let vector = |bytes: &[u8]| -> [f32; 4] {
            std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()))
        };
        let mut outputs = values.chunks_exact(16).map(vector).collect::<Vec<_>>();
        let mut stack: Vec<[f32; 4]> = Vec::new();
        let mut at = 0;
        while at < self.code.len() {
            let op = self.code[at];
            at += 1;
            let lanes = |f: &dyn Fn(f32) -> f32, v: [f32; 4]| v.map(f);
            match op {
                0x34 => {
                    let index = usize::from(*self.code.get(at)?);
                    at += 1;
                    stack.push(vector(self.constants.get(index * 16..index * 16 + 16)?));
                }
                0x43 => {
                    let index = usize::from(*self.code.get(at)?);
                    at += 1;
                    let value = stack.pop()?;
                    if outputs.len() <= index {
                        outputs.resize(index + 1, [0.0; 4]);
                    }
                    outputs[index] = value;
                }
                0x01..=0x04 | 0x08 | 0x09 => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    stack.push(std::array::from_fn(|i| match op {
                        0x01 => a[i] + b[i],
                        0x02 => a[i] - b[i],
                        0x03 => a[i] * b[i],
                        0x04 => a[i] / b[i],
                        0x08 => a[i].min(b[i]),
                        _ => a[i].max(b[i]),
                    }));
                }
                // The rest of the shared arithmetic (the application's `src/expression.rs`),
                // for programs with bindings only, so constant folding keeps its vocabulary.
                0x05 | 0x06 | 0x0A..=0x0F if bindings => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    stack.push(match op {
                        0x05 => std::array::from_fn(|i| a[i] * b[i]),
                        0x06 => std::array::from_fn(|i| a[i] + b[i]),
                        0x0A => std::array::from_fn(|i| f32::from(a[i] <= b[i])),
                        0x0B => [(a[0] * b[0] + a[2] * b[2]) + (a[1] * b[1] + a[3] * b[3]); 4],
                        0x0C => [a[0], b[0], b[1], b[2]],
                        0x0D => [a[0], a[1], b[0], b[1]],
                        0x0E => [a[0], a[1], a[2], b[0]],
                        // One cubic (the right operand's four coefficients) at each lane's time.
                        _ => a.map(|t| (b[0] * t + b[1]) * (t * t) + (b[2] * t + b[3])),
                    });
                }
                0x14 if bindings => {
                    let c = stack.pop()?;
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    stack.push(std::array::from_fn(|i| {
                        let width = a[i] - b[i];
                        let weight = if width.abs() > 0.0001 {
                            ((c[i] - b[i]) / width).clamp(0.0, 1.0)
                        } else {
                            1.0
                        };
                        (3.0 - 2.0 * weight) * (weight * weight)
                    }));
                }
                0x07 | 0x16..=0x1A | 0x1E | 0x1F | 0x24 | 0x25 | 0x26 if bindings => {
                    let v = stack.pop()?;
                    let turn = |x: f32| (x * std::f32::consts::TAU).sin();
                    stack.push(match op {
                        0x07 => lanes(&|x| f32::from(x == 0.0), v),
                        0x16 => lanes(&|x| if x == 0.0 { x } else { x.signum() }, v),
                        0x17 => lanes(&f32::floor, v),
                        0x18 => lanes(&f32::ceil, v),
                        0x19 => lanes(&f32::round_ties_even, v),
                        0x1A => lanes(&|x| x - x.floor(), v),
                        0x1E => lanes(&turn, v),
                        0x1F => lanes(&|x| turn(x + 0.25), v),
                        0x24 => lanes(&f32::exp2, v),
                        0x25 => lanes(&f32::log2, v),
                        _ => [(v[0] * v[0] + v[2] * v[2] + v[1] * v[1] + v[3] * v[3]).sqrt(); 4],
                    });
                }
                0x1B | 0x1C | 0x20 | 0x27 if bindings => {
                    let v = stack.pop()?;
                    let turn = |x: f32| (x * std::f32::consts::TAU).sin();
                    stack.push(match op {
                        0x1B | 0x1C => {
                            let squares = v.map(|x| x * x);
                            let length = if op == 0x1C {
                                (squares[0] + squares[1] + squares[2]).sqrt()
                            } else {
                                squares.iter().sum::<f32>().sqrt()
                            };
                            if length == 0.0 {
                                [0.0; 4]
                            } else {
                                v.map(|x| x / length)
                            }
                        }
                        0x20 => [turn(v[0]), turn(v[0] + 0.25), turn(v[1]), turn(v[1] + 0.25)],
                        _ => lanes(&|x| (x - x.round_ties_even()).abs() * 2.0, v),
                    });
                }
                0x22 if bindings => {
                    let mask = *self.code.get(at)?;
                    at += 1;
                    let v = stack.pop()?;
                    stack.push(std::array::from_fn(|i| {
                        v[usize::from((mask >> (6 - 2 * i)) & 3)]
                    }));
                }
                // Curves over constant rows: linear (35, 36 clamped), splines (37, 38 and 39
                // with a fallback below the first knot) and gradients (3A, 3B).
                0x35..=0x3B if bindings => {
                    let index = usize::from(*self.code.get(at)?);
                    at += 1;
                    let count = match op {
                        0x35 | 0x36 => 2,
                        0x37 => 5,
                        0x38 | 0x39 => 10,
                        0x3A => 6,
                        _ => 11,
                    };
                    let rows = (index..index + count)
                        .map(|row| self.constants.get(row * 16..row * 16 + 16).map(vector))
                        .collect::<Option<Vec<_>>>()?;
                    let input = stack.pop()?;
                    let value = match op {
                        0x35 | 0x36 => std::array::from_fn(|i| {
                            let value = rows[0][i] + (rows[1][i] - rows[0][i]) * input[i];
                            if op == 0x36 {
                                value.clamp(0.0, 1.0)
                            } else {
                                value
                            }
                        }),
                        0x37 | 0x38 => spline(input, &rows, None)?,
                        0x39 => {
                            let fallback = stack.pop()?;
                            spline(input, &rows, Some(fallback))?
                        }
                        _ => gradient(input, &rows)?,
                    };
                    stack.push(value);
                }
                // Object (4D) and global (4E) channel inputs, and frame or scope scalars (3C,
                // time among them).
                0x4D | 0x4E | 0x3C if bindings => {
                    at += if op == 0x3C { 2 } else { 1 };
                    *objects += 1;
                    stack.push([0.0; 4]);
                }
                0x10..=0x13 => {
                    let c = stack.pop()?;
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    stack.push(std::array::from_fn(|i| match op {
                        0x10 => a[i] + c[i] * (b[i] - a[i]),
                        0x11 => (a[i] + c[i] * (b[i] - a[i])).clamp(0.0, 1.0),
                        0x12 => a[i] * b[i] + c[i],
                        _ => a[i].max(b[i]).min(c[i]),
                    }));
                }
                0x15 | 0x1D | 0x21 | 0x23 => {
                    let v = stack.pop()?;
                    stack.push(match op {
                        0x15 => lanes(&f32::abs, v),
                        0x1D => lanes(&|x| -x, v),
                        0x21 => [v[0]; 4],
                        _ => lanes(&|x| x.clamp(0.0, 1.0), v),
                    });
                }
                0x3F if bindings => {
                    at += 2;
                    stack.push([0.0; 4]);
                }
                0x4C if bindings => {
                    at += 1;
                    stack.push([0.0; 4]);
                }
                0x47 | 0x49 if bindings => {
                    at += 1;
                    stack.pop()?;
                }
                _ => {
                    *stop = Some(op);
                    return None;
                }
            }
        }
        (stack.is_empty() && outputs.iter().flatten().all(|v| v.is_finite())).then_some(outputs)
    }

    fn constant(&mut self, value: [u8; 16]) -> Result<()> {
        let index = self
            .constants
            .chunks_exact(16)
            .position(|v| v == value)
            .unwrap_or(self.constants.len() / 16);
        let encoded = u8::try_from(index).context("Translated material exceeds 256 constants")?;
        if index == self.constants.len() / 16 {
            self.constants.extend(value);
        }
        self.code.extend([0x34, encoded]);
        Ok(())
    }
}

fn vector(values: [f32; 4]) -> [u8; 16] {
    let mut bytes = [0; 16];
    for (chunk, value) in bytes.chunks_exact_mut(4).zip(values) {
        chunk.copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

pub(super) fn operand_bytes(op: u8) -> Result<usize> {
    Ok(match op {
        0x01..=0x21 | 0x23..=0x33 => 0,
        0x22 | 0x34..=0x3B | 0x41..=0x47 | 0x49..=0x4B => 1,
        0x3C..=0x40 => 2,
        _ => anyhow::bail!("Unsupported D1 expression opcode {op:02X}"),
    })
}

pub(super) fn translate(code: &[u8], constants: Vec<u8>, inputs: &Inputs<'_>) -> Result<Program> {
    translate_in(code, constants, inputs, Mode::Equipment)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Equipment,
    Particle,
    Quad,
}

/// Particle publishers supply the emitter packet, compact draw values and model transform.
/// Their bindings are distinct from equipment inputs even when both use the same VM.
pub(super) fn particle(code: &[u8], constants: Vec<u8>, inputs: &Inputs<'_>) -> Result<Program> {
    translate_in(code, constants, inputs, Mode::Particle)
}

/// A render quad's material (`sequence::quad`) translates as a particle material's does, and
/// also reads the quad's placement. Rise of Iron keeps it in the dynamic decal extern 48
/// (Charm `TfxExternD1` `DynamicDecal`): every source quad vertex program adds vector 0 to the
/// vertex position and turns it by the quaternion in vector 1. Shadowkeep moved both vectors to
/// the decal set transform extern 45 (`TfxExternD2` `DecalSetTransform`): the stock decal scope
/// (80B356DE) reads them with the same source words into its rows 4 and 5, which the stock quad
/// vertex shader (80FDAC47) adds and turns by. The native dynamic decal extern 46 holds a fade
/// scalar instead, which stock quads read as float 0 to cull a faded quad.
pub(super) fn quad(code: &[u8], constants: Vec<u8>, inputs: &Inputs<'_>) -> Result<Program> {
    translate_in(code, constants, inputs, Mode::Quad)
}

#[allow(clippy::cognitive_complexity)]
fn translate_in(
    code: &[u8],
    constants: Vec<u8>,
    inputs: &Inputs<'_>,
    mode: Mode,
) -> Result<Program> {
    let particle = mode != Mode::Equipment;
    ensure!(
        constants.len().is_multiple_of(16) && constants.len() / 16 <= 256,
        "Invalid source expression constants"
    );
    let mut result = Program {
        code: Vec::new(),
        constants,
        textures: BTreeMap::new(),
        defaulted_globals: Vec::new(),
        defaulted_frame: Vec::new(),
        reticle_mask: None,
    };
    let mut at = 0;
    // The translated instructions that left a loaded object input on top of the stack.
    let mut divisor = Vec::new();
    while at < code.len() {
        let op = code[at];
        at += 1;
        let size = operand_bytes(op)?;
        let args = code
            .get(at..at + size)
            .context("Truncated D1 material expression")?;
        at += size;
        let top = std::mem::take(&mut divisor);
        match op {
            0x3F => {
                ensure!(
                    code.get(at) == Some(&0x46),
                    "Source equipment texture has a nonlocal binding"
                );
                let slot = *code
                    .get(at + 1)
                    .context("Truncated equipment texture binding")?;
                ensure!(
                    slot >> 5 == inputs.stage,
                    "Source texture binds another shader stage"
                );
                if args == [75, 12] {
                    ensure!(
                        inputs.reticle && inputs.stage == 1,
                        "Source reticle mask is unavailable in this pass"
                    );
                    result.code.extend([0x3F, 0x49, 12, 0x47, slot]);
                    result.reticle_mask = Some(u32::from(slot & 31));
                    at += 2;
                    continue;
                }
                if matches!(args, [3, 2 | 8]) {
                    ensure!(
                        inputs.stage == 1,
                        "Scene textures are only validated for pixel stages"
                    );
                    // Original render-pass writers publish depth at +10/+38 and stencil
                    // at +40/+78. Texture operands address eight-byte fields.
                    let field = if args[1] == 2 { 7 } else { 15 };
                    result.code.extend([0x3F, 3, field, 0x47, slot]);
                    at += 2;
                    continue;
                }
                if matches!(args, [1, 16 | 17]) {
                    // Every frame extern Rise of Iron builds is 0x170 bytes, zeroed by its
                    // allocation, and no traced writer fills +80 or +88, so these fields bind the
                    // null resource, as an absent detail texture does.
                    result.constant([0; 16])?;
                    result.code.extend([0x47, slot]);
                    result.defaulted_frame.push([args[0], args[1]]);
                    at += 2;
                    continue;
                }
                let symbol = match args {
                    [25, index @ 0..=2] => &inputs.plates[usize::from(*index)],
                    [27, index @ 0..=1] => &inputs.detail[usize::from(*index)],
                    _ => anyhow::bail!("Unsupported source equipment texture {args:?}"),
                };
                if symbol.is_empty()
                    && let [27, index @ 0..=1] = args
                    && match inputs.dye {
                        Dye::Selected { dye, .. } | Dye::Unset(Some((dye, _))) => {
                            dye.u32(0x60 + usize::from(*index) * 4)? == u32::MAX
                        }
                        Dye::Unset(None) => true,
                        Dye::Unresolved => anyhow::bail!(
                            "Source draw reads an unset dye slot whose earlier dye depends on the view"
                        ),
                    }
                {
                    // Source 008C4080 writes a null resource for an absent tag. When no earlier
                    // draw wrote a dye, the gear extern retains the null pointers from allocator
                    // 00855E80. Native 34 pushes its raw vector and 47 binds its low qword.
                    result.constant([0; 16])?;
                    result.code.extend([0x47, slot]);
                    at += 2;
                    continue;
                }
                ensure!(
                    !symbol.is_empty(),
                    "Source material has no required equipment texture"
                );
                result.textures.insert(u32::from(slot & 31), symbol.clone());
                at += 2;
            }
            0x3D => {
                if mode == Mode::Quad
                    && let [48, field] = args
                {
                    ensure!(
                        *field < 2,
                        "Source quad placement vector {field} has no native field"
                    );
                    result.code.extend([op, 45, *field]);
                    continue;
                }
                if particle && let [24, vector @ 0..=7] = args {
                    // The source draw publisher copies its emitter packet to extern 24.
                    // The native publisher copies the same ordered bytes to extern 25.
                    result.code.extend([op, 25, *vector]);
                    continue;
                }
                if args == [3, 0] {
                    // Both checked transparent scopes consume the same depth vector.
                    result.code.extend([0x3D, 3, 0]);
                    continue;
                }
                if let [75, field @ 4..=5] = args {
                    ensure!(
                        inputs.reticle,
                        "Source reticle viewport is unavailable in this pass"
                    );
                    result.code.extend([0x3D, 0x49, *field]);
                    continue;
                }
                let value = match args {
                    // Normal production rendering with the source dye-debug display disabled.
                    [31, 0] => vector([0., 1., 1., 1.]),
                    // Frame vector 19 holds the scene's wind, which 008B11F0 copies from the
                    // scene's wind record and zeroes without one. No traced writer fills vector 21,
                    // which every frame extern's allocation zeroes. Shadowkeep has no established
                    // counterpart, so both take the zero of a frame without wind.
                    [1, field @ (19 | 21)] => {
                        result.defaulted_frame.push([1, *field]);
                        [0; 16]
                    }
                    [27, index @ 1..=5] => match inputs.dye {
                        Dye::Unset(_) if *index == 2 => vector([0., 0., 1., 0.]),
                        Dye::Selected { dye, secondary } | Dye::Unset(Some((dye, secondary))) => {
                            let offset = match *index {
                                1 => 0x70,
                                2 => 0x50,
                                3 => 0x80,
                                4 => {
                                    if secondary {
                                        0xA0
                                    } else {
                                        0x90
                                    }
                                }
                                // Source 00884FE0 stores the secondary color at +50 whichever
                                // lane the dye byte selects for +40.
                                5 => 0xA0,
                                _ => unreachable!(),
                            };
                            let mut value = dye.bytes::<16>(offset)?;
                            // The source producer overwrites stored normal W with the missing-dye flag.
                            if *index == 3 {
                                let missing = matches!(inputs.dye, Dye::Unset(_));
                                value[12..]
                                    .copy_from_slice(&f32::from(u8::from(missing)).to_le_bytes());
                            }
                            value
                        }
                        // Fresh gear externs are zeroed. Source 00885547 sets specular to
                        // (0, 0, 1, 0), then 00885560 sets normal W to one for a missing dye.
                        Dye::Unset(None) => match *index {
                            3 => vector([0., 0., 0., 1.]),
                            _ => [0; 16],
                        },
                        Dye::Unresolved => {
                            ensure!(*index == 3, "Source material needs an absent equipment dye");
                            vector([0., 0., 0., 1.])
                        }
                    },
                    _ => anyhow::bail!("Unsupported source equipment vector {args:?}"),
                };
                result.constant(value)?;
            }
            0x3C => match args {
                [48, field @ 0..=7] if mode == Mode::Quad => result.code.extend([op, 45, *field]),
                [24, scalar @ 0..=31] if particle => {
                    result.code.extend([op, 25, *scalar]);
                }
                [26, scalar @ 8..=13] if particle => {
                    // Source draw values +20..+37 move to native +110..+127. These
                    // are scalar indices, independent of the named scope-mask bits.
                    result.code.extend([op, 26, scalar + 60]);
                }
                [4, 64] | [1, 7] if inputs.light => result.code.extend([op, args[0], args[1]]),
                // Frame scalars 0, 1 and 4 keep their fields. Where a source program reads scalar
                // 4, a native program of the same decoded shape reads it at the same instruction
                // 60 of 65 times, as scalar 0 does 525 times.
                [1, 0 | 1 | 4] => result.code.extend([op, args[0], args[1]]),
                // The inspected D1 frame producer writes zero to this fade input.
                [1, 28] => result.constant([0; 16])?,
                _ => anyhow::bail!("Untranslated source frame input {args:?}"),
            },
            // The source and native view producers retain these matrix blocks at
            // extern byte offsets 0x20, 0x60 and 0x120 despite camera layout changes.
            0x3E if matches!(args, [2, 2 | 6 | 18]) => result.code.extend([op, 2, args[1]]),
            0x3E if particle && args == [8, 0] => result.code.extend([op, 8, 0]),
            0x3E | 0x40 => anyhow::bail!("Untranslated source matrix or integer extern {args:?}"),
            0x04 if !top.is_empty() => {
                // Both interpreters return infinity or NaN for a zero divisor, and source
                // materials divide by object inputs the D1 runtime always supplied, such as
                // magazine capacity. An inherited channel without a native publisher reads zero,
                // so a zero object divisor yields zero instead, the value the checked saturating
                // consumers produce for 0 / 0. Nonzero divisors divide unchanged.
                result.code.extend(&top);
                result.code.extend([0x07, 0x01, 0x04]);
                result.constant(vector([1.0; 4]))?;
                result.code.extend(&top);
                result.code.extend([0x07, 0x02, 0x03]);
            }
            0x4A => {
                ensure!(
                    usize::from(args[0]) < inputs.objects,
                    "Source object input exceeds its declared table"
                );
                let start = result.code.len();
                result.code.extend([0x4D, args[0]]);
                // The stock weapon bank derives channel 0E36F79F from the Power level
                // (0.65 times the level, normalised against 500 by the sight-glow curves,
                // which cap at 2.0). D1 authored those curves for its 400 cap; Shadowkeep's
                // level is 1060, so the loaded value is scaled back into D1's range.
                if inputs
                    .object_channels
                    .get(usize::from(args[0]))
                    .is_some_and(|name| POWER_CHANNELS.contains(name))
                {
                    result.constant(vector([POWER_SCALE; 4]))?;
                    result.code.push(0x03);
                }
                divisor = result.code[start..].to_vec();
            }
            // A broadcast or lane permutation keeps a loaded object input on top.
            0x21 | 0x22 if !top.is_empty() => {
                result.code.push(op);
                result.code.extend(args);
                divisor = top;
                divisor.push(op);
                divisor.extend(args);
            }
            0x4B => match inputs
                .globals
                .channels
                .get(&args[0])
                .context("Source global channel is absent")?
            {
                Channel::Native(index) => result.code.extend([0x4E, *index]),
                Channel::SourceDefault(value) => {
                    result.constant(*value)?;
                    if !result.defaulted_globals.contains(&args[0]) {
                        result.defaulted_globals.push(args[0]);
                    }
                }
            },
            0x41..=0x45 => {
                if op <= 0x43 {
                    ensure!(
                        usize::from(args[0]) < inputs.outputs,
                        "Expression output exceeds source constant buffer"
                    );
                }
                result.code.extend([op + 1, args[0]]);
            }
            0x46 => anyhow::bail!("Source texture binding lacks a validated producer"),
            0x47 => {
                ensure!(
                    args[0] >> 5 == inputs.stage,
                    "Sampler binds another shader stage"
                );
                result.code.extend([0x49, args[0]]);
            }
            0x49 => {
                ensure!(
                    usize::from(args[0]) < inputs.samplers,
                    "Source sampler exceeds resource table"
                );
                result.code.extend([0x4C, args[0]]);
            }
            _ => {
                if (0x34..=0x3B).contains(&op) {
                    ensure!(
                        usize::from(args[0]) < result.constants.len() / 16,
                        "Source expression constant exceeds its table"
                    );
                }
                result.code.push(op);
                result.code.extend(args);
            }
        }
    }
    Ok(result)
}

/// The native spline of the shared expression arithmetic (the application's
/// `src/expression/math.rs`): one or two groups of cubic coefficients, then their knots.
fn spline(input: [f32; 4], rows: &[[f32; 4]], fallback: Option<[f32; 4]>) -> Option<[f32; 4]> {
    let groups = match rows.len() {
        5 => 1,
        10 => 2,
        _ => return None,
    };
    let knots = &rows[groups * 4..];
    let ordered = knots.iter().flatten().copied().collect::<Vec<_>>();
    if ordered.windows(2).any(|pair| pair[0] > pair[1]) {
        return None;
    }
    let evaluate = |group: usize| {
        let base = group * 4;
        let active: [bool; 4] = std::array::from_fn(|i| knots[group][i] <= input[i]);
        let bits = (0..4).fold(0, |bits, lane| {
            if active[lane] == active.get(lane + 1).copied().unwrap_or(false) {
                return bits;
            }
            let time = input[lane];
            let high = rows[base][lane] * time + rows[base + 1][lane];
            let low = rows[base + 2][lane] * time + rows[base + 3][lane];
            bits ^ (high * (time * time) + low).to_bits()
        });
        [f32::from_bits(bits); 4]
    };
    Some(if groups == 2 && input[0] >= knots[1][0] {
        evaluate(1)
    } else if let Some(value) = fallback.filter(|_| input[0] < knots[0][0]) {
        value
    } else {
        evaluate(0)
    })
}

/// The native gradient of the shared expression arithmetic: a base row, one or two groups of
/// four channel rows, then their segment bounds.
fn gradient(input: [f32; 4], rows: &[[f32; 4]]) -> Option<[f32; 4]> {
    let groups = match rows.len() {
        6 => 1,
        11 => 2,
        _ => return None,
    };
    let knots = rows[1 + groups * 4..]
        .iter()
        .flatten()
        .copied()
        .collect::<Vec<_>>();
    if knots.windows(2).any(|pair| pair[0] > pair[1]) {
        return None;
    }
    let segment = |input: f32, start: f32, end: f32| {
        let width = end - start;
        if width.abs() > 0.0001 {
            ((input - start) / width).clamp(0.0, 1.0)
        } else {
            f32::from(input >= start)
        }
    };
    let weights = (0..groups)
        .map(|group| {
            std::array::from_fn::<_, 4, _>(|lane| {
                let index = group * 4 + lane;
                segment(
                    input[lane],
                    knots[index],
                    knots.get(index + 1).copied().unwrap_or(1.0),
                )
            })
        })
        .collect::<Vec<_>>();
    let mut result = rows[0];
    for (channel, value) in result.iter_mut().enumerate() {
        let terms: [f32; 4] = std::array::from_fn(|lane| {
            let low = rows[1 + channel][lane] * weights[0][lane];
            if groups == 2 {
                low + rows[5 + channel][lane] * weights[1][lane]
            } else {
                low
            }
        });
        *value += (terms[0] + terms[2]) + (terms[1] + terms[3]);
    }
    Some(result)
}
