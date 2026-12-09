use super::*;

pub(super) struct Labels {
    banks: Vec<u32>,
    values: BTreeMap<usize, BTreeMap<u32, String>>,
}

impl Labels {
    pub fn new(source: &Source) -> Result<Self> {
        let tags = source.classes(0x808034CB);
        ensure!(tags.len() == 1, "Missing or ambiguous source string banks");
        let table = source.read(tags[0])?;
        let banks = table
            .array(8, 24, Some(0x80803473))?
            .into_iter()
            .map(|row| table.u32(row + 16))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            banks,
            values: BTreeMap::new(),
        })
    }

    pub fn text(&mut self, source: &Source, strings: &Payload, offset: usize) -> Result<String> {
        self.optional_text(source, strings, offset)?
            .with_context(|| {
                format!(
                    "Source label {:08X} is missing from bank {}",
                    strings.u32(offset + 4).unwrap_or_default(),
                    strings.u32(offset).unwrap_or_default()
                )
            })
    }

    pub fn optional_text(
        &mut self,
        source: &Source,
        strings: &Payload,
        offset: usize,
    ) -> Result<Option<String>> {
        let bank = strings.u32(offset)? as usize;
        let hash = strings.u32(offset + 4)?;
        if matches!(bank, 0xFFFF | 0xFFFFFFFF) || hash == 0x811C9DC5 {
            return Ok(Some(String::new()));
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = self.values.entry(bank) {
            let tag = *self
                .banks
                .get(bank)
                .context("String bank ordinal is outside table")?;
            ensure!(
                source.reference(tag)? == 0x8080035A,
                "Unexpected localized string container"
            );
            let header = source.read(tag)?;
            let hashes = header.array(8, 4, Some(0x80800070))?;
            let data_tag = header.u32(0x18)?;
            ensure!(
                source.reference(data_tag)? == 0x808008BE,
                "Unexpected localized string data"
            );
            let data = source.read(data_tag)?;
            let combos = data.array(0x48, 16, Some(0x8080033E))?;
            let parts = data.array(8, 32, Some(0x8080058C))?;
            let chars = data.array_range(0x38, 1, Some(0x80800005))?;
            ensure!(
                hashes.len() == combos.len(),
                "Localized string table lengths disagree"
            );
            let mut values = BTreeMap::new();
            for (hash, combo) in hashes.into_iter().zip(combos) {
                let text = decode(&data, &parts, &chars, combo)?;
                ensure!(
                    values.insert(header.u32(hash)?, text).is_none(),
                    "Duplicate source string identity"
                );
            }
            entry.insert(values);
        }
        Ok(self.values[&bank].get(&hash).cloned())
    }
}

fn decode(
    data: &Payload,
    parts: &[usize],
    chars: &std::ops::Range<usize>,
    combo: usize,
) -> Result<String> {
    let mut text = String::new();
    let count = usize::try_from(data.u64(combo + 8)?)?;
    if count > 0 {
        let first = parts
            .binary_search(&data.pointer(combo)?)
            .map_err(|_| anyhow::anyhow!("String points outside part table"))?;
        let end = first
            .checked_add(count)
            .context("String part count overflow")?;
        for &part in parts
            .get(first..end)
            .context("String part span exceeds table")?
        {
            if data.u16(part + 0x14)? == 0 {
                // A placeholder part. An input glyph (kind F2) that names a Shadowkeep action
                // becomes Parhelion's input token; other placeholders (player names, counts)
                // have nothing to fill them and are left out.
                if data.0.get(part + 0x1B) == Some(&INPUT_PART_KIND) {
                    if let Some(action) = native_input_action(data.u32(part + 0x10)?) {
                        text.push_str(&format!("{{input:{action:08X}}}"));
                    }
                }
                continue;
            }
            let start = data.pointer(part + 8)?;
            let end = start
                .checked_add(usize::from(data.u16(part + 0x14)?))
                .context("String character count overflow")?;
            ensure!(
                start >= chars.start && end <= chars.end,
                "String characters exceed their array"
            );
            let shift = u32::from(data.u16(part + 0x18)?);
            for character in std::str::from_utf8(&data.0[start..end])?.chars() {
                text.push(
                    char::from_u32(character as u32 + shift)
                        .context("Invalid shifted Unicode scalar")?,
                );
            }
        }
    }
    Ok(text)
}

