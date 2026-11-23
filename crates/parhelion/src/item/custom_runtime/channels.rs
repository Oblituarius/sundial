//! Source weapon channels that perks feed, inherited by a private copy of the weapon's bank.
//!
//! A perk's Named Property write sets the entity channel of its key, and a channel bank receives
//! it only by declaring that channel inherited. Children inherit from the weapon bank by name.
//! An imported Rise of Iron weapon keeps its donor's bank, which may lack channels the source
//! weapon declared for its perks: Thorn's Mark of the Devourer and its hidden talent write
//! `EAB1CEE6` and `4330F611`, which its translated projectile response reads through the weapon.
//! The importer lists them (`weapon_channels`), and the weapon binds a private copy of the bank
//! with an inherited declaration for each, its allocation grown to match.
use super::*;
use sundial::package_authoring::entity::{
    retarget_weapon_component_owner, retarget_weapon_component_owner_payload,
    weapon_component_binding_hashes, weapon_component_bindings,
};

const OWNER_CLASS: u32 = 0x8080_9C36;
const ALLOCATION_CLASS: u32 = 0x8080_9BBB;
/// The bank owner word holding its allocation tag.
const ALLOCATION_FIELD: usize = 0x44;

/// The weapon bank of the donor and the source channels it must inherit.
pub(in crate::item) struct WeaponChannels {
    bank: u32,
    inherited: Vec<u32>,
}

fn hex(value: &serde_json::Value, what: &str) -> AuthoringResult<u32> {
    value
        .as_str()
        .and_then(|text| u32::from_str_radix(text, 16).ok())
        .ok_or_else(|| invalid(format!("Imported weapon channels: {what} is not a tag")))
}

pub(in crate::item) fn load(
    graph: &super::imports::Inputs,
) -> AuthoringResult<Option<WeaponChannels>> {
    let report = &graph.value()["weapon_channels"];
    if report["status"] != "inherited" {
        return Ok(None);
    }
    let inherited = report["inherited"]
        .as_array()
        .ok_or_else(|| invalid("Imported weapon channels list no inherited names"))?
        .iter()
        .map(|name| hex(name, "an inherited name"))
        .collect::<AuthoringResult<Vec<_>>>()?;
    if inherited.is_empty() {
        return Err(invalid("Imported weapon channels list no inherited names"));
    }
    Ok(Some(WeaponChannels {
        bank: hex(&report["native_bank"], "the native bank")?,
        inherited,
    }))
}

fn stock(manager: &PackageManager, tag: u32, class: u32, what: &str) -> AuthoringResult<Vec<u8>> {
    let entry = manager
        .get_entry(TagHash(tag))
        .ok_or_else(|| invalid(format!("Weapon channel {what} 0x{tag:08X} is unavailable")))?;
    if entry.reference != class {
        return Err(invalid(format!(
            "Weapon channel {what} 0x{tag:08X} has an unexpected class"
        )));
    }
    read_tag(manager, TagHash(tag), what)
}

fn append(
    allocator: AppendedTagAllocator,
    tags: &mut Vec<NewTagSpec>,
    template: u32,
    payload: Vec<u8>,
    what: &str,
) -> AuthoringResult<u32> {
    allocator.reserve_payload(tags.len(), payload.len())?;
    let tag = allocator
        .assigned_tag(tags.len(), "Imported weapon channels", what)?
        .0;
    tags.push(NewTagSpec {
        template_tag: TagHash(template),
        payload,
        storage: crate::NewTagStorageMode::InheritTemplate,
    });
    Ok(tag)
}

/// Binds a private copy of the donor bank in `entity`, with an inherited declaration for each of
/// the source channels it lacks and its allocation grown to match.
pub(in crate::item) fn author(
    manager: &PackageManager,
    channels: &WeaponChannels,
    entity: &mut [u8],
    allocator: AppendedTagAllocator,
    tags: &mut Vec<NewTagSpec>,
) -> AuthoringResult<()> {
    let mut bound = false;
    for hash in weapon_component_binding_hashes(entity).map_err(invalid)? {
        for binding in weapon_component_bindings(entity, hash).map_err(invalid)? {
            bound |= binding.owner_tag == channels.bank;
        }
    }
    if !bound {
        return Err(invalid(format!(
            "The weapon no longer binds its imported channel bank 0x{:08X}",
            channels.bank
        )));
    }
    let bank = stock(manager, channels.bank, OWNER_CLASS, "bank")?;
    let allocation_tag = u32::from_le_bytes(
        bank.get(ALLOCATION_FIELD..ALLOCATION_FIELD + 4)
            .ok_or_else(|| invalid("Weapon channel bank is truncated"))?
            .try_into()
            .unwrap(),
    );
    let allocation = stock(manager, allocation_tag, ALLOCATION_CLASS, "allocation")?;
    let (mut bank, allocation) =
        parhelion_import::tiger::channel::extend_inherited(&bank, &allocation, &channels.inherited)
            .map_err(|error| invalid(format!("Weapon channel bank: {error:#}")))?;
    let private_allocation = append(allocator, tags, allocation_tag, allocation, "allocation")?;
    bank[ALLOCATION_FIELD..ALLOCATION_FIELD + 4].copy_from_slice(&private_allocation.to_le_bytes());
    let expected = allocator
        .assigned_tag(tags.len(), "Imported weapon channels", "bank")?
        .0;
    retarget_weapon_component_owner_payload(&mut bank, entity, channels.bank, expected)
        .map_err(invalid)?;
    let private = append(allocator, tags, channels.bank, bank, "bank")?;
    if private != expected {
        return Err(invalid("Weapon channel bank allocation changed"));
    }
    retarget_weapon_component_owner(entity, channels.bank, private).map_err(invalid)?;
    Ok(())
}
