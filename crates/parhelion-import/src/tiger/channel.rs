use super::payload::Payload;
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
pub(crate) mod inherited;
pub(crate) mod inputs;

/// Extends a native channel bank owner (`8080979F`/`80809790`) and its allocation (`80809BBB`)
/// with an inherited declaration for each of `names` it lacks: a local reading the parent
/// channel of its own name, as [`inherited::extend`] writes it. Returns the owner and allocation
/// payloads.
///
/// [`inherited::extend`] appends the grown output, inherited and dirty-mask storage after the
/// owner's existing bytes. The client copies an instance only up to its definition, so a weapon
/// bank left that way read zeros where its inherited storage holds `FFFFFFFF`, bound tag 0 and
/// wrote through junk (Hawkmoon equip, Zhalo swap and character select crashes, 2026-11-21/22).
/// Sealing places a second definition view past that storage and points header `+18` at it, but
/// the per-entity copy ends at the definition the instance's own reference names (instance `+00`:
/// owner, `80809790`, definition offset at `+08`): Thorn's sealed bank `81A29761` still copied
/// only `0x1178` bytes live, binding foreign memory and dropping the poison. That reference names
/// the sealed definition too. Only here: compiled entity registrations (`entity/compiled.rs`)
/// address a sealed owner's original definition through that reference, so `instance::seal`
/// keeps it (moving it there broke every armor import, 2026-11-22).
pub fn extend_inherited(
    bank: &[u8],
    allocation: &[u8],
    names: &[u32],
) -> Result<(Vec<u8>, Vec<u8>)> {
    let (mut bank, allocation) = inherited::extend(
        &Payload(bank.to_vec()),
        &Payload(allocation.to_vec()),
        names,
    )?;
    let layout = super::instance::LAYOUTS
        .iter()
        .find(|layout| layout.symbol == "object-channels")
        .context("Channel instance layout")?;
    super::instance::seal(&mut bank, &mut Vec::new(), layout)?;
    let (instance, definition) = (bank.pointer(16)?, bank.pointer(24)?);
    ensure!(
        bank.u32(instance + 4)? == 0x8080_9790 && bank.u32(definition - 4)? == 0x8080_9790,
        "Channel bank instance does not name its definition"
    );
    bank.0[instance + 8..instance + 16].copy_from_slice(&(definition as u64).to_le_bytes());
    Ok((bank.0, allocation.0))
}

/// Correct older appended inherited declarations before their native update runs.
/// A zero receiver range selects receiver zero, even when the array is empty.
pub(super) fn repair_inherited_receivers(p: &mut Payload) -> Result<usize> {
    let instance = p.pointer(16)?;
    if p.u32(instance - 4)? != 0x8080979F || p.u64(instance + 0x70)? != 0 {
        return Ok(0);
    }
    let original = usize::try_from(p.u64(instance + 8)?)?;
    let mut definitions = vec![original, p.pointer(24)?];
    definitions.sort_unstable();
    definitions.dedup();
    let mut repaired = 0;
    for definition in definitions {
        ensure!(
            definition >= 4 && p.u32(definition - 4)? == 0x80809790,
            "Native channel reciprocal definition differs"
        );
        for row in p.array(definition + 0xD8, 112, Some(0x808097A1))? {
            if p.0[row + 0x68] > p.0[row + 0x69] {
                continue;
            }
            ensure!(
                p.u16(row + 0x68)? == 0
                    && p.u64(row + 8)? == 0
                    && p.0[row + 16..row + 72].iter().all(|v| *v == 0)
                    && p.u64(row + 96)? == 0
                    && p.u16(row + 106)? == u16::MAX,
                "Channel without local receivers has an unsupported callback range"
            );
            p.0[row + 0x68..row + 0x6A].copy_from_slice(&[u8::MAX, u8::MAX - 1]);
            repaired += 1;
        }
    }
    Ok(repaired)
}