/// HUD identities omit the investment bank ordinal. Resolve the original English name
/// across string headers, rejecting contradictory definitions rather than guessing a perk name.
pub(super) fn hashed_text(source: &Source, name: u32) -> Result<String> {
    let mut values = std::collections::BTreeSet::new();
    for tag in source.classes(0x8080035A) {
        let header = source.read(tag)?;
        let hashes = header.array(8, 4, Some(0x80800070))?;
        for (index, at) in hashes.iter().enumerate() {
            if header.u32(*at)? != name {
                continue;
            }
            let tag = header.u32(0x18)?;
            ensure!(
                source.reference(tag)? == 0x808008BE,
                "Source HUD string data class differs"
            );
            let data = source.read(tag)?;
            let combos = data.array(0x48, 16, Some(0x8080033E))?;
            ensure!(
                hashes.len() == combos.len(),
                "Source HUD string counts differ"
            );
            let parts = data.array(8, 32, Some(0x8080058C))?;
            let chars = data.array_range(0x38, 1, Some(0x80800005))?;
            values.insert(decode(&data, &parts, &chars, combos[index])?);
        }
    }
    ensure!(values.len() == 1, "Source HUD name is missing or ambiguous");
    let value = values.into_iter().next().expect("one source name");
    ensure!(!value.trim().is_empty(), "Source HUD name is empty");
    Ok(value)
}

/// A string part that the game fills with the player's binding of an input action (part +0x1B;
/// its action hash at +0x10). Rise of Iron and Shadowkeep share the layout.
const INPUT_PART_KIND: u8 = 0xF2;

/// Shadowkeep input actions named in strings, each the first placeholder of Shadowkeep's own
/// "<button> <verb> : ..." text (`techdump skstrings --summary`, examples in parentheses). A
/// part stores the hash little-endian: Worldline Zero's Tesseract part has bytes `94 13 4A 4D`.
/// The client maps each placeholder hash to an input action (switch at dump `0x7ff63bde4d20`),
/// and an action to the player's binding of it (`0x7ff63b94f7d0`, binding names as in
/// `cvars.xml`) and to the gesture that binding uses (`0x7ff63b94f4c0`).
mod action {
    /// Sword and Super weapon light attack ("Light attack", Valkyrie ground smash).
    pub const LIGHT_ATTACK: u32 = 0x267F_12B1;
    /// Sword and Super weapon heavy attack (Worldline Zero's Tesseract, string `22A7E752`).
    pub const HEAVY_ATTACK: u32 = 0x4D4A_1394;
    /// Sword and Super weapon guard ("Guard/Drain nearby combatants", Sentinel Shield "Block").
    pub const GUARD: u32 = 0xC70E_867B;
    /// Fire ("Fire; release to detonate").
    pub const FIRE: u32 = 0x9F1B_558D;
    /// Aim down sights (Rise of Iron "Press <> to aim").
    pub const AIM: u32 = 0x2E87_6827;
    /// Grenade ("Convert your grenade into ...").
    pub const GRENADE: u32 = 0x0417_4884;
    /// Melee ("Use melee attack.").
    pub const MELEE: u32 = 0x9CD0_EF5E;
    /// Super ("Use when your Super bar is full ...").
    pub const SUPER: u32 = 0x5086_3045;
    /// Jump ("Jump.", "Use while falling to slow your descent.").
    pub const JUMP: u32 = 0x8FEB_4850;
    /// Crouch ("Crouch.").
    pub const CROUCH: u32 = 0x6FEB_E322;
    /// Sprint ("Sprint.").
    pub const SPRINT: u32 = 0xAEB4_5B88;
    /// Swap to the Power (Rise of Iron heavy) weapon ("Equip this weapon in-game. Power weapons
    /// use purple ammo pickups.").
    pub const POWER_WEAPON: u32 = 0xE1AB_A1E6;
    /// Air Move, the binding of Icarus Dash and the other airborne evades (`air_move`). Shadowkeep
    /// names it in its controls list (`ui` string `9DB0DBE9`). Its gesture slot `0x2F` reads
    /// binding-set dword `0x2E` (the lookup at dump `0x7ff63af77c60` reads `(slot - 1) * 4`),
    /// whose default controller value `0x274B` is a double press of Circle, verb "Double Press".
    /// Its twin `99A7FCAC` reads the long press of the same binding.
    pub const AIR_MOVE: u32 = 0x813A_84C2;
}

/// Each action's verb placeholder, which the game fills with the gesture of the player's binding
/// ("Press", "Long Press" or "Double Press"): the second placeholder of Shadowkeep's
/// "<button> <verb> : ..." text.
const VERBS: [(u32, u32); 13] = [
    (action::LIGHT_ATTACK, 0x7149_8BAE),
    (action::HEAVY_ATTACK, 0xA7F8_4CAF),
    (action::GUARD, 0x5088_9B50),
    (action::FIRE, 0x9FE4_2902),
    (action::AIM, 0xCFF9_5B54),
    (action::GRENADE, 0xFB7E_513F),
    (action::MELEE, 0x577E_75F9),
    (action::SUPER, 0xCA30_6FBA),
    (action::JUMP, 0x5ABB_03F3),
    (action::CROUCH, 0xA5DA_F405),
    (action::SPRINT, 0xC093_F0EB),
    (action::POWER_WEAPON, 0x4FF6_ABC1),
    (action::AIR_MOVE, 0x05D0_A1A5),
];

