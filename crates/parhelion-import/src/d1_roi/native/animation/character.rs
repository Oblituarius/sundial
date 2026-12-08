//! Source human idle motion and constant holding layers on compatible native control frames.
use super::*;
use crate::tiger::animation as target;
pub(super) mod selection;

const SOURCE_LOOKUP_OWNER: u32 = 0x80A7E159;
const SOURCE_POSE_OWNER: u32 = 0x80A7E157;
const SOURCE_CONTROLS_OWNER: u32 = 0x80A7F7F6;
/// Shadowkeep's sword frames, as third-person profile names: adaptive, aggressive and vortex.
/// Aggressive descends from adaptive in the dictionary.
const SWORD_FRAMES: [u32; 3] = [0x924E_78C4, 0x71FE_1567, 0x4D46_A6D5];
/// The grounded heavy state (Phoenix Uppercut's name), which both grounded heavy rows of every
/// sword frame play.
const SWORD_HEAVY: u32 = 0x35F9_730A;

/// The single descriptor `profile` picks for `action`.
fn single_descriptor(
    states: &Payload,
    parameters: &Payload,
    action: u32,
    profile: u32,
) -> Result<usize> {
    ensure!(
        names_unique(states, action)?,
        "Sword state {action:08X} is not one node"
    );
    let picked = target::state::parameter::descriptors(states, parameters, action, 3, profile)?;
    let [descriptor] = picked.iter().copied().collect::<Vec<_>>()[..] else {
        anyhow::bail!("Profile {profile:08X} picks more than one clip for {action:08X}");
    };
    Ok(descriptor)
}

/// Routes for a PS4 sword whose special swings its source slam on another frame's moveset
/// (`perk::SwordHeavy`, `heavy` = the heavy frame's profile and the source action). The Young
/// Wolf's Howl swings Raze-Lighter's adaptive moveset (user, 2026-12-03). Under the private
/// profile the grounded heavy state, which the full-energy heavy row plays, plays the source
/// action's own clip ([`Conversion::action`]): Crown-Splitter's slam played far faster than
/// Howling Flames' (user, 2026-12-03). The depleted heavy row plays the same state, so the same
/// clip, as the full-energy one (user, 2026-12-04: same animation, playback and lunge; only its
/// entities and damage are the heavy frame's). Returns the action route and the converted clip,
/// the clip to join the body clips at `index`.
#[allow(clippy::too_many_arguments)]
fn sword_routes(
    conversion: &mut Conversion<'_>,
    payloads: &BTreeMap<&str, std::sync::Arc<Payload>>,
    source_states: &Payload,
    source_bank: &Payload,
    parent: u32,
    (heavy, action): (u32, u32),
    index: usize,
) -> Result<(Value, Value)> {
    ensure!(
        conversion.source.platform() == 7
            && heavy != parent
            && SWORD_FRAMES.contains(&heavy)
            && SWORD_FRAMES.contains(&parent),
        "Sword heavy frame {heavy:08X} does not stand in for base frame {parent:08X}"
    );
    let (states, parameters) = (&payloads["states"], &payloads["parameters"]);
    let full = single_descriptor(states, parameters, SWORD_HEAVY, parent)?;
    let template = descriptor(&payloads["bank"], full, false)?;
    let clip = conversion.action(
        source_states,
        source_bank,
        &payloads["bank"],
        action,
        template,
        full,
        index,
    )?;
    Ok((
        json!({"name":SWORD_HEAVY,"source_action":action,"clips":{full.to_string():index}}),
        clip,
    ))
}

/// `clip` without its resource events (`8080060E`: a cue or an effect sequence at a frame), which
/// a private character clip cannot bind; its selector markers stay. Returns the dropped events.
fn without_resource_events(clip: &Payload) -> Result<(Payload, Vec<Value>)> {
    let range = clip.array_range(0x140, 8, Some(0x808004E1))?;
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for row in range.clone().step_by(8) {
        let at = clip.pointer(row)?;
        if clip.u32(at - 4)? == 0x8080060E {
            dropped.push(json!({"frame":clip.i16(at)?,"resource":clip.u32(at + 24)?}));
        } else {
            kept.push(at);
        }
    }
    let mut out = clip.clone();
    if dropped.is_empty() {
        return Ok((out, dropped));
    }
    let count = (kept.len() as u64).to_le_bytes();
    put(&mut out.0, 0x140, &count);
    put(&mut out.0, range.start - 16, &count);
    for (i, row) in range.step_by(8).enumerate() {
        let delta = kept.get(i).map_or(0, |&at| at as i64 - row as i64);
        put(&mut out.0, row, &delta.to_le_bytes());
    }
    Ok((out, dropped))
}

