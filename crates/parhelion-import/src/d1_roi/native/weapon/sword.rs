//! A Rise of Iron sword's action values on its Shadowkeep sword controller.
//!
//! Shadowkeep's sword frames (controller class 808043D2, binding CD2BCEAC) keep the source
//! game's sword actions by name: their profile rows (80802D7B, 0x220 bytes) are the source
//! controller's action rows (80802A15, 0x198 bytes) with a longer header, the same targeting
//! cones, scalar programs, timings, lunge and contact records. Caster's heavy attack is the
//! source's Sword of Thunder action, Vortex's is Supermassive Vortex, and Phoenix Uppercut is in
//! several frames. Each native row takes the values of the source row with its action name that
//! differs from it in the fewest fields (the source keeps one bank per combo step and context).
//! A special Shadowkeep never kept swings another frame's grounded heavy (`perk::SwordHeavy`):
//! its source action (`SwordHeavy::action`) takes the native grounded heavy rows, and both rows
//! take that frame's stock words (`HEAVY_ROWS`) where the source row decides nothing. Both swing
//! the special's own slam clip (one state) with its source row values: strike time, lunge,
//! targeting, scalars and contact distances. The depleted one keeps the heavy frame's stock action
//! and strike entities, so its damage is that frame's depleted strike on the weapon (user,
//! 2026-12-04). Howling Flames (The Young Wolf's Howl) is the one such special today: it swings
//! the Aggressive Frame's grounded heavy on an Adaptive base, with its 0.466 s strike.
//! Each row's start entity (source +0x150, native +0x188), strike entity (+0x160, +0x198) and a
//! spawn contact's created entity (+8 of both contacts) is the source graph translated whole
//! with everything it creates, as an attached talent graph is (`perk::pattern::closure`). A
//! source row without an entity keeps the native one. A strike entity takes the native strike
//! shape (`effect::STRIKE_TEMPLATE`), whose damage scales with the weapon's. Contact damage
//! profiles and surface tables stay native.
use super::*;
use crate::tiger::payload::Payload;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const SOURCE_CONTROLLER: u32 = 0x8080_2056;
const SOURCE_ROW: u32 = 0x8080_2A15;
const SOURCE_SIZE: usize = 0x198;
const NATIVE_ROW: u32 = 0x8080_2D7B;
const NATIVE_SIZE: usize = 0x220;
const BINDING: u32 = 0xCD2B_CEAC;
const NATIVE_CONTROLLER: u32 = 0x8080_43D2;
const UPPERCUT: u32 = 0x35F9_730A;
/// Shadowkeep's light swing action, the name of every sword's light attack rows.
const LIGHT_SWING: u32 = 0x06B6_23AD;
/// A frame's grounded heavy rows (`UPPERCUT` and the full-energy heavy), which a special that
/// swings another frame's grounded heavy (`perk::SwordHeavy`) takes from that frame's stock
/// controller, with the native row words that belong to its clip and its stock action: action
/// entity, strike entity, strike time and the `+204` word. The row index at `+200` stays the base
/// frame's own; source values (a stand-in's strike time too) and entities still apply over the
/// lent ones.
const HEAVY_ROWS: [u32; 2] = [UPPERCUT, DEPLETED_HEAVY];
/// The depleted grounded heavy row, which plays the grounded heavy state (`+4`) as the
/// full-energy one does. A sword that swings its source slam (`rows_section` `slam`) gives it the
/// full-energy row's source values, but not its entities.
const DEPLETED_HEAVY: u32 = 0x7E60_DD6B;
const HEAVY_WORDS: [usize; 4] = [0x188, 0x198, 0x1A0, 0x204];

/// Source row word, native row word: targeting range and cones (+0x10..+0x40), the
/// (2, -1, -1, -1) block, the second range pair, the strike time, the contact count and the
/// lunge distance. The native index at +0x200 (source +0x190) is the frame's own.
const WORDS: [(usize, usize); 20] = [
    (0x10, 0x2C),
    (0x14, 0x30),
    (0x18, 0x34),
    (0x1C, 0x38),
    (0x20, 0x3C),
    (0x28, 0x44),
    (0x2C, 0x48),
    (0x30, 0x4C),
    (0x38, 0x54),
    (0x3C, 0x58),
    (0x40, 0x5C),
    (0x12C, 0x154),
    (0x130, 0x158),
    (0x134, 0x15C),
    (0x138, 0x160),
    (0x140, 0x174),
    (0x144, 0x178),
    (0x168, 0x1A0),
    (0x178, 0x1B0),
    (0x194, 0x204),
];

