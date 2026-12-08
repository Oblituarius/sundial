//! Complete native effect owners for Rise of Iron sequencers.
//!
//! A native sequence owner keeps its envelope's provider wrapper, lifecycle and registration
//! storage. Controls, events, scalar inputs, locators and root policy all come from the source.
//! Rise of Iron `3B5750/3B5B10/3B9860` and Shadowkeep `58ADB0/58FC90/58B9A0` read the root
//! fields with the same roles:
//!
//! | Role | Source | Native |
//! | --- | --- | --- |
//! | Entry selector | `+2C0` | `+2D0` |
//! | Root predicate | `+2C8` | `+2D8` |
//! | Automatic start | Boolean `+2C4` | `+2E0` bit 0 |
//! | Owner retirement on completion | Boolean `+2D0` | `+2E0` bit 1 |
//! | Extra activation service | Boolean `+2D3` | `+2E0` bit 2 |
//! | Update bytes | `+2D1`, `+2D2` | `+2E1`, `+2E2` |
//!
//! Native `+2E3` counts a native-only update loop, gated by bits 4 and 5. It stays zero. No
//! consumer of native bit 3 was found in the sequence code, so the envelope's value is kept.
use super::{locator::Locators, *};
use crate::{
    d1_roi::Source,
    presentation::append,
    tiger::{allocation::Row, instance},
};
use serde_json::{Value, json};

const INPUT_ROW: u32 = 0x86374C3C;
const OUTPUT_ROW: u32 = 771_384_421;
const LOCATOR_ROW: u32 = 0x846F_DE3F;
const AUXILIARY_ROW: u32 = 0xCA95_F655;

pub struct Owner {
    source: Payload,
    plan: Plan,
    locators: Locators,
    inputs: Vec<u32>,
    /// Connected scalar inputs owned by the sequence's embedded input owner. Source keeps
    /// them at definition `+2A8`, parented by the owner paired at `+260`. Native keeps them at
    /// definition `+2B8` and instance `+220`, parented by the embedded object at `+200`.
    auxiliary: Vec<u32>,
    root: [u8; 3],
}

/// A native owner and allocation pair, with every private reference left unresolved.
pub struct Written {
    pub owner: Payload,
    pub allocation: Payload,
    /// Payload offsets of unresolved words and their private symbols, after sealing.
    pub patches: Vec<(usize, String)>,
    pub prepared: Prepared,
    /// Each source scalar input name with its native definition offset, main inputs in source
    /// order followed by auxiliary inputs in source order.
    pub inputs: Vec<(u32, usize)>,
    /// The native-only main input of `Bindings::scale`, with its definition offset, which the
    /// containing graph connects.
    pub native_inputs: Vec<(u32, usize)>,
}

fn pair(p: &mut Payload, owner: u32, i: usize, d: usize, ic: u32, dc: u32) -> Result<()> {
    for (at, class, twin) in [(i, dc, d), (d, ic, i)] {
        put(&mut p.0, at, &owner.to_le_bytes())?;
        put(&mut p.0, at + 4, &class.to_le_bytes())?;
        put(&mut p.0, at + 8, &u64::try_from(twin)?.to_le_bytes())?;
    }
    Ok(())
}