/// The selector markers (`80800436` / `8080903A`) of a body clip: event record offset, signed
/// frame (+0) and signed selector (+4).
fn markers(clip: &Payload, source: bool) -> Result<Vec<(usize, i16, i8)>> {
    let mut result = Vec::new();
    for row in clip.array(
        if source { 0x140 } else { 0x160 },
        8,
        Some(if source { 0x808004E1 } else { 0x8080902B }),
    )? {
        let at = clip.pointer(row)?;
        if clip.u32(at - 4)? == if source { 0x80800436 } else { 0x8080903A } {
            result.push((at, clip.i16(at)?, clip.u8(at + 4)? as i8));
        }
    }
    Ok(result)
}

/// The clip of every descriptor a human bank names once: name (+16) -> (duration bits (+20),
/// clip tag).
fn named_clips(bank: &Payload, source: bool) -> Result<BTreeMap<u32, (u32, u32)>> {
    let clips = bank.array(8, 4, Some(if source { 0x8080408D } else { 0x80808F48 }))?;
    let mut seen = BTreeMap::<u32, Option<(u32, u32)>>::new();
    for row in bank.array(0x68, 32, Some(if source { 0x80800577 } else { 0x80809002 }))? {
        let Some(&slot) = clips.get(usize::from(bank.u16(row + 24)?)) else {
            continue;
        };
        let value = (bank.u32(row + 20)?, bank.u32(slot)?);
        seen.entry(bank.u32(row + 16)?)
            .and_modify(|v| *v = None)
            .or_insert(Some(value));
    }
    Ok(seen
        .into_iter()
        .filter_map(|(k, v)| Some((k, v?)))
        .collect())
}

/// Source -> native body marker selectors, witnessed by every descriptor both human banks name
/// alike with an equal duration whose clips mark the same frames: a frame holding one marker in
/// each clip pairs their selectors. Disagreeing or merging pairs fail. The selector enumeration
/// grew between the eras (PS4 1.29 vs Shadowkeep, 63 pairs, 2026-12-03: 1, 2, 4, 5, 6 equal; 20,
/// 21, 38, 39, 42, 43 -> 24, 25, 42, 43, 46, 47); a raw source 43 (the sword strike) read as the
/// native 43 ended Young Wolf's Howl's slam at its strike frame.
fn marker_selectors(
    source: &Source,
    native: &mut Reader,
    source_bank: &Payload,
    native_bank: &Payload,
) -> Result<(BTreeMap<i8, i8>, usize, Vec<i8>)> {
    let from = named_clips(source_bank, true)?;
    let to = named_clips(native_bank, false)?;
    let mut mapping = BTreeMap::new();
    let mut joint = Vec::new();
    let mut witnesses = 0;
    for (name, &(duration, source_tag)) in &from {
        let Some(&(native_duration, native_tag)) = to.get(name) else {
            continue;
        };
        if duration != native_duration || source.reference(source_tag)? != SOURCE_CLIP {
            continue;
        }
        let a = markers(&source.read(source_tag)?, true)?;
        let b = markers(&*native.tag(native_tag, Some(0x80808F49))?, false)?;
        let frames = |m: &[(usize, i16, i8)]| {
            let mut f = m.iter().map(|x| x.1).collect::<Vec<_>>();
            f.sort_unstable();
            f
        };
        if a.is_empty() || frames(&a) != frames(&b) {
            continue;
        }
        witnesses += 1;
        let at = |m: &[(usize, i16, i8)], frame| {
            m.iter()
                .filter(|x| x.1 == frame)
                .map(|x| x.2)
                .collect::<Vec<_>>()
        };
        for frame in a.iter().map(|x| x.1).collect::<BTreeSet<_>>() {
            joint.push((at(&a, frame), at(&b, frame)));
        }
    }
    // A frame holding several markers pairs its last selector once the others are known. When
    // that stalls, a value both sides of such a frame hold, unpaired on either side, pairs with
    // itself (the low selectors kept their values: 2, 4, 5, 6 witnessed alone); such pairs are
    // returned apart. Shadowkeep's sword strike frame {1, 47} against Rise of Iron's {1, 43} is
    // the only such frame (selector 1 never marks a frame alone).
    let mut equal = Vec::new();
    loop {
        let known = mapping.len();
        let mut residues = Vec::new();
        for (from, to) in &joint {
            let (mut from, mut to) = (from.clone(), to.clone());
            from.retain(|s| match mapping.get(s) {
                Some(t) => to
                    .iter()
                    .position(|x| x == t)
                    .map(|i| to.remove(i))
                    .is_none(),
                None => true,
            });
            if let ([before], [after]) = (&from[..], &to[..]) {
                ensure!(
                    *mapping.entry(*before).or_insert(*after) == *after,
                    "Body marker selector {before} translations disagree"
                );
            }
            residues.push((from, to));
        }
        if mapping.len() == known {
            let targets = mapping.values().copied().collect::<BTreeSet<_>>();
            let Some(value) = residues.iter().find_map(|(from, to)| {
                from.iter()
                    .copied()
                    .find(|s| to.contains(s) && !mapping.contains_key(s) && !targets.contains(s))
            }) else {
                break;
            };
            mapping.insert(value, value);
            equal.push(value);
        }
    }
    let targets = mapping.values().collect::<BTreeSet<_>>();
    ensure!(
        targets.len() == mapping.len(),
        "Body marker selector translations merge distinct selectors"
    );
    Ok((mapping, witnesses, equal))
}