pub fn object_channel_map(payload: &[u8]) -> Result<BTreeMap<String, u8>> {
    let p = Payload(payload.to_vec());
    let instance = p.pointer(16)?;
    ensure!(
        instance >= 4 && p.u32(instance - 4)? == 0x808072B8,
        "native model owner type differs"
    );
    // PushObjectChannel addresses the model's ordered inputs. The independent
    // channel-bank declaration order and vector-storage indices both differ.
    let inputs = p.array(instance + 0x120, 96, Some(0x80809788))?;
    ensure!(
        inputs.len() <= 256,
        "native object input count exceeds byte indices"
    );
    let mut result = BTreeMap::new();
    for (index, input) in inputs.iter().copied().enumerate() {
        ensure!(
            p.u32(input + 4)? == 0x80809789,
            "native channel input link type differs"
        );
        let link = usize::try_from(p.u64(input + 8)?)?;
        ensure!(
            p.u32(link)? == p.u32(input)?
                && p.u32(link + 4)? == 0x80809788
                && p.u64(link + 8)? == input as u64
                && p.u64(link + 24)? == 0x808097C1,
            "native channel input lacks reciprocal vector property"
        );
        ensure!(
            result
                .insert(format!("{:08X}", p.u32(link + 32)?), u8::try_from(index)?)
                .is_none(),
            "duplicate native object channel"
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stock weapon bank (Thorn's Channel Interpolation `81529058` and its allocation
    /// `81529059`, raw dumps named by `SK_CHANNEL_BANK` and `SK_CHANNEL_ALLOCATION`) takes Rise
    /// of Iron's two poison channels as inherited declarations of their own names.
    #[test]
    #[ignore = "requires SK_CHANNEL_BANK and SK_CHANNEL_ALLOCATION raw dumps"]
    fn weapon_bank_inherits_source_perk_channels() {
        let bank = std::fs::read(std::env::var("SK_CHANNEL_BANK").unwrap()).unwrap();
        let allocation = std::fs::read(std::env::var("SK_CHANNEL_ALLOCATION").unwrap()).unwrap();
        let names = [0x4330_F611, 0xEAB1_CEE6];
        let (bank, allocation) = extend_inherited(&bank, &allocation, &names).unwrap();
        let p = Payload(bank);
        let definition = p.pointer(24).unwrap();
        let declared = p
            .array(definition + 0xD8, 112, Some(0x808097A1))
            .unwrap()
            .into_iter()
            .map(|at| p.u32(at).unwrap())
            .collect::<Vec<_>>();
        let lookup = p
            .array(definition + 0x108, 12, Some(0x808097A0))
            .unwrap()
            .into_iter()
            .map(|at| {
                (
                    p.u32(at).unwrap(),
                    p.u32(at + 4).unwrap(),
                    p.u32(at + 8).unwrap(),
                )
            })
            .collect::<Vec<_>>();
        for name in names {
            let index = declared.iter().position(|&n| n == name).unwrap() as u32;
            assert!(lookup.contains(&(0x811C_9DC5, name, index)));
        }
        assert!(!allocation.is_empty());
        // The client copies the instance up to the definition view; that copy holds the grown
        // storage, whose rows keep their values when read from the copy alone.
        let instance = p.pointer(16).unwrap();
        assert_eq!(p.u64(instance + 8).unwrap() as usize, definition);
        let copy = Payload(p.0[instance..definition].to_vec());
        for (field, stride, initial) in
            [(0x40, 4, None), (0x50, 16, Some(0)), (0x90, 16, Some(0xFF))]
        {
            let rows = p.array(instance + field, stride, None).unwrap();
            assert!(rows.last().unwrap() + stride <= definition);
            let copied = copy.array(field, stride, None).unwrap();
            assert_eq!(copied.len(), rows.len());
            if let Some(initial) = initial {
                let last = *copied.last().unwrap();
                assert!(copy.0[last..last + stride].iter().all(|&b| b == initial));
            }
        }
        // Inherited storage of the copy is wholly unbound, as the binding pass expects.
        let storage = copy.array(0x90, 16, None).unwrap();
        assert!(storage.iter().all(|&at| copy.u32(at).unwrap() == u32::MAX));
    }
}