/// Source and native scalar program descriptors: four code bytes `34 00 3E 00` and one
/// constant whose four lanes hold the value, the constant descriptor sixteen bytes later.
const SCALARS: [(usize, usize); 3] = [(0x58, 0x70), (0x90, 0xA8), (0xC8, 0xE0)];

/// Source and native contact classes: a melee contact (strike distances at +0, +4, +8 and
/// +0x18) and a spawn contact (+0x18 and the constant at +0x60).
const MELEE: (u32, u32) = (0x8080_31A4, 0x8080_4455);
const SPAWN: (u32, u32) = (0x8080_307A, 0x8080_4454);

/// Every row of `class` in `data`, found through its array descriptors, with its bank
/// descriptor and index.
fn rows(data: &Payload, class: u32, size: usize) -> Vec<(usize, usize, usize)> {
    let mut found = Vec::new();
    for descriptor in (0..data.0.len().saturating_sub(16)).step_by(8) {
        let Ok(rows) = data.array(descriptor, size, Some(class)) else {
            continue;
        };
        found.extend(
            rows.into_iter()
                .enumerate()
                .map(|(index, row)| (descriptor, index, row)),
        );
    }
    found
}

/// Whether a source weapon export is a sword: its runtime has a source sword controller.
pub(super) fn is_sword(export: &Value) -> bool {
    export["runtime"]["components"]
        .as_array()
        .is_some_and(|components| {
            components
                .iter()
                .any(|c| c["class"].as_u64() == Some(u64::from(SOURCE_CONTROLLER)))
        })
}

/// The constant row of the scalar program at `program`, when it is the one-constant form.
fn scalar(data: &Payload, row: usize, program: usize) -> Option<usize> {
    let code = data.array(row + program, 1, Some(0x8080_0009)).ok()?;
    if code.len() != 4 || data.0.get(code[0]..code[0] + 4)? != [0x34, 0, 0x3E, 0] {
        return None;
    }
    let constants = data.array(row + program + 16, 16, Some(0x8080_0090)).ok()?;
    (constants.len() == 1).then(|| constants[0])
}

struct Plan {
    patches: BTreeMap<usize, Vec<u8>>,
    symbols: BTreeMap<usize, String>,
    changed: Vec<Value>,
}

impl Plan {
    fn word(&mut self, at: usize, bytes: Vec<u8>, what: String) -> Result<()> {
        if let Some(old) = self.patches.insert(at, bytes.clone()) {
            ensure!(
                old == bytes,
                "Two source rows set shared native data at {at:X}"
            );
            return Ok(());
        }
        self.changed.push(json!(what));
        Ok(())
    }

    fn symbol(&mut self, at: usize, symbol: &str, what: String) -> Result<()> {
        ensure!(
            !self.patches.contains_key(&at),
            "A sword entity field also takes a value"
        );
        if let Some(old) = self.symbols.insert(at, symbol.to_owned()) {
            ensure!(
                old == symbol,
                "Two source rows set one native entity field at {at:X}"
            );
            return Ok(());
        }
        self.changed.push(json!(what));
        Ok(())
    }
}

/// The differences between a source row and a native row over the mapped words and scalars.
fn differences(source: &Payload, s: usize, native: &Payload, n: usize) -> Result<usize> {
    let mut count = 0;
    for (a, b) in WORDS {
        count += usize::from(source.u32(s + a)? != native.u32(n + b)?);
    }
    for (a, b) in SCALARS {
        if let (Some(x), Some(y)) = (scalar(source, s, a), scalar(native, n, b)) {
            count += usize::from(source.0[x..x + 16] != native.0[y..y + 16]);
        }
    }
    Ok(count)
}