/// Rise of Iron input placeholders and the Shadowkeep action of each. Most share their hash.
/// Rise of Iron's sprint (`314A1DB1`, "Push in <> to sprint", Stormtrance's teleport) and its one
/// weapon swap button (`0BCA0DCF`) have Shadowkeep hashes of their own; the swap button's only
/// text on gear is the heavy weapons' "Hold <> to equip this weapon in-game", so it becomes the
/// Power weapon swap. Rise of Iron's Sparrow, menu and player-name placeholders have no gear text
/// and no entry (`d1probe inputs` lists them all).
const INPUT_PLACEHOLDERS: [(u32, u32); 12] = [
    (action::FIRE, action::FIRE),
    (action::AIM, action::AIM),
    (action::GRENADE, action::GRENADE),
    (action::MELEE, action::MELEE),
    (action::SUPER, action::SUPER),
    (action::JUMP, action::JUMP),
    (action::CROUCH, action::CROUCH),
    (0x314A_1DB1, action::SPRINT),
    (0x0BCA_0DCF, action::POWER_WEAPON),
    (action::LIGHT_ATTACK, action::LIGHT_ATTACK),
    (action::HEAVY_ATTACK, action::HEAVY_ATTACK),
    (action::GUARD, action::GUARD),
];

/// The Shadowkeep action of a Rise of Iron input placeholder ([`INPUT_PLACEHOLDERS`]).
fn native_input_action(source: u32) -> Option<u32> {
    INPUT_PLACEHOLDERS
        .iter()
        .find(|(from, _)| *from == source)
        .map(|&(_, to)| to)
}

/// A Rise of Iron PS4 button glyph: a character of its font's private-use area.
#[derive(Clone, Copy)]
enum Glyph {
    Cross,
    Circle,
    L1,
    R1,
    L2,
    R2,
}

/// Rise of Iron's PS4 text draws some buttons with glyph characters of its own font instead of
/// placeholders: its swords say "Use \u{E006} to ..." (R2). Shadowkeep shows such a glyph as
/// that PS4 button whatever the player's input. Glyphs only menus use (face buttons in menu
/// prompts, sticks, d-pad, Options) are left as they are.
const GLYPHS: [(char, Glyph); 6] = [
    ('\u{E000}', Glyph::Cross),
    ('\u{E001}', Glyph::Circle),
    ('\u{E006}', Glyph::R2),
    ('\u{E007}', Glyph::L2),
    ('\u{E008}', Glyph::L1),
    ('\u{E009}', Glyph::R1),
];

/// Where text with button glyphs is shown: on a sword or another item.
#[derive(Clone, Copy)]
pub(super) struct InputContext {
    pub sword: bool,
}

impl InputContext {
    /// The action of a glyph under Rise of Iron's default PS4 layout. A sword swings its light
    /// attack with R1, its heavy attack with R2 and guards with L2 (its plugs say so: "Use R1 to
    /// attack with the sword", "Use L2 to guard").
    fn action(self, glyph: Glyph) -> u32 {
        match (glyph, self.sword) {
            (Glyph::R2, true) => action::HEAVY_ATTACK,
            (Glyph::L2, true) => action::GUARD,
            (Glyph::R1, true) => action::LIGHT_ATTACK,
            (Glyph::R2, false) => action::FIRE,
            (Glyph::L2, false) => action::AIM,
            (Glyph::R1, false) => action::MELEE,
            (Glyph::L1, _) => action::GRENADE,
            (Glyph::Cross, _) => action::JUMP,
            (Glyph::Circle, _) => action::CROUCH,
        }
    }
}

/// `text` with each Rise of Iron button glyph that has a Shadowkeep input action in `context`
/// replaced by that action's placeholder ([`GLYPHS`]), and a description that leads with its input
/// in Shadowkeep's form for an input-led ability, "<input> <verb> : Action ...", as Worldline
/// Zero's Tesseract reads. "Use <input> to x ..." and "Press <input> y to x." both lead so,
/// with the action capitalized ("Press <input> while airborne to evade." becomes
/// "<input> <verb> : Evade while airborne."). The verb placeholder shows the gesture of the
/// player's binding, so a double-press binding reads "Double Press".
pub(super) fn native_input_text(text: &str, context: InputContext) -> String {
    let mut native = String::with_capacity(text.len());
    for character in text.chars() {
        match GLYPHS
            .iter()
            .find(|(glyph, _)| *glyph == character)
            .map(|&(_, glyph)| context.action(glyph))
        {
            Some(action) => native.push_str(&format!("{{input:{action:08X}}}")),
            None => native.push(character),
        }
    }
    input_led(&native).unwrap_or(native)
}