/// Whether a state name addresses exactly one node.
fn names_unique(states: &Payload, name: u32) -> Result<bool> {
    let mut count = 0;
    for at in states.array(8, 8, Some(0x8080_342E))? {
        count += usize::from(states.u32(at)? == name);
    }
    Ok(count == 1)
}

pub(super) fn profile(
    source: &Source,
    runtime: &Value,
    native: &mut Reader,
    rig: &Value,
) -> Result<(u32, Value)> {
    let owner = controls::owner(runtime, false, 0x80802580, true)?;
    let data = source.read(owner)?;
    let at = data.pointer(24)?;
    let content = u32::try_from(
        runtime["content_key"]
            .as_u64()
            .context("Source weapon content")?,
    )?;
    ensure!(
        data.u32(at - 4)? == 0x80802580,
        "Source attachment class differs"
    );
    // The attachment table sits at 0x538 on PS4; the default row is the 0xD8 bytes before it.
    let table = at + source.field(0x5D8, 0x538);
    let mut rows = data
        .array(table, 0xD8, Some(0x808031DE))?
        .into_iter()
        .filter(|&r| data.u32(r).ok() == Some(content))
        .collect::<Vec<_>>();
    if rows.is_empty() {
        rows.push(table - 0xD8);
    }
    let names = rows
        .into_iter()
        .map(|r| data.u32(r + 0x5C))
        .collect::<Result<BTreeSet<_>>>()?;
    ensure!(
        names.len() == 1,
        "Source weapon has ambiguous holding profiles"
    );
    let source_profile = *names.first().unwrap();
    let owner = controls::owner(rig, false, 0x80804221, false)?;
    let data = native.tag(owner, Some(0x80809C36))?;
    let at = data.pointer(24)?;
    let content = u32::from_str_radix(
        rig["content_key"]
            .as_str()
            .context("Native weapon content")?,
        16,
    )?;
    let rows = crate::tiger::rig::attachment_rows(&data, at, content, false)?;
    let names = rows
        .into_iter()
        .map(|r| data.u32(r + 0x6C))
        .collect::<Result<BTreeSet<_>>>()?;
    ensure!(
        names.len() == 1,
        "Native weapon has ambiguous holding profiles"
    );
    // Shadowkeep still keeps attachment rows for some Rise of Iron content groups that no stock
    // weapon selects (The First Curse's E5D04AD2). That row's profile is what the source weapon
    // played, so on PS4 the private profile aliases it when the third-person dictionary and any
    // first-person one name it, and the weapon's own rows take the kept row's family with the
    // private profile.
    if source.platform() == 7 {
        let native_profile = *names.first().unwrap();
        let mut binding = json!({"builtin":3,"parent":native_profile,"owner":owner,"content":content,"alias":true});
        let source_content = u32::try_from(
            runtime["content_key"]
                .as_u64()
                .context("Source weapon content")?,
        )?;
        let kept = data
            .array(at + 0x588, 0xE8, Some(0x80803E72))?
            .into_iter()
            .filter(|&row| data.u32(row).ok() == Some(source_content))
            .map(|row| Ok((data.u32(row + 0x6C)?, data.u32(row + 0x20)?)))
            .collect::<Result<BTreeSet<_>>>()?;
        if let [(kept, family)] = kept.into_iter().collect::<Vec<_>>()[..] {
            let mut lookups = vec![0x80EF62E5];
            lookups.extend(controls::optional_owner(rig, true, 0x8080344B, false)?);
            let mut named = true;
            for owner in lookups {
                let lookup = native.tag(owner, Some(0x80809C36))?;
                let parameters =
                    native.tag(lookup.u32(lookup.pointer(24)? + 0x94)?, Some(0x80808EE1))?;
                named &= target::state::parameter::contains(&parameters, 3, kept)?;
            }
            if named {
                binding["parent"] = json!(kept);
                binding["replaces"] = json!(native_profile);
                binding["family"] = json!(family);
            }
        }
        return Ok((source_profile, binding));
    }
    Ok((
        source_profile,
        json!({"builtin":3,"parent":names.first().unwrap(),"owner":owner,"content":content,"alias":true}),
    ))
}

fn compatible_controls(
    source: &Source,
    native: &Payload,
    rig: &target::control::Rig,
) -> Result<Vec<[f32; 8]>> {
    let from = source.read(crate::d1_roi::platform::tag(SOURCE_CONTROLS_OWNER))?;
    control_defaults(&from, native, rig)
}