impl Owner {
    pub fn read(source: &Source, owner: &Payload, omitted: &BTreeSet<(u32, u32)>) -> Result<Self> {
        let plan = Plan::read_omitting(source, owner, omitted)?;
        let mut locators = Locators::read(owner)?;
        if let Some(origin) = plan.origin() {
            ensure!(
                locators.add_origin()? == origin,
                "Source table origin locator ordinal differs"
            );
        }
        let definition = owner.pointer(24)?;
        ensure!(
            owner
                .array(
                    definition + crate::d1_roi::platform::sequence(0x190),
                    crate::d1_roi::platform::field(56, 48),
                    Some(0x80800788),
                )?
                .is_empty(),
            "Source effect sequence publishes numeric outputs"
        );
        let names = |field| {
            owner
                .array(
                    definition + crate::d1_roi::platform::sequence(field),
                    crate::d1_roi::platform::input_row().0,
                    Some(0x80800927),
                )?
                .into_iter()
                .map(|row| owner.u32(row + crate::d1_roi::platform::input_row().1))
                .collect::<Result<Vec<_>>>()
        };
        let inputs = names(0x1A0)?;
        let auxiliary = names(0x2A8)?;
        let mut flags = 0;
        for (bit, field) in [(0, 0x2C4), (1, 0x2D0), (2, 0x2D3)] {
            let value = owner.u8(definition + crate::d1_roi::platform::sequence(field))?;
            ensure!(value <= 1, "Source sequence root Boolean differs");
            flags |= value << bit;
        }
        // Topology translation owns the entry selector and root predicate.
        ensure!(
            owner.u32(definition + crate::d1_roi::platform::sequence(0x2C0))? == 0,
            "Source sequence starts at a different root selector"
        );
        let locator_count = locators.count();
        for index in plan.particle_locators() {
            ensure!(
                usize::from(index) < locator_count,
                "Source particle locator is undeclared"
            );
        }
        source.unchanged()?;
        Ok(Self {
            source: owner.clone(),
            plan,
            locators,
            inputs,
            auxiliary,
            root: [
                flags,
                owner.u8(definition + crate::d1_roi::platform::sequence(0x2D1))?,
                owner.u8(definition + crate::d1_roi::platform::sequence(0x2D2))?,
            ],
        })
    }

    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    pub fn inputs(&self) -> &[u32] {
        &self.inputs
    }

    /// Source scalar input definitions, main inputs then auxiliary inputs, in the order of the
    /// written owner's inputs. Graph connection rows name these offsets.
    pub fn definitions(&self) -> Result<Vec<usize>> {
        let definition = self.source.pointer(24)?;
        let stride = crate::d1_roi::platform::input_row().0;
        let mut rows = self.source.array(
            definition + crate::d1_roi::platform::sequence(0x1A0),
            stride,
            Some(0x80800927),
        )?;
        rows.extend(self.source.array(
            definition + crate::d1_roi::platform::sequence(0x2A8),
            stride,
            Some(0x80800927),
        )?);
        Ok(rows)
    }

    pub fn locator_count(&self) -> usize {
        self.locators.count()
    }

    pub fn evidence(&self) -> Value {
        json!({"inputs":self.inputs,"auxiliary_inputs":self.auxiliary,
            "locators":self.locators.count(),
            "root":{"flags":self.root[0],"update":[self.root[1],self.root[2]]},
            "omitted":self.plan.omitted().into_iter()
                .map(|((class, kind), count)| json!({"class":class,"kind":kind,"count":count}))
                .collect::<Vec<_>>()})
    }