/// The `sword_rows` graph section for a PS4 sword on `native_rig`, or `None` for a weapon
/// without a source sword controller. `element` is the flash element its closures light their
/// flashes in. `heavy` is the stock controller and source action of a special that swings another
/// frame's grounded heavy (`perk::SwordHeavy`): the grounded heavy rows take that source action.
/// `slam` is whether the character profile routes the grounded heavy state to the source special's
/// own slam clip; the depleted grounded heavy row then takes the special's source row values too
/// (`DEPLETED_HEAVY`).
pub(super) fn rows_section(
    assembly: &mut Assembly<'_>,
    export: &Value,
    native_rig: &Value,
    element: Option<u32>,
    heavy: Option<(u32, u32)>,
    slam: bool,
) -> Result<Option<Value>> {
    let source = assembly.source;
    let folder = assembly.folder.clone();
    let folder = folder.as_path();
    let Some(controller) = export["runtime"]["components"]
        .as_array()
        .context("Source runtime components")?
        .iter()
        .find(|c| c["class"].as_u64() == Some(u64::from(SOURCE_CONTROLLER)))
        .and_then(|c| c["owner"].as_u64())
    else {
        return Ok(None);
    };
    let controller = source.read(u32::try_from(controller)?)?;
    let runtime = u32::from_str_radix(
        native_rig["runtime_entity"]
            .as_str()
            .context("Native sword runtime")?,
        16,
    )?;
    let entity = assembly.native.tag(runtime, Some(0x8080_9C0F))?;
    let bindings =
        sundial::package_authoring::entity::weapon_component_bindings(&entity.0, BINDING)
            .map_err(anyhow::Error::msg)?;
    let [binding] = bindings.as_slice() else {
        anyhow::bail!("Native sword runtime has no single sword controller")
    };
    ensure!(
        binding.concrete_class == NATIVE_CONTROLLER,
        "Native sword controller has another class"
    );
    let owner = assembly.native.tag(binding.owner_tag, Some(0x8080_9C36))?;
    let resource = usize::try_from(binding.resource_offset)?;
    ensure!(
        resource >= 4
            && owner.u32(resource - 4)? == NATIVE_CONTROLLER
            && owner.u32(resource)? == binding.owner_tag,
        "Native sword resource does not match its binding"
    );
    let source_rows = rows(&controller, SOURCE_ROW, SOURCE_SIZE);
    // The stock controller whose grounded heavy rows the sword swings (`HEAVY_ROWS`) and the
    // source action those rows take.
    let special_action = heavy.map(|(_, action)| action);
    let heavy = heavy
        .map(|(tag, _)| assembly.native.tag(tag, Some(0x8080_9C36)))
        .transpose()?;
    let mut lent = Vec::new();
    let mut plan = Plan {
        patches: BTreeMap::new(),
        symbols: BTreeMap::new(),
        changed: Vec::new(),
    };
    let mut groups = BTreeMap::<u32, Value>::new();
    let mut kept = BTreeMap::<u32, String>::new();
    // Each strike entity's native strike shape: true, or why the source strike has another form.
    let mut shapes = BTreeMap::<u32, Value>::new();
    let mut matched = Vec::new();
    let mut unmatched = Vec::new();
    for (descriptor, index, row) in rows(&owner, NATIVE_ROW, NATIVE_SIZE) {
        ensure!(row >= resource, "Native sword row precedes its resource");
        let name = owner.u32(row)?;
        // The depleted grounded heavy row of a sword swinging its source slam: the special's
        // source values, the heavy frame's stock entities (`lend_heavy`).
        let depleted = name == DEPLETED_HEAVY && slam;
        let wanted = match special_action {
            Some(action) if name == UPPERCUT || depleted => action,
            _ => name,
        };
        let mut best = None;
        for &(_, _, s) in source_rows.iter() {
            if controller.u32(s)? != wanted {
                continue;
            }
            let score = differences(&controller, s, &owner, row)?;
            if best.is_none_or(|(b, _)| score < b) {
                best = Some((score, s));
            }
        }
        let Some((_, s)) = best else {
            lend_heavy(
                heavy.as_deref(),
                &owner,
                row,
                resource,
                name,
                &[],
                &mut plan,
                &mut lent,
            )?;
            unmatched.push(json!({"bank":descriptor,"index":index,"action":format!("{name:08X}")}));
            continue;
        };
        let before = plan.changed.len();
        for (a, b) in WORDS {
            let value = controller.u32(s + a)?;
            if value != owner.u32(row + b)? {
                plan.word(
                    row + b - resource,
                    value.to_le_bytes().to_vec(),
                    format!("{name:08X} +{b:X}"),
                )?;
            }
        }
        for (a, b) in SCALARS {
            if let (Some(x), Some(y)) = (scalar(&controller, s, a), scalar(&owner, row, b))
                && controller.0[x..x + 16] != owner.0[y..y + 16]
            {
                ensure!(y >= resource, "Native sword scalar precedes its resource");
                plan.word(
                    y - resource,
                    controller.0[x..x + 16].to_vec(),
                    format!("{name:08X} scalar +{b:X}"),
                )?;
            }
        }
        let source_contact = controller.pointer(s + 0x170)?;
        let native_contact = owner.pointer(row + 0x1A8)?;
        ensure!(
            native_contact >= resource,
            "Native sword contact precedes its resource"
        );
        let classes = (
            controller.u32(source_contact - 4)?,
            owner.u32(native_contact - 4)?,
        );
        let fields: &[(usize, usize)] = if classes == MELEE {
            &[(0, 4), (4, 4), (8, 4), (0x18, 4)]
        } else if classes == SPAWN {
            &[(0x18, 4), (0x60, 16)]
        } else {
            &[]
        };
        for &(at, size) in fields {
            let value = &controller.0[source_contact + at..source_contact + at + size];
            if value != &owner.0[native_contact + at..native_contact + at + size] {
                plan.word(
                    native_contact + at - resource,
                    value.to_vec(),
                    format!("{name:08X} contact +{at:X}"),
                )?;
            }
        }
        // A PS4 light swing (`LIGHT_SWING`) keeps the donor's action entity (`+188`):
        // Shadowkeep's own swing plays the weapon element's shader overlay on the player, its
        // particles and its trail (live in game on Dark-Drinker, Raze-Lighter, Bolt-Caster and
        // Young Wolf's Howl, 2026-12-02), and the source light swing carried only a flash. Every
        // other action entity is the source's, with its particles and sounds, and plays the
        // sword overlay itself (`closure::Sword::Action`).
        // A depleted row swinging the source slam keeps the heavy frame's entities.
        let mut entities = if depleted {
            Vec::new()
        } else if crate::d1_roi::platform::ps4() && name == LIGHT_SWING {
            vec![(s + 0x160, row + 0x198)]
        } else {
            vec![(s + 0x150, row + 0x188), (s + 0x160, row + 0x198)]
        };
        if classes == SPAWN && !depleted {
            entities.push((source_contact + 8, native_contact + 8));
        }
        for (from, to) in entities {
            let tag = controller.u32(from)?;
            if matches!(tag, 0 | u32::MAX) || kept.contains_key(&tag) {
                continue;
            }
            if !groups.contains_key(&tag) {
                use crate::d1_roi::native::perk::pattern::closure::prepare;
                // A strike entity takes the native strike shape, whose damage scales with the
                // weapon's (`effect::STRIKE_TEMPLATE`). A source strike of another form keeps the
                // translation every attached graph takes, and the report says why.
                let strike = to == row + 0x198 && crate::d1_roi::platform::ps4();
                // Every PS4 sword entity is a sword closure (`closure::translate_closure_without`):
                // a strike places no screen-effect volume, an action plays the sword overlay, and
                // its flashes take the sword's element.
                use crate::d1_roi::native::perk::pattern::closure::Sword;
                let sword = if !crate::d1_roi::platform::ps4() {
                    Sword::None
                } else if to == row + 0x188 {
                    Sword::Action
                } else {
                    Sword::Strike
                };
                let flash = element.filter(|_| sword != Sword::None);
                let prepared = match strike.then(|| {
                    prepare(
                        source,
                        &mut assembly.native,
                        tag,
                        folder,
                        None,
                        true,
                        sword,
                        flash,
                    )
                }) {
                    Some(Ok(group)) => {
                        shapes.insert(tag, Value::Bool(true));
                        Ok(group)
                    }
                    Some(Err(error)) => {
                        crate::cancellation::check()?;
                        shapes.insert(tag, Value::String(format!("{error:#}")));
                        prepare(
                            source,
                            &mut assembly.native,
                            tag,
                            folder,
                            None,
                            false,
                            sword,
                            flash,
                        )
                    }
                    None => prepare(
                        source,
                        &mut assembly.native,
                        tag,
                        folder,
                        None,
                        false,
                        sword,
                        flash,
                    ),
                };
                match prepared {
                    Ok(group) => {
                        groups.insert(
                            tag,
                            json!({"source":format!("{tag:08X}"),
                                "directory":group.directory,"sha256":group.sha256,"symbol":group.symbol}),
                        );
                    }
                    Err(error) => {
                        crate::cancellation::check()?;
                        kept.insert(tag, format!("{error:#}"));
                        continue;
                    }
                }
            }
            let symbol = groups[&tag]["symbol"]
                .as_str()
                .context("Sword entity group symbol")?
                .to_owned();
            plan.symbol(
                to - resource,
                &symbol,
                format!("{name:08X} entity +{:X} {tag:08X}", to - row),
            )?;
        }
        // The words the source row decides, equal to the native ones or not.
        let decided = WORDS.iter().map(|&(_, b)| b).collect::<Vec<_>>();
        lend_heavy(
            heavy.as_deref(),
            &owner,
            row,
            resource,
            name,
            &decided,
            &mut plan,
            &mut lent,
        )?;
        matched.push(
            json!({"bank":descriptor,"index":index,"action":format!("{name:08X}"),
            "source_action":format!("{wanted:08X}"),"source_row":s,
            "contact_classes":[format!("{:08X}",classes.0),format!("{:08X}",classes.1)],
            "changed":plan.changed.len()-before}),
        );
    }
    ensure!(
        !matched.is_empty(),
        "No native sword row has a source action"
    );
    let section = json!({"schema":1,"source_owner":binding.owner_tag,
        "source_sha256":hex::encode(Sha256::digest(&owner.0)),
        "patches":plan.patches.iter().map(|(offset, bytes)| json!({"offset":offset,"bytes":hex::encode(bytes)}))
            .chain(plan.symbols.iter().map(|(offset, symbol)| json!({"offset":offset,"symbol":symbol}))).collect::<Vec<_>>(),
        "groups":groups.into_values().collect::<Vec<_>>(),
        "report":{"controller":format!("{:08X}",binding.owner_tag),"rows":matched,"unmatched":unmatched,
            "changed":plan.changed,
            "native_entities_kept":kept.iter().map(|(tag, reason)| json!({"source":format!("{tag:08X}"),"reason":reason})).collect::<Vec<_>>(),
            "lent_heavy_words":lent,
            "strike_shapes":shapes.iter().map(|(tag, shape)| json!({"source":format!("{tag:08X}"),"native_strike":shape})).collect::<Vec<_>>(),
            "retained_native_behavior":["Contact damage profiles and surface tables","Entities where the source row has none","Ammo gates and the frame's row index","Action clips"],
            "gameplay_verified":false}});
    Ok(Some(section))
}