pub(super) fn control_defaults(
    from: &Payload,
    native: &Payload,
    rig: &target::control::Rig,
) -> Result<Vec<[f32; 8]>> {
    let a = from.pointer(24)?;
    let b = native.pointer(24)?;
    ensure!(
        from.u32(a - 4)? == 0x8080099B && native.u32(b - 4)? == 0x80808F8F,
        "Human control layouts differ"
    );
    for (field, stride, sc, nc) in [
        (0x90, 8, 0x80800380, 0x8080907F),
        (0xD8, 2, 0x80800006, 0x80800006),
        (0xE8, 2, 0x80800006, 0x80800006),
    ] {
        let sa = from.array(
            a + crate::d1_roi::platform::controls(field),
            stride,
            Some(sc),
        )?;
        let na = native.array(b + field, stride, Some(nc))?;
        ensure!(
            sa.len() == na.len()
                && sa
                    .iter()
                    .zip(na)
                    .all(|(&s, n)| from.0[s..s + stride] == native.0[n..n + stride]),
            "Human control groups or slot maps differ"
        );
    }
    let sa = from.array(
        a + crate::d1_roi::platform::controls(0xA0),
        48,
        Some(0x80800638),
    )?;
    let na = native.array(b + 0xA0, 52, Some(0x80809076))?;
    ensure!(
        sa.len() == rig.defaults.len()
            && sa.len() == na.len()
            && sa
                .iter()
                .zip(na)
                .all(|(&s, n)| from.0[s..s + 48] == native.0[n + 4..n + 52]),
        "Human control operations differ"
    );
    let defaults = from
        .array(
            a + crate::d1_roi::platform::controls(0xB0),
            32,
            Some(0x808001B0),
        )?
        .into_iter()
        .map(|r| {
            let mut pose = [0.; 8];
            for (i, v) in pose.iter_mut().enumerate() {
                *v = from.f32(r + i * 4)?;
            }
            Ok(target::pose::Pose::checked(pose)?.0)
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        defaults.len() == rig.defaults.len(),
        "Source human defaults disagree with its controls"
    );
    Ok(defaults)
}

fn descriptor(bank: &Payload, index: usize, source: bool) -> Result<u32> {
    let row = *bank
        .array(0x68, 32, Some(if source { 0x80800577 } else { 0x80809002 }))?
        .get(index)
        .context("Human body descriptor")?;
    ensure!(
        bank.bytes::<16>(row)? == [0; 16] && matches!(bank.u16(row + 26)?, 1 | 2),
        "Human body descriptor playback unsupported"
    );
    let clips = bank.array(8, 4, Some(if source { 0x8080408D } else { 0x80808F48 }))?;
    bank.u32(
        *clips
            .get(usize::from(bank.u16(row + 24)?))
            .context("Human body clip index")?,
    )
}

fn idle(table: &Payload, choice: usize, source: bool) -> Result<Option<usize>> {
    let row = *table
        .array(24, 72, Some(if source { 0x808022D5 } else { 0x80803378 }))?
        .get(choice)
        .context("Stance row")?;
    let rows = table.array(row, 12, Some(if source { 0x80802237 } else { 0x8080338C }))?;
    if rows.len() != 1 {
        return Ok(None);
    }
    Ok(Some(table.u32(rows[0])? as usize))
}

fn layer_choices(p: &Payload, descriptor: usize, source: bool) -> Result<BTreeMap<u32, usize>> {
    let aliases = p.array(40, 2, Some(0x80800006))?;
    let alias = p.u16(*aliases.get(descriptor).context("Human layer descriptor")?)?;
    if alias == u16::MAX {
        return Ok(BTreeMap::new());
    }
    let route = *p
        .array(56, 32, Some(if source { 0x8080254E } else { 0x808034EF }))?
        .get(usize::from(alias))
        .context("Human layer route")?;
    let groups = p.array(8, 24, Some(if source { 0x808022CE } else { 0x80803724 }))?;
    let mut result = BTreeMap::new();
    for edge in p.array(route, 4, Some(if source { 0x808028E6 } else { 0x808034F1 }))? {
        let group = *groups
            .get(usize::from(p.u16(edge + 2)?))
            .context("Human layer group")?;
        let choice = usize::from(p.u16(edge)?);
        let choices = p.array(
            group,
            if source { 48 } else { 16 },
            Some(if source { 0x80802744 } else { 0x8080372E }),
        )?;
        ensure!(
            result
                .insert(
                    p.u32(group + 16)?,
                    *choices.get(choice).context("Human layer choice")?
                )
                .is_none(),
            "Repeated human layer group"
        );
    }
    Ok(result)
}

struct Conversion<'a> {
    source: &'a Source,
    native: &'a mut Reader,
    directory: &'a Path,
    defaults: &'a [[f32; 8]],
    rig: &'a target::control::Rig,
}

