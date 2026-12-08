//! Source quad events become native render events that draw a private copy of the quad.
//!
//! Rise of Iron draws a camera-facing or ground quad with event `80801AA2` (kind 31, `28` bytes
//! on PS4): the quad resource (`80801B9E`) at `+20` and its locator ordinal at `+24`.
//! Shadowkeep's counterpart is render event `80806E51` (kind 34, the light event's kind 33 + 1 as
//! the source's 30 + 1) with the resource (`80806E53`) at `+38` and its locator ordinal at `+3C`
//! (every one of the 1456 stock events names an ordinal below its sequence's locator count,
//! `techdump skevkinds --kind 34 --locators`). The rest of the stock body is zero but in four
//! events, so the native event holds nothing else.
//!
//! Both resources hold three draw slots and the same quad parameters. Every word's value
//! population agrees between the 1046 source and the 631 stock resources:
//!
//! | Field | Source | Native |
//! | --- | --- | --- |
//! | Draw slots: kind (1 or 6) and material | `+00`, 8 bytes each | `+00`, 12 bytes each, with the always-loaded `80C70F04` (`808072A2`) |
//! | Quad vertex buffer | `+18` `80AAE353` | `+24` globals `80C70F02` |
//! | Size | `+1C` | `+28` |
//! | Two vectors | `+20`, `+30` | `+30`, `+40` |
//! | A float (15, 10, 7, 5 commonest in both) | `+40` | `+50` |
//! | Flags (`01007FFF`, `01047FFF` commonest in both) | `+48` | `+5C` |
//!
//! The vertex data behind the two quad buffers (`80AAE354`, `80C70F03`) is the same 0x90 bytes,
//! so each slot's material converts with its own programs (`Source::quad_material`) and draws
//! through the native buffer. The native-only float at `+58` takes its commonest stock value
//! (`5`), and `+60` the constant `FFFFFFFF` of every stock resource.
//!
//! Young Wolf's Howl's heavy strike (sequence `80A89160`) leaves three burning quads with it, which
//! no Shadowkeep resource draws: the sunspot of a Sunbreaker's hammer (sequence `80BAA98B`, live
//! 2026-11-28) burns with decals and particle systems instead.
use super::*;
use crate::d1_roi::{Source, dependency};

pub(crate) const CLASS: u32 = 0x8080_6E53;
/// The class template of private quads: sandbox `80C192FC`, a render quad of a solar grenade
/// sequence (`80B80EE4`).
pub(crate) const TEMPLATE: u32 = 0x80C1_92FC;
const SOURCE_CLASS: u32 = 0x8080_1B9E;
const MATERIAL_CLASS: u32 = 0x8080_1AD7;
/// The stock quad vertex buffer and slot resource every native quad names.
const BUFFER: u32 = 0x80C7_0F02;
const SLOT: u32 = 0x80C7_0F04;

pub struct Quad {
    offset: usize,
    resource: u32,
    locator: u8,
    /// Draw slots: kind and source material, or `None` for an empty slot.
    slots: [Option<(u32, u32)>; 3],
    body: Payload,
}

fn symbol(tag: u32) -> String {
    format!("quad-{tag:08X}")
}

impl Quad {
    pub fn read(source: &Source, owner: &Payload, at: usize) -> Result<Self> {
        ensure!(
            crate::d1_roi::platform::ps4(),
            "Source quad events convert on PS4 only"
        );
        ensure!(
            owner.u32(at.checked_sub(4).context("Source quad marker")?)? == 0x80801AA2
                && crate::d1_roi::platform::event_kind(owner, at)? == 31
                && owner.0.get(at + 0x1D..at + 0x20) == Some(&[0; 3][..]),
            "Source quad class, kind or packed fields differ"
        );
        let resource = owner.u32(at + 0x20)?;
        ensure!(
            source.reference(resource)? == SOURCE_CLASS,
            "Source quad event does not name a quad"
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
            "Source quad locator is undeclared"
        );
        let body = source.read(resource)?;
        ensure!(body.0.len() == 0x50, "Source quad extent differs");
        ensure!(
            body.u32(0x18)? == 0x80AAE353
                && body.u32(0x2C)? == 0
                && body.u32(0x3C)? == 0
                && body.u32(0x44)? == 0
                && body.u32(0x4C)? == 0,
            "Source quad has fields without a native counterpart"
        );
        let mut slots = [None; 3];
        for (index, slot) in slots.iter_mut().enumerate() {
            let (kind, material) = (body.u32(index * 8)?, body.u32(index * 8 + 4)?);
            if kind == u32::MAX && material == u32::MAX {
                continue;
            }
            ensure!(
                matches!(kind, 1 | 6) && source.reference(material)? == MATERIAL_CLASS,
                "Source quad draw slot differs"
            );
            *slot = Some((kind, material));
        }
        ensure!(
            slots.iter().any(Option::is_some),
            "Source quad draws nothing"
        );
        ensure!(
            body.0[0x1C..0x2C]
                .chunks_exact(4)
                .chain(body.0[0x30..0x3C].chunks_exact(4))
                .chain(body.0[0x40..0x44].chunks_exact(4))
                .all(|b| f32::from_le_bytes(b.try_into().unwrap()).is_finite()),
            "Source quad is nonfinite"
        );
        source.unchanged()?;
        Ok(Self {
            offset: at,
            resource,
            locator: u8::try_from(locator)?,
            slots,
            body,
        })
    }

