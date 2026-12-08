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

/// What a Rise of Iron button glyph asks of the player where the text appears.
#[derive(Clone, Copy)]
enum Glyph {
    /// The right trigger: the heavy attack on a sword (Rise of Iron swings it with R2 and the
    /// light attack with R1).
    RightTrigger,
}

/// Rise of Iron's PS4 text draws its buttons with glyph characters of its own font: Rise of Iron's
/// swords say "Use \u{E006} to ..." (R2). Shadowkeep shows such a glyph as the PS4 button
/// whatever the player's input, while its own text names the input action with a placeholder part
/// the game fills with the player's binding (Parhelion's `{input:XXXXXXXX}` token). Other glyphs,
/// and a glyph without a Shadowkeep action where it appears, stay as they are.
const GLYPHS: [(char, Glyph); 1] = [('\u{E006}', Glyph::RightTrigger)];

/// Shadowkeep's input action for a sword's heavy attack, the first placeholder of Worldline
/// Zero's Tesseract description (string `22A7E752`, `techdump skstrings --hash 22A7E752`).
const HEAVY_SWORD_ATTACK: u32 = 0x9413_4A4D;

/// Where text with button glyphs is shown: on a sword or another item.
#[derive(Clone, Copy)]
pub(super) struct InputContext {
    pub sword: bool,
}

impl InputContext {
    fn action(self, glyph: Glyph) -> Option<u32> {
        match glyph {
            Glyph::RightTrigger => self.sword.then_some(HEAVY_SWORD_ATTACK),
        }
    }
}

/// `text` with each Rise of Iron button glyph that has a Shadowkeep input action in `context`
/// replaced by that action's placeholder ([`GLYPHS`]), and a description opening with
/// "Use <input> to ..." in Shadowkeep's form for an input-led ability, "<input> Press: ..." with
/// the action capitalized, as Worldline Zero's Tesseract reads.
pub(super) fn native_input_text(text: &str, context: InputContext) -> String {
    let mut native = String::with_capacity(text.len());
    for character in text.chars() {
        match GLYPHS
            .iter()
            .find(|(glyph, _)| *glyph == character)
            .and_then(|&(_, glyph)| context.action(glyph))
        {
            Some(action) => native.push_str(&format!("{{input:{action:08X}}}")),
            None => native.push(character),
        }
    }
    let Some(rest) = native.strip_prefix("Use {input:") else {
        return native;
    };
    let Some((hash, rest)) = rest.split_once('}') else {
        return native;
    };
    let Some(action) = rest.strip_prefix(" to ") else {
        return native;
    };
    let mut characters = action.chars();
    let Some(first) = characters.next() else {
        return native;
    };
    format!(
        "{{input:{hash}}} Press: {}{}",
        first.to_uppercase(),
        characters.as_str()
    )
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
    use super::{InputContext, native_input_text};

    #[test]
    fn sword_glyphs_become_heavy_attack_placeholders() {
        let sword = InputContext { sword: true };
        assert_eq!(
            native_input_text("Use \u{E006} to unleash a spiral of Void energy.", sword),
            "{input:94134A4D} Press: Unleash a spiral of Void energy."
        );
        assert_eq!(
            native_input_text("Increased damage for your \u{E006} attack.", sword),
            "Increased damage for your {input:94134A4D} attack."
        );
        assert_eq!(
            native_input_text("Use \u{E006} to fire.", InputContext { sword: false }),
            "Use \u{E006} to fire."
        );
    }
}