impl Conversion<'_> {
    fn layer(&mut self, source: u32, templates: &BTreeSet<u32>, index: usize) -> Result<Value> {
        ensure!(
            !templates.is_empty(),
            "Native holding clip template missing"
        );
        let mut rejected = Vec::new();
        for &template in templates {
            crate::cancellation::check()?;
            match self.clip(source, template, index) {
                Ok(clip) => return Ok(clip),
                Err(error) => rejected.push(format!("{template:08X}: {error:#}")),
            }
        }
        anyhow::bail!(
            "No compatible native holding variant for {source:08X}: {}",
            rejected.join(", ")
        )
    }

    fn clip(&mut self, source_tag: u32, template: u32, index: usize) -> Result<Value> {
        ensure!(
            self.source.reference(source_tag)? == SOURCE_CLIP,
            "Holding motion is not a source clip"
        );
        let from = self.source.read(source_tag)?;
        self.convert(&from, source_tag, template, index)
    }

    /// The source human action `name`'s one clip (source `states` and `bank`, the playable human
    /// lookup's) converted on native `template`, for native `descriptor`, without its resource
    /// events ([`without_resource_events`]), its selector markers translated
    /// ([`marker_selectors`], native `native_bank`). Its duration is the source descriptor's.
    #[allow(clippy::too_many_arguments)]
    fn action(
        &mut self,
        states: &Payload,
        bank: &Payload,
        native_bank: &Payload,
        name: u32,
        template: u32,
        descriptor: usize,
        index: usize,
    ) -> Result<Value> {
        let node = *super::first_person::conditional::names(states, true)?
            .get(&name)
            .with_context(|| format!("Source human action {name:08X} is absent"))?;
        ensure!(
            states.u64(node)? == 1,
            "Source human action {name:08X} needs a selector context"
        );
        let action =
            super::first_person::conditional::action(states, bank, node, true, &BTreeMap::new())?;
        let [choice] = &action.choices[..] else {
            anyhow::bail!("Source human action {name:08X} has weighted variants");
        };
        let tag = choice.clip()?;
        ensure!(
            self.source.reference(tag)? == SOURCE_CLIP,
            "Source human action {name:08X} plays no clip"
        );
        let (mut from, dropped) = without_resource_events(&self.source.read(tag)?)?;
        let (mapping, witnesses, equal) =
            marker_selectors(self.source, self.native, bank, native_bank)?;
        let mut selectors = Vec::new();
        for (at, frame, before) in markers(&from, true)? {
            let after = *mapping.get(&before).with_context(|| {
                format!("Source body marker selector {before} has no native witness")
            })?;
            from.0[at + 4] = after as u8;
            selectors.push(json!({"frame":frame,"source":before,"native":after}));
        }
        let mut clip = self.convert(&from, tag, template, index)?;
        clip["selectors"] = json!(selectors);
        clip["selector_witnesses"] = json!(witnesses);
        clip["selector_equal"] = json!(equal);
        let row = *bank
            .array(0x68, 32, Some(0x80800577))?
            .get(choice.descriptor)
            .context("Source human action descriptor")?;
        clip["duration"] = json!(bank.f32(row + 20)?);
        clip["descriptor"] = json!(descriptor);
        clip["source_descriptor"] = json!(choice.descriptor);
        clip["source_action"] = json!(name);
        clip["dropped_events"] = json!(dropped);
        Ok(clip)
    }

    fn convert(
        &mut self,
        from: &Payload,
        source_tag: u32,
        template: u32,
        index: usize,
    ) -> Result<Value> {
        let to = self.native.tag(template, Some(0x80808F49))?;
        ensure!(
            usize::from(from.u8(0x12A)?) == self.rig.bind.len()
                && usize::from(from.u8(0x12B)?) == self.rig.defaults.len(),
            "Holding clip uses another human rig"
        );
        ensure!(
            from.u32(0x164)? == to.u32(0x180)?,
            "Holding clip blend mode differs"
        );
        let source_groups = from.array(0x150, 8, Some(0x80800380))?;
        let target_groups = to.array(0x170, 8, Some(0x8080907F))?;
        ensure!(
            source_groups.len() == target_groups.len()
                && source_groups
                    .iter()
                    .zip(target_groups)
                    .all(|(&a, b)| from.0[a..a + 8] == to.0[b..b + 8]),
            "Holding clip control groups differ"
        );
        let bones = (0..u16::try_from(self.rig.bind.len())?).collect::<Vec<_>>();
        let (converted, report) = convert_bound(&from, Some((&to, &bones)))?;
        ensure!(
            report["audio"]["patches"]
                .as_array()
                .context("Holding cue patches")?
                .is_empty(),
            "Holding clip cue needs private audio binding"
        );
        let converted = if converted.u8(0x181)? == 0 {
            target::clip::bind_defaults(&converted, self.defaults)?
        } else {
            converted
        };
        for frame in [0, usize::from(converted.u16(0x13C)?) - 1] {
            target::clip::sample(&converted, &self.rig.defaults, frame)?;
        }
        let file = format!("character/clip-{index}.bin");
        fs::write(self.directory.join(&file), &converted.0)?;
        Ok(
            json!({"file":file,"source":source_tag,"template":template,"duration":f64::from(converted.u16(0x13C)?)/30.,"report":report}),
        )
    }
}