    pub fn mapping(&self) -> (usize, NativeEvent) {
        (
            self.offset,
            NativeEvent {
                source_class: 0x80801AA2,
                source_kind: 31,
                class: 0x80806E51,
            },
        )
    }

    pub fn locator(&self) -> u8 {
        self.locator
    }

    pub fn resource(&self) -> u32 {
        self.resource
    }

    /// The source materials the quad's slots draw with.
    pub fn materials(&self) -> impl Iterator<Item = u32> + '_ {
        self.slots.iter().flatten().map(|&(_, material)| material)
    }

    pub fn symbol(&self) -> String {
        symbol(self.resource)
    }

    /// The private quad, its slots naming the private materials of `materials`.
    pub fn asset(&self, materials: &BTreeMap<u32, String>) -> Result<dependency::Asset> {
        let source = &self.body;
        let mut payload = Payload(vec![0; 0x70]);
        let mut patches = Vec::new();
        for (index, slot) in self.slots.iter().enumerate() {
            let at = index * 12;
            match slot {
                Some((kind, material)) => {
                    put(&mut payload.0, at, &kind.to_le_bytes())?;
                    put(&mut payload.0, at + 4, &u32::MAX.to_le_bytes())?;
                    put(&mut payload.0, at + 8, &SLOT.to_le_bytes())?;
                    patches.push(dependency::Patch {
                        offset: at + 4,
                        symbol: materials
                            .get(material)
                            .context("Source quad material has no private translation")?
                            .clone(),
                        class: 0x808071E8,
                    });
                }
                None => put(&mut payload.0, at, &[0xFF; 12])?,
            }
        }
        put(&mut payload.0, 0x24, &BUFFER.to_le_bytes())?;
        put(&mut payload.0, 0x28, &source.0[0x1C..0x20])?;
        put(&mut payload.0, 0x30, &source.0[0x20..0x30])?;
        put(&mut payload.0, 0x40, &source.0[0x30..0x40])?;
        put(&mut payload.0, 0x50, &source.0[0x40..0x44])?;
        put(&mut payload.0, 0x58, &5f32.to_le_bytes())?;
        put(&mut payload.0, 0x5C, &source.0[0x48..0x4C])?;
        put(&mut payload.0, 0x60, &u32::MAX.to_le_bytes())?;
        Ok(dependency::Asset {
            symbol: self.symbol(),
            class: CLASS,
            payload,
            patches,
        })
    }

    pub fn write(
        &self,
        target: &mut Payload,
        event: usize,
        locators: &BTreeMap<u8, u8>,
    ) -> Result<ResourcePatch> {
        target.bytes::<0x118>(event)?;
        let instance = usize::try_from(target.u64(event + 8)?)?;
        ensure!(
            target.u32(event.checked_sub(4).context("Native quad marker")?)? == 0x80806E51
                && target.u32(event + 0x30)? == 34
                && target.u32(event + 4)? == 0x80806E50
                && target.u32(
                    instance
                        .checked_sub(4)
                        .context("Native quad runtime marker")?
                )? == 0x80806E50
                && target.u64(instance + 8)? == event as u64,
            "Native quad event pair, kind or class differs"
        );
        let locator = *locators
            .get(&self.locator)
            .context("Native quad locator mapping is absent")?;
        let mut output = target.clone();
        put(&mut output.0, event + 0x38, &[0; 0x118 - 0x38])?;
        put(&mut output.0, event + 0x38, &u32::MAX.to_le_bytes())?;
        put(
            &mut output.0,
            event + 0x3C,
            &u32::from(locator).to_le_bytes(),
        )?;
        *target = output;
        Ok(ResourcePatch {
            offset: event + 0x38,
            symbol: self.symbol(),
            source: self.resource,
            source_class: SOURCE_CLASS,
            native_class: CLASS,
        })
    }
}