/// The leading input of "Use <input> to x" or "Press <input> y to x." as Shadowkeep writes it
/// ([`native_input_text`]), or `None` for text of another shape.
fn input_led(text: &str) -> Option<String> {
    let (lead, rest) = ["Use {input:", "Press {input:"]
        .into_iter()
        .find_map(|lead| text.strip_prefix(lead).map(|rest| (lead, rest)))?;
    let (hash, rest) = rest.split_once('}')?;
    let action = u32::from_str_radix(hash, 16).ok()?;
    let verb = VERBS
        .iter()
        .find(|(from, _)| *from == action)
        .map(|&(_, verb)| verb)?;
    let sentence = if lead.starts_with("Use") {
        rest.strip_prefix(" to ")?.to_owned()
    } else {
        // "Press <input> y to x." -> "X y."
        let (middle, action) = rest.split_once(" to ")?;
        let (action, after) = action.split_once('.')?;
        if middle.contains(INPUT_TOKEN) || action.contains(INPUT_TOKEN) {
            return None;
        }
        format!("{action}{middle}.{after}")
    };
    let mut characters = sentence.chars();
    let first = characters.next()?;
    Some(format!(
        "{{input:{hash}}} {{input:{verb:08X}}} : {}{}",
        first.to_uppercase(),
        characters.as_str()
    ))
}

/// The opening of Parhelion's input token.
const INPUT_TOKEN: &str = "{input:";

/// `text` of a talent that Shadowkeep's Air Move performs (a Rise of Iron airborne evade, which
/// Shadowkeep gives the Air Move binding), its double crouch naming Air Move instead. Rise of
/// Iron evaded in the air with a double press of crouch ("Press <crouch>, <crouch> while
/// airborne to evade", Twilight Garrison's Tactical Air Support and the Shadestep node) and had no
/// Air Move binding; Shadowkeep binds Icarus Dash and its other air evades to Air Move.
pub(super) fn air_move_text(text: &str) -> String {
    let crouch = format!("{{input:{:08X}}}", action::CROUCH);
    let air_move = format!("{{input:{:08X}}}", action::AIR_MOVE);
    [format!("{crouch}, {crouch}"), format!("{crouch},{crouch}")]
        .iter()
        .fold(text.to_owned(), |text, double| {
            text.replace(double.as_str(), &air_move)
        })
}

/// [`native_input_text`] over every plug variant's description.
pub(super) fn native_input_variants(variants: &mut [serde_json::Value], context: InputContext) {
    for variant in variants {
        if let Some(text) = variant["description"].as_str() {
            variant["description"] = serde_json::Value::from(native_input_text(text, context));
        }
    }
}

#[cfg(test)]
mod input_glyphs {
    use super::{InputContext, air_move_text, native_input_action, native_input_text};

    #[test]
    fn sword_glyphs_become_heavy_attack_placeholders() {
        let sword = InputContext { sword: true };
        assert_eq!(
            native_input_text("Use \u{E006} to unleash a spiral of Void energy.", sword),
            "{input:4D4A1394} {input:A7F84CAF} : Unleash a spiral of Void energy."
        );
        assert_eq!(
            native_input_text("Increased damage for your \u{E006} attack.", sword),
            "Increased damage for your {input:4D4A1394} attack."
        );
        assert_eq!(
            native_input_text("Use \u{E007} to guard.", sword),
            "{input:C70E867B} {input:50889B50} : Guard."
        );
        assert_eq!(
            native_input_text("Use \u{E006} to fire.", InputContext { sword: false }),
            "{input:9F1B558D} {input:9FE42902} : Fire."
        );
        assert_eq!(
            native_input_text(
                "Press {input:6FEBE322}, {input:6FEBE322} while airborne to evade.",
                InputContext { sword: false }
            ),
            "Press {input:6FEBE322}, {input:6FEBE322} while airborne to evade."
        );
        let air =
            air_move_text("Press {input:6FEBE322}, {input:6FEBE322} while airborne to evade.");
        assert_eq!(air, "Press {input:813A84C2} while airborne to evade.");
        assert_eq!(
            native_input_text(&air, InputContext { sword: false }),
            "{input:813A84C2} {input:05D0A1A5} : Evade while airborne."
        );
        assert_eq!(
            native_input_text(
                "Press {input:8FEB4850} again while in the air.",
                InputContext { sword: false }
            ),
            "Press {input:8FEB4850} again while in the air."
        );
        assert_eq!(native_input_action(0x314A_1DB1), Some(0xAEB4_5B88));
        assert_eq!(native_input_action(0x3FBE_3C2A), None);
    }
}