#[allow(clippy::cognitive_complexity)]
pub(in crate::d1_roi::native) fn prepare(
    source: &Source,
    runtime: &Value,
    native: &mut Reader,
    native_rig: &Value,
    directory: &Path,
    private: u32,
    sword_heavy: Option<(u32, u32)>,
) -> Result<Value> {
    let rig_evidence = super::super::rig::validate(source, native)?;
    let (source_profile, mut binding) = profile(source, runtime, native, native_rig)?;
    binding["private"] = json!(private);
    let parent = u32::try_from(binding["parent"].as_u64().context("Native profile")?)?;
    // The attachment name drives both views. Its native first-person dictionary
    // needs the same private alias even when no first-person source clip converts.
    // A third-person-only weapon has no first-person lookup to alias.
    let fp_parameters =
        if let Some(owner) = controls::optional_owner(native_rig, true, 0x8080344B, false)? {
            let lookup = native.tag(owner, Some(0x80809C36))?;
            let parameters = lookup.u32(lookup.pointer(24)? + 0x94)?;
            target::state::parameter::alias(
                native.tag(parameters, Some(0x80808EE1))?.as_ref(),
                3,
                parent,
                private,
            )?;
            Some(parameters)
        } else {
            None
        };
    let lookup = native.tag(0x80EF62E5, Some(0x80809C36))?;
    let lp = lookup.pointer(24)?;
    let pose = native.tag(0x8161D5F7, Some(0x80809C36))?;
    let pp = pose.pointer(24)?;
    ensure!(
        lookup.u32(lp - 4)? == 0x8080344B
            && pose.u32(pp - 4)? == 0x80803640
            && lookup.u32(lp + 0x90)? == pose.u32(pp + 0x108)?,
        "Native human controller differs"
    );
    let source_lookup = source.read(crate::d1_roi::platform::tag(SOURCE_LOOKUP_OWNER))?;
    let sl = source_lookup.pointer(24)?;
    let source_pose = source.read(crate::d1_roi::platform::tag(SOURCE_POSE_OWNER))?;
    let sp = source_pose.pointer(24)?;
    ensure!(
        source_lookup.u32(sl - 4)? == SOURCE_LOOKUP
            && source_pose.u32(sp - 4)? == 0x80802790
            && source_lookup.u32(sl + crate::d1_roi::platform::lookup(0xA8))?
                == source_pose.u32(sp + crate::d1_roi::platform::pose(0x108))?,
        "Source playable human controller differs"
    );
    let source_tag = |tag, class| -> Result<Payload> {
        ensure!(
            source.reference(tag)? == class,
            "Source human table class differs"
        );
        source.read(tag)
    };
    let sb = source_tag(
        source_lookup.u32(sl + crate::d1_roi::platform::lookup(0xA8))?,
        SOURCE_BANK,
    )?;
    let sd = source_tag(
        source_lookup.u32(sl + crate::d1_roi::platform::lookup(0xAC))?,
        0x80800368,
    )?;
    let st = source_tag(
        source_lookup.u32(sl + crate::d1_roi::platform::lookup(0xB8))?,
        0x8080287E,
    )?;
    let ss = source_tag(
        source_lookup.u32(sl + crate::d1_roi::platform::lookup(0xBC))?,
        0x808025D6,
    )?;
    let layers = source_tag(
        source_pose.u32(sp + crate::d1_roi::platform::pose(0x118))?,
        0x80802919,
    )?;
    let source_states = source_tag(
        source_lookup.u32(sl + crate::d1_roi::platform::lookup(0xB4))?,
        0x8080222A,
    )?;
    fs::create_dir_all(directory.join("character"))?;
    let mut files = BTreeMap::new();
    let mut tags = BTreeMap::new();
    let mut payloads = BTreeMap::new();
    for (key, tag, class) in [
        ("skeleton", 0x80C22410, 0x80809C36),
        ("controls", 0x80BFCB38, 0x80809C36),
        ("pose", 0x8161D5F7, 0x80809C36),
        ("bank", lookup.u32(lp + 0x90)?, 0x808036F6),
        ("parameters", lookup.u32(lp + 0x94)?, 0x80808EE1),
        ("states", lookup.u32(lp + 0x9C)?, 0x80803465),
        ("layers", pose.u32(pp + 0x11C)?, 0x808034EB),
        ("directions", pose.u32(pp + 0x114)?, 0x8080348E),
        ("stance_table", lookup.u32(lp + 0xB4)?, 0x8080345F),
        ("stance_selector", lookup.u32(lp + 0xB8)?, 0x80803478),
    ] {
        let data = native.tag(tag, Some(class))?;
        let file = format!("character/{key}.bin");
        fs::write(directory.join(&file), &data.0)?;
        files.insert(key.to_owned(), file);
        tags.insert(key, tag);
        payloads.insert(key, data);
    }
    if let Some(tag) = fp_parameters {
        let data = native.tag(tag, Some(0x80808EE1))?;
        let key = "first_person_parameters";
        let file = format!("character/{key}.bin");
        fs::write(directory.join(&file), &data.0)?;
        files.insert(key.to_owned(), file);
        tags.insert(key, tag);
        payloads.insert(key, data);
    }
    let rig = target::control::Rig::read_character(&payloads["skeleton"], &payloads["controls"])?;
    let defaults = compatible_controls(source, &payloads["controls"], &rig)?;
    target::state::parameter::alias(&payloads["parameters"], 3, parent, private)?;
    let pairs = selection::pairs(
        &sd,
        &payloads["parameters"],
        &ss,
        &payloads["stance_selector"],
        source_profile,
        parent,
    )?;
    let mut conversion = Conversion {
        source,
        native,
        directory,
        defaults: &defaults,
        rig: &rig,
    };
    let mut clips = Vec::new();
    let mut extras = Vec::new();
    let mut routes = BTreeMap::new();
    let mut rejected = Vec::new();
    let mut bodies = BTreeMap::<(usize, usize), usize>::new();
    let source_clips = sb.array(8, 4, Some(0x8080408D))?;
    let native_clips = payloads["bank"].array(8, 4, Some(0x80808F48))?;
    for (native_choice, source_choices) in pairs {
        let attempt = (|| -> Result<(usize, usize, Value, Vec<Value>)> {
            ensure!(
                source_choices.len() == 1,
                "Shared contexts select different source stances"
            );
            let source_choice = *source_choices.first().unwrap();
            let si = idle(&st, source_choice, true)?.context("Source idle has multiple clips")?;
            let ni = idle(&payloads["stance_table"], native_choice, false)?
                .context("Native idle has multiple clips")?;
            let source_tag = descriptor(&sb, si, true)?;
            let native_tag = descriptor(&payloads["bank"], ni, false)?;
            // The complete shared parameter domain pairs this stance with one source
            // stance. Clip names can change between eras. The selected source body
            // still has to satisfy the human rig, control and constraint contracts.
            let source_layers = layer_choices(&layers, si, true)?;
            let native_layers = layer_choices(&payloads["layers"], ni, false)?;
            let mut holds = Vec::new();
            let mut added = Vec::new();
            let mut has_grip = false;
            for (name, option) in source_layers {
                // Only constant drivers have the same parameter semantics in both games.
                if layers.u32(option + 16)? != 1 || layers.f32(option + 20)? != 1. {
                    continue;
                }
                let Some(&choice) = native_layers.get(&name) else {
                    continue;
                };
                let native_options = payloads["layers"].array(choice, 64, Some(0x80803730))?;
                ensure!(!native_options.is_empty(), "Native hold has no options");
                let mut templates = BTreeSet::new();
                for &o in &native_options {
                    ensure!(
                        payloads["layers"].u32(o + 32)? == 1
                            && payloads["layers"].f32(o + 36)? == 1.,
                        "Native holding driver is dynamic"
                    );
                    for weight in payloads["layers"].array(o, 12, Some(0x80803737))? {
                        templates.insert(
                            payloads["bank"].u32(
                                *native_clips
                                    .get(payloads["layers"].u32(weight)? as usize)
                                    .context("Native holding clip")?,
                            )?,
                        );
                    }
                }
                let mut weights = Vec::new();
                for row in layers.array(option, 12, Some(0x80802687))? {
                    let tag = sb.u32(
                        *source_clips
                            .get(layers.u32(row)? as usize)
                            .context("Source holding clip")?,
                    )?;
                    let source_clip = source.read(tag)?;
                    has_grip |= source_clip.u8(0x165)? == 2;
                    let weight = layers.f32(row + 4)?;
                    ensure!(weight >= 0., "Negative source holding weight");
                    // A donor layer can contain several blend modes. One fully
                    // compatible template is sufficient for this source choice.
                    let clip =
                        conversion.layer(tag, &templates, 10000 + extras.len() + added.len())?;
                    weights.push(json!({"clip":extras.len()+added.len(),"weight":weight}));
                    added.push(clip);
                }
                ensure!(!weights.is_empty(), "Source holding layer is empty");
                holds.push(json!({"name":name,"clips":weights}));
            }
            ensure!(
                has_grip,
                "Stance has no compatible source replacement grip layer"
            );
            let mut clip = conversion.clip(source_tag, native_tag, clips.len())?;
            let source_descriptor = sb.array(0x68, 32, Some(0x80800577))?[si];
            clip["duration"] = json!(sb.f32(source_descriptor + 20)?);
            clip["descriptor"] = json!(ni);
            clip["source_descriptor"] = json!(si);
            clip["holding_layers"] = json!(holds);
            Ok((ni, si, clip, added))
        })();
        match attempt {
            Ok((ni,si,clip,added))=>{
                let index=if let Some(&i)=bodies.get(&(ni,si)) {i} else {
                    let i=clips.len(); clips.push(clip);extras.extend(added);bodies.insert((ni,si),i);i
                };
                routes.insert(native_choice,BTreeMap::from([(0,BTreeMap::from([(ni,index)]))]));
            }
            Err(error)=>rejected.push(json!({"native_choice":native_choice,"source_choices":source_choices,"reason":format!("{error:#}")})),
        }
    }
    ensure!(
        !clips.is_empty(),
        "No compatible D1 standing or crouched grip converted: {}",
        serde_json::to_string(&rejected)?
    );
    // A PS4 sword's full-energy heavy clip joins the body clips; its failure leaves the stance.
    let sword = sword_heavy.map(|heavy| {
        sword_routes(
            &mut conversion,
            &payloads,
            &source_states,
            &sb,
            parent,
            heavy,
            clips.len(),
        )
    });
    let (mut actions, stock_routes, mut skipped) = (Vec::new(), Vec::<Value>::new(), Vec::new());
    match sword {
        Some(Ok((action, clip))) => {
            clips.push(clip);
            actions.push(action);
        }
        Some(Err(error)) => skipped.push(json!({"reason":format!("{error:#}")})),
        None => {}
    }
    let body_count = clips.len();
    for clip in &mut clips {
        let Some(layers) = clip.get_mut("holding_layers") else {
            continue;
        };
        for layer in layers.as_array_mut().unwrap() {
            for weight in layer["clips"].as_array_mut().unwrap() {
                weight["clip"] = json!(weight["clip"].as_u64().unwrap() + body_count as u64);
            }
        }
    }
    clips.extend(extras);
    let mut result = json!({"schema":2,"files":files,"clips":clips,"actions":actions,"tables":[{"kind":"stance","table":tags["stance_table"],"selector":tags["stance_selector"],"class":0x8080345Fu32,"branches":[{"conditions":{},"routes":routes}]}],"binding":binding,"private":private,"source_profiles":{"source":source_profile,"native_parent":parent,"lookup":SOURCE_LOOKUP_OWNER,"pose":SOURCE_POSE_OWNER,"rig":rig_evidence},"unconverted":rejected,"retained_native_behavior":["Dynamic aim and layer weights","Directional motion","Walking and running","Combat actions and events"],"gameplay_verified":false});
    result["sword_heavy_profile"] = json!(sword_heavy.map(|(profile, _)| profile));
    // Set only when the route stands: both grounded heavy rows swing the source slam then.
    result["sword_heavy_action"] = json!(
        sword_heavy
            .filter(|_| !actions.is_empty())
            .map(|(_, action)| action)
    );
    result["stock_routes"] = json!(stock_routes);
    result["stock_routes_skipped"] = json!(skipped);
    for (key, tag) in tags {
        result[key] = json!(tag);
    }
    Ok(result)
}