/// The words of the stock `heavy` controller's row named `name` (`HEAVY_ROWS`) on the native
/// row, except the words the source row decides (`decided`) or an entity it set.
fn lend_heavy(
    heavy: Option<&Payload>,
    owner: &Payload,
    row: usize,
    resource: usize,
    name: u32,
    decided: &[usize],
    plan: &mut Plan,
    lent: &mut Vec<Value>,
) -> Result<()> {
    let Some(heavy) = heavy.filter(|_| HEAVY_ROWS.contains(&name)) else {
        return Ok(());
    };
    let rows = rows(heavy, NATIVE_ROW, NATIVE_SIZE)
        .into_iter()
        .filter(|&(_, _, r)| heavy.u32(r).ok() == Some(name))
        .map(|(_, _, r)| r)
        .collect::<Vec<_>>();
    let [from] = rows[..] else {
        anyhow::bail!("Heavy frame controller has no single {name:08X} row");
    };
    for at in HEAVY_WORDS {
        let offset = row + at - resource;
        let value = heavy.u32(from + at)?;
        if decided.contains(&at)
            || plan.patches.contains_key(&offset)
            || plan.symbols.contains_key(&offset)
            || value == owner.u32(row + at)?
        {
            continue;
        }
        plan.word(
            offset,
            value.to_le_bytes().to_vec(),
            format!("{name:08X} +{at:X} heavy frame"),
        )?;
        lent.push(
            json!({"action":format!("{name:08X}"),"offset":at,"value":format!("{value:08X}")}),
        );
    }
    Ok(())
}