    /// Rebuild a native envelope as this source sequence. `inputs` supplies a native scalar
    /// input row pair when the envelope has none. Locator ordinals keep their source order.
    /// The result is sealed so the loader copies every appended runtime row.
    pub fn write(
        &self,
        template: &Payload,
        allocation: &Payload,
        inputs: &Payload,
        envelopes: &[Payload],
        bindings: &Bindings,
    ) -> Result<Written> {
        let i = template.pointer(16)?;
        let d = template.pointer(24)?;
        let owner = template.u32(i)?;
        ensure!(
            template.u32(i - 4)? == 0x808084D7
                && template.u32(d - 4)? == 0x808084E9
                && template.u64(i + 8)? == d as u64
                && template.u64(d + 8)? == i as u64
                && template.u32(d)? == owner
                && template.u64(0)? == template.0.len() as u64,
            "Native effect envelope is not an unsealed sequence pair"
        );
        ensure!(
            bindings
                .locators
                .iter()
                .all(|(&from, &to)| from == to && usize::from(from) < self.locators.count()),
            "Translated locators keep their source ordinals"
        );
        let mut output = template.clone();
        // Numeric outputs have no source counterpart in this form.
        put(&mut output.0, d + 0x178, &[0; 16])?;
        put(&mut output.0, i + 0xC0, &[0; 16])?;
        let ii = inputs.pointer(16)?;
        let id = inputs.pointer(24)?;
        // A native-only scale input follows the source's main inputs (see `Scale`).
        if let Some(scale) = &bindings.scale {
            ensure!(
                scale.index as usize == self.inputs.len() && !self.inputs.contains(&scale.name),
                "Native scale input does not follow the source's main inputs"
            );
        }
        let main = self
            .inputs
            .iter()
            .copied()
            .chain(bindings.scale.as_ref().map(|scale| scale.name))
            .collect::<Vec<_>>();
        let defaults = if main.is_empty() && self.auxiliary.is_empty() {
            None
        } else {
            let row = *inputs
                .array(id + 0x188, 40, Some(0x80809789))?
                .first()
                .context("Native scalar input envelope is absent")?;
            let instance = usize::try_from(inputs.u64(row + 8)?)?;
            ensure!(
                inputs.u32(row + 4)? == 0x80809788
                    && inputs.u32(instance + 4)? == 0x80809789
                    && instance > ii,
                "Native scalar input envelope pair differs"
            );
            Some((inputs.bytes::<96>(instance)?, inputs.bytes::<40>(row)?))
        };
        let mut rows = Vec::new();
        let mut written_inputs = Vec::new();
        let mut native_inputs = Vec::new();
        // Main inputs belong to the sequence instance. Auxiliary inputs name the embedded
        // input owner at instance +200 as their parent, as Shadowkeep sequences do.
        for (names, runtime_field, definition_field, parent) in [
            (&main, i + 0xD0, d + 0x188, i),
            (&self.auxiliary, i + 0x220, d + 0x2B8, i + 0x200),
        ] {
            let count = names.len();
            let (runtime_row, definition_row) = match defaults {
                Some(defaults) if count > 0 => defaults,
                _ => {
                    put(&mut output.0, runtime_field, &[0; 16])?;
                    put(&mut output.0, definition_field, &[0; 16])?;
                    continue;
                }
            };
            append(
                &mut output.0,
                runtime_field,
                0x80809788,
                &runtime_row.repeat(count),
                96,
            )?;
            append(
                &mut output.0,
                definition_field,
                0x80809789,
                &definition_row.repeat(count),
                40,
            )?;
            for (index, ((runtime, definition), &name)) in output
                .array(runtime_field, 96, Some(0x80809788))?
                .into_iter()
                .zip(output.array(definition_field, 40, Some(0x80809789))?)
                .zip(names)
                .enumerate()
            {
                pair(
                    &mut output,
                    owner,
                    runtime,
                    definition,
                    0x80809788,
                    0x80809789,
                )?;
                crate::tiger::sequence::relative(&mut output, runtime + 16, parent)?;
                put(&mut output.0, definition + 32, &name.to_le_bytes())?;
                if runtime_field == i + 0xD0 && index >= self.inputs.len() {
                    native_inputs.push((name, definition));
                } else {
                    written_inputs.push((name, definition));
                }
            }
        }
        if !main.is_empty() {
            rows.push(Row::named(INPUT_ROW, 0x80809788, main.len(), Vec::new()));
        }
        if !self.auxiliary.is_empty() {
            rows.push(Row::named(
                AUXILIARY_ROW,
                u32::MAX,
                0,
                vec![Row::named(
                    0xFC39_56AD,
                    0x80809788,
                    self.auxiliary.len(),
                    Vec::new(),
                )],
            ));
        }
        rows.push(self.locators.write(&mut output)?);
        output.0[d + 0x2E0] = (output.0[d + 0x2E0] & 0x08) | self.root[0];
        output.0[d + 0x2E1] = self.root[1];
        output.0[d + 0x2E2] = self.root[2];
        output.0[d + 0x2E3] = 0;
        let mut storage = allocation.clone();
        Row::replace(
            &rows,
            &mut storage,
            32,
            &[INPUT_ROW, OUTPUT_ROW, LOCATOR_ROW, AUXILIARY_ROW],
        )?;
        let size = u64::try_from(output.0.len())?;
        put(&mut output.0, 0, &size.to_le_bytes())?;
        let prepared =
            self.plan
                .write(&self.source, &mut output, &mut storage, envelopes, bindings)?;
        let size = u64::try_from(storage.0.len())?;
        put(&mut storage.0, 0, &size.to_le_bytes())?;
        // The owner tag stays the envelope's until the containing graph assigns a private one.
        let mut patches = prepared
            .resources
            .iter()
            .map(|patch| json!({"offset":patch.offset,"symbol":patch.symbol}))
            .collect::<Vec<_>>();
        let end = output.0.len();
        // The game copies an owner's instance per play up to the definition its instance names
        // (+8), not the header's (+18). Sealing appends a copy of the record stream with a new
        // definition after the grown storage but keeps that reference on the template's, so a
        // play copied only the template's instance span: every converted sequence's event
        // runtime state and locator storage lay outside it (Raze-Lighter's heavy named 0xB40 for
        // its definition at 0x8E40), and none of their decals drew while byte-identical stock
        // events did (2026-11-29). Every stock sequence names its own definition there.
        let sealed = instance::seal_span(&mut output, &mut patches, end)?;
        if let Some(sealed) = sealed
            && crate::d1_roi::platform::ps4()
        {
            let delta = repoint_sealed(&mut output, &sealed)?;
            // The containing graph connects inputs by definition offset, and the game binds the
            // instance row that definition names. Raze-Lighter's heavy connected the original
            // definitions, whose rows now name copies outside the play span: its live input rows
            // stayed unbound and its first gate read tag FFFFFFFF (crash 2026-11-29).
            for (_, definition) in written_inputs.iter_mut().chain(native_inputs.iter_mut()) {
                *definition = sealed_input(&output, *definition, delta)?;
            }
        }
        let patches = patches
            .into_iter()
            .map(|patch| {
                Ok((
                    usize::try_from(patch["offset"].as_u64().context("Sealed patch offset")?)?,
                    patch["symbol"]
                        .as_str()
                        .context("Sealed patch symbol")?
                        .to_owned(),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Written {
            owner: output,
            allocation: storage,
            patches,
            prepared,
            inputs: written_inputs,
            native_inputs,
        })
    }
}

/// Point every instance-side reference of a sealed sequence at the sealed definition's records.
///
/// Instance and definition records reference each other as `{owner, class, u64 offset}`: the
/// owner's instance and its definition, nested objects (a sequence's `808072C7` instance and
/// `808072CB` definition), and each event's or control's runtime half and its record. Sealing
/// copied the definition-side records `delta` bytes later, and the copies still name the
/// instance-side records. Moving only the owner's reference broke compiled registrations, which
/// resolve a nested object through the copied definition and demand that its instance names it
/// back (`tiger::entity::compiled`). So each reference whose target lies in the copied span and
/// names it back moves to the target's copy, when that copy names it back too: stock sequences
/// keep every such reference inside their definition. A record of the original definition that
/// matches moves as well, to a dead copy of its instance record, so references from outside
/// the owner must name the sealed definition's records (`sealed_input`). Returns the copy delta.
fn repoint_sealed(output: &mut Payload, sealed: &Value) -> Result<usize> {
    let field = |name: &str| -> Result<usize> {
        Ok(usize::try_from(
            sealed[name]
                .as_u64()
                .with_context(|| format!("Sealed sequence {name}"))?,
        )?)
    };
    let (instance, before, size, delta) = (
        field("instance")?,
        field("schema_before")?,
        field("original_size")?,
        field("copy_delta")?,
    );
    let owner = output.u32(instance)?;
    let mut moved = Vec::new();
    for at in (instance..size.saturating_sub(16)).step_by(4) {
        if output.u32(at)? != owner || output.u32(at + 4)? >> 16 != 0x8080 {
            continue;
        }
        let Ok(target) = usize::try_from(output.u64(at + 8)?) else {
            continue;
        };
        if !(before..size.saturating_sub(16)).contains(&target)
            || output.u64(target + 8)? != at as u64
        {
            continue;
        }
        let copy = target + delta;
        if output.u32(copy)? == owner && output.u64(copy + 8)? == at as u64 {
            moved.push((at, copy));
        }
    }
    ensure!(
        moved.first().map(|&(at, _)| at) == Some(instance) && moved[0].1 == output.pointer(24)?,
        "Sealed sequence instance does not name its definition"
    );
    for (at, copy) in moved {
        put(&mut output.0, at + 8, &u64::try_from(copy)?.to_le_bytes())?;
    }
    Ok(delta)
}

/// The sealed copy of an input definition, which names a live instance row that names it back.
fn sealed_input(output: &Payload, definition: usize, delta: usize) -> Result<usize> {
    let copy = definition + delta;
    let row = usize::try_from(output.u64(copy + 8)?)?;
    ensure!(
        output.u32(copy + 4)? == 0x80809788
            && row < output.pointer(24)?
            && output.u32(row + 4)? == 0x80809789
            && output.u64(row + 8)? == copy as u64,
        "Sealed sequence input definition does not name a live row"
    );
    Ok(copy)
}