impl Source {
    /// Refresh only character motion in an editable prepared graph. Callers stage a copy first.
    pub fn refresh_weapon_character(
        &self,
        directory: &Path,
        native: &Path,
    ) -> Result<crate::GraphReference> {
        self.unchanged()?;
        let directory = crate::io::outside(
            directory,
            self.report.packages.parent().context("Source root")?,
        )?;
        crate::io::outside(&directory, native.parent().context("Native root")?)?;
        let _stock = self.stock_scope(native);
        let path = directory.join("asset-graph.json");
        let mut graph: Value = serde_json::from_slice(&fs::read(&path)?)?;
        ensure!(
            graph["source"] == "d1_roi" && graph["kind"] == "weapon",
            "Character refresh requires a Rise of Iron weapon graph"
        );
        let item = crate::graph::hash(&graph, "item_hash")?;
        let private = super::super::weapon::key(&format!("d1/character/{item:08X}"));
        let mut reader = Reader::discovery(native, &directory.join("character-readback"), false)?;
        // The heavy frame and source action the import chose from the sword's special talent;
        // the sword rows swing the source slam on both grounded heavies only when it was routed.
        let word = |key: &str| {
            graph["animation"]["character"][key]
                .as_u64()
                .map(u32::try_from)
                .transpose()
        };
        let sword_heavy = word("sword_heavy_profile")?.zip(word("sword_heavy_action")?);
        let character = prepare(
            self,
            &graph["rendering"][0]["source_runtime"],
            &mut reader,
            &graph["rendering"][0]["native_runtime"],
            &directory,
            private,
            sword_heavy,
        )?;
        ensure!(
            sword_heavy.is_none() || character["sword_heavy_action"].is_u64(),
            "The sword's full-energy heavy clip no longer converts: {}",
            character["stock_routes_skipped"]
        );
        if !graph["animation"].is_object() {
            graph["animation"] = json!({});
        }
        graph["animation"]["character"] = character;
        graph["animation"]["character_status"] = json!("linked");
        graph["animation"]
            .as_object_mut()
            .unwrap()
            .remove("character_reason");
        crate::io::write_json(&path, &graph)?;
        reader.finish()?;
        self.unchanged()?;
        crate::GraphReference::new(&directory, item)
    }
}
