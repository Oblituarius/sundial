//! Source particle events bind two ordered locators to one private native system.
use super::*;
use crate::d1_roi::{Source, dependency};

thread_local! {
    static INDEXED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While alive, PS4 particle events that name their system by index ([`indexed_system`]) play
/// that system. Outside it they stay delays, as before. PS4 sword closures set it: Young Wolf's
/// Howl's surface fire (`80A6AE10..1A`) and cone graphs (`80A7E601..607`) name every system this
/// way and never showed (2026-12-04). Dropping it restores the previous setting.
pub(crate) struct Indexed(bool);

impl Indexed {
    pub(crate) fn set(indexed: bool) -> Self {
        Self(INDEXED.with(|cell| cell.replace(indexed)))
    }
}

impl Drop for Indexed {
    fn drop(&mut self) {
        INDEXED.with(|cell| cell.set(self.0));
    }
}

/// The system a PS4 particle event names by index, when [`Indexed`] is set. Such an event leaves
/// its system (`+20`) unset and holds an index (`+24`) into the sequence's rows (`80801A84`,
/// 12 bytes: count, first entry, first selector). A row's entries are a run of the sequence's
/// system list (`80800014`), and each entry has a selector at the same position of a run of the
/// sequence's selectors (`80801AFE`, four i16: enabled, level, two more; level -1 when disabled).
/// One row's systems share emitter and textures and differ only in pixel shader variant and
/// counts, so the levels are quality tiers (`80A6B2DE`: `C6 C6 C7 C8` at levels 0, 2, 3 and
/// disabled, shaders `80AAA622/623/624`; `80A7E889` row 1 holds its levels out of order,
/// 3, 0, 2, disabled). The event plays the enabled entry of the highest level.
pub(crate) fn indexed_system(owner: &Payload, at: usize) -> Result<Option<u32>> {
    if !(crate::d1_roi::platform::ps4() && INDEXED.with(std::cell::Cell::get))
        || owner.u32(at + 0x20)? != u32::MAX
        || owner.u32(at + 0x24)? == u32::MAX
    {
        return Ok(None);
    }
    let root = owner.pointer(24)?;
    let field = crate::d1_roi::platform::sequence;
    let rows = owner.array(root + field(0x1F8), 12, Some(0x80801A84))?;
    let slots = owner.array(root + field(0x228), 8, Some(0x80801AFE))?;
    let list = owner.array(root + field(0x238), 4, Some(0x80800014))?;
    let row = *rows
        .get(usize::try_from(owner.u32(at + 0x24)?)?)
        .context("Source particle event index is undeclared")?;
    let [count, first, selector] =
        [0, 4, 8].map(|offset| owner.u32(row + offset).map(|word| word as usize));
    let (count, first, selector) = (count?, first?, selector?);
    ensure!(
        first + count <= list.len() && selector + count <= slots.len(),
        "Source particle index row is undeclared"
    );
    // The enabled entry of the highest level.
    let mut chosen: Option<(u16, usize)> = None;
    for entry in 0..count {
        let at = slots[selector + entry];
        let (enabled, level) = (owner.u16(at)?, owner.u16(at + 2)?);
        ensure!(
            matches!(enabled, 0 | 1) && (enabled == 1) == (level != u16::MAX),
            "Source particle index selector differs"
        );
        if enabled == 1 && chosen.is_none_or(|(best, _)| level > best) {
            chosen = Some((level, entry));
        }
    }
    let Some((_, entry)) = chosen else {
        return Ok(None);
    };
    let entry = list[first + entry];
    let system = owner.u32(entry)?;
    Ok((system != u32::MAX).then_some(system))
}

/// Write a particle event's initial playback state (instance `+40..+50`). Every stock Shadowkeep
/// particle event (53,679 in the packages; `skevkinds --kind 4 --instance`) starts with `+40 = 0`
/// and `+44 = FFFFFFFF`, while render quads and kind-39 events start with `FF` in both words.
/// Rise of Iron PS4 imports take the stock particle state.
fn reset_playback(output: &mut Payload, instance: usize) -> Result<()> {
    let state: [u8; 8] = if crate::d1_roi::platform::ps4() {
        [0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]
    } else {
        [0xFF; 8]
    };
    put(&mut output.0, instance + 0x40, &state)?;
    put(&mut output.0, instance + 0x48, &[0; 8])
}

pub struct Particle {
    source_offset: usize,
    system: u32,
    locators: [u8; 2],
}

impl Particle {
    pub fn system(&self) -> u32 {
        self.system
    }

    pub fn locators(&self) -> [u8; 2] {
        self.locators
    }

    pub fn read(source: &Source, owner: &Payload, at: usize) -> Result<Self> {
        let indexed = indexed_system(owner, at)?;
        ensure!(
            owner.u32(at.checked_sub(4).context("Source particle event marker")?)? == 0x8080037A
                && crate::d1_roi::platform::event_kind(owner, at)? == 0
                && (indexed.is_some() || owner.u32(at + 0x24)? == u32::MAX)
                && owner.u16(at + 0x2A)? == 0,
            "Source particle event needs another class, override or extension policy"
        );
        let system = match indexed {
            Some(system) => system,
            None => owner.u32(at + 0x20)?,
        };
        ensure!(
            source.reference(system)? == 0x80801C40,
            "Source particle event does not name a particle system"
        );
        let locators = owner.bytes::<2>(at + 0x28)?;
        let count = owner
            .array(
                owner.pointer(24)? + crate::d1_roi::platform::sequence(0x1B0),
                5,
                Some(0x80800429),
            )?
            .len();
        ensure!(
            locators.iter().all(|&index| usize::from(index) < count),
            "Source particle event locator is undeclared"
        );
        Ok(Self {
            source_offset: at,
            system,
            locators,
        })
    }

    pub fn mapping(&self) -> (usize, NativeEvent) {
        (
            self.source_offset,
            NativeEvent {
                source_class: 0x8080037A,
                source_kind: 0,
                class: 0x80806CC6,
            },
        )
    }

    /// The system must include its translated definition, material and geometry closure.
    /// That definition must address the primary and secondary locator at indices zero and
    /// one respectively. The event does not infer those roles from matching locator values.
    pub fn write(
        &self,
        target: &mut Payload,
        event: usize,
        symbol: &str,
        locators: &BTreeMap<u8, u8>,
    ) -> Result<ResourcePatch> {
        dependency::symbol(symbol)?;
        target.bytes::<0x128>(event)?;
        let instance = usize::try_from(target.u64(event + 8)?)?;
        target.bytes::<0x50>(instance)?;
        ensure!(
            target.u32(
                event
                    .checked_sub(4)
                    .context("Native particle event marker")?
            )? == 0x80806CC6
                && target.u32(event + 0x30)? == 4
                && target.u32(event + 4)? == 0x80806CC5
                && target.u32(
                    instance
                        .checked_sub(4)
                        .context("Native particle runtime marker")?
                )? == 0x80806CC5
                && target.u32(instance + 4)? == 0x80806CC6
                && target.u32(instance)? == target.u32(event)?
                && target.u64(instance + 8)? == event as u64
                && instance + 0x50 <= event,
            "Native particle event pair or kind differs"
        );
        let bindings = self
            .locators
            .iter()
            .map(|index| {
                locators
                    .get(index)
                    .copied()
                    .context("Particle locator has no native mapping")
            })
            .collect::<Result<Vec<_>>>()?;
        let mut output = target.clone();
        let resources =
            native::particle::write_bound(&mut output, event, &[(symbol.to_owned(), bindings)])?;
        // Keep scheduler state and parent links. Only this event's playback state is reset.
        reset_playback(&mut output, instance)?;
        let [(offset, _)] = resources.as_slice() else {
            anyhow::bail!("Native particle event did not emit exactly one system");
        };
        let resource = ResourcePatch {
            offset: *offset,
            symbol: symbol.into(),
            source: self.system,
            source_class: 0x80801C40,
            native_class: 0x80806E28,
        };
        *target = output;
        Ok(resource)
    }
}

/// Rise of Iron quads that Shadowkeep draws as a stock particle system instead, with the
/// Shadowkeep system they become. Young Wolf's Howl's full-energy heavy marks its strike point
/// with quad `80A891B7` (strike graph `80A890EB`, sequence `80A8915E`). Crown-Splitter's
/// full-energy heavy, the stock heavy the sword lends, marks the same spot from the same table
/// slot (strike sequence `81A6AC31` -> tables `80BBC31D`/`1F`/`21`, whose surface rows match the
/// source table `80A88FDE` -> impact graph `80BC1359`, sequence `80EF58B8`) with its star crack:
/// system `80FC6EF6`, the graph's only system living as long as the graph (5.05 s, ground flags
/// `94`). User decision 2026-12-04: the stock crack replaces the source mark, as
/// `(0x80A8_91B7, 0x80FC_6EF6, 0.33)`; 2026-12-07: the source mark is back until the source
/// quads draw cleanly, then the crack is tried again.
/// The third value is the stock event's emission time (`80EF58B8` event 7, 0.33 s): the source
/// quad event's duration is 0, since a quad keeps its own lifetime, and a particle event that
/// long emits nothing.
const STOCK_QUADS: [(u32, u32, f32); 0] = [];

/// A source quad event that plays a stock Shadowkeep particle system ([`STOCK_QUADS`]) on the
/// quad's locator, as a native particle event naming the stock system itself.
pub struct StockParticle {
    source_offset: usize,
    system: u32,
    locator: u8,
    duration: f32,
}

impl StockParticle {
    /// The stock system for the quad event at `at`, or `None` for a quad without one.
    pub fn read(owner: &Payload, at: usize) -> Result<Option<Self>> {
        if !crate::d1_roi::platform::ps4()
            || owner.u32(at.checked_sub(4).context("Source quad marker")?)? != 0x80801AA2
        {
            return Ok(None);
        }
        let resource = owner.u32(at + 0x20)?;
        let Some(&(_, system, duration)) = STOCK_QUADS.iter().find(|(from, ..)| *from == resource)
        else {
            return Ok(None);
        };
        let locator = u8::try_from(owner.u32(at + 0x24)?)
            .context("Source quad locator exceeds the declarations")?;
        let count = owner
            .array(
                owner.pointer(24)? + crate::d1_roi::platform::sequence(0x1B0),
                5,
                Some(0x80800429),
            )?
            .len();
        ensure!(
            usize::from(locator) < count,
            "Source quad locator is undeclared"
        );
        Ok(Some(Self {
            source_offset: at,
            system,
            locator,
            duration,
        }))
    }

    pub fn mapping(&self) -> (usize, NativeEvent) {
        (
            self.source_offset,
            NativeEvent {
                source_class: 0x80801AA2,
                source_kind: 31,
                class: 0x80806CC6,
            },
        )
    }

    pub fn locator(&self) -> u8 {
        self.locator
    }

    /// Stock particle rows hold the system tag at `+10` and `FFFFFFFF` after it; the stock
    /// crack's event binds two locators, both the quad's here.
    pub fn write(
        &self,
        target: &mut Payload,
        event: usize,
        locators: &BTreeMap<u8, u8>,
    ) -> Result<()> {
        let locator = *locators
            .get(&self.locator)
            .context("Stock particle locator has no native mapping")?;
        let instance = usize::try_from(target.u64(event + 8)?)?;
        target.bytes::<0x50>(instance)?;
        let mut output = target.clone();
        let rows = native::particle::write_bound(
            &mut output,
            event,
            &[(String::new(), vec![locator, locator])],
        )?;
        let [(row, _)] = rows.as_slice() else {
            anyhow::bail!("Native particle event did not emit exactly one system");
        };
        put(&mut output.0, *row, &self.system.to_le_bytes())?;
        // Node duration range (`+24`, minimum and maximum).
        for at in [event + 0x24, event + 0x28] {
            put(&mut output.0, at, &self.duration.to_le_bytes())?;
        }
        reset_playback(&mut output, instance)?;
        *target = output;
        Ok(())
    }
}
