//! Named attachment events keep native trigger and acoustic profiles with source bank behavior.
use super::*;

fn hex(value: &Value) -> Result<u32> {
    Ok(u32::from_str_radix(
        value.as_str().context("audio hexadecimal identity")?,
        16,
    )?)
}

fn word(value: &Value) -> Result<u32> {
    Ok(u32::try_from(
        value.as_u64().context("source audio identity")?,
    )?)
}

fn sound(source: &Source, tag: u32, path: &str) -> Result<Value> {
    let cue = Cue::read(source, tag)?;
    ensure!(
        cue.media.iter().all(|tag| *tag != u32::MAX),
        "named audio has empty media slots"
    );
    let media = cue
        .media
        .iter()
        .map(|tag| format!("{tag:08X}"))
        .collect::<Vec<_>>();
    let ids = cue
        .media
        .iter()
        .map(|tag| source.reference(*tag).map(|id| format!("{id:08X}")))
        .collect::<Result<Vec<_>>>()?;
    Ok(
        json!({"tag":format!("{tag:08X}"),"event_id":format!("{:08X}",cue.events[0]),
        "secondary_event_id":format!("{:08X}",cue.events[1]),"bank":format!("{:08X}",cue.bank),
        "settings":cue.settings,"media":media,"media_ids":ids,"event_path":path}),
    )
}

fn group(source: &Source, owner: u32, parent: u32) -> Result<Value> {
    let p = source.read(parent)?;
    // Source parents use generated declaration classes. The fixed parent envelope and
    // the pointed class establish this group, rather than any one generated handle.
    ensure!(
        p.0.len() == 24 && p.u64(0)? == 24 && p.u64(8)? == 0 && p.u32(20)? == 0,
        "source named audio parent envelope differs"
    );
    let tag = p.u32(16)?;
    ensure!(
        source.reference(tag)? == 0x80800C96,
        "source named group class differs"
    );
    let p = source.read(tag)?;
    let mut events = Vec::new();
    let mut refused = Vec::new();
    let mut silent = Vec::new();
    let mut hashes = BTreeSet::new();
    for row in p.array(8, 24, Some(0x808003FD))? {
        let hash = p.u32(row)?;
        ensure!(
            hashes.insert(hash) && p.u32(row + 4)? == 0,
            "source named event identity differs"
        );
        let mut sounds = Vec::new();
        let mut reason = None;
        for at in p.array(row + 8, 32, Some(0x8080060E))? {
            ensure!(
                p.u32(at)? == 0x00030000
                    && p.u32(at + 4)? == 0
                    && p.u32(at + 8)? == 0x811C9DC5
                    && p.u32(at + 12)? == 0
                    && p.u32(at + 28)? == 0,
                "source named event has unsupported dispatch fields"
            );
            let path = p.pointer(at + 16)?;
            let bytes = p.0.get(path..).context("source named event path")?;
            let end = bytes
                .iter()
                .position(|b| *b == 0)
                .context("unterminated named event path")?;
            let path = std::str::from_utf8(&bytes[..end])?;
            let event = (path.starts_with("content/") || path.starts_with("content\\"))
                && path.ends_with(".wwise_event");
            if !event && crate::d1_roi::platform::ps4() {
                // A row without a path or a cue plays nothing in the source (Khvostov's first
                // ready event): it neither routes nor blocks the group's other events. A
                // sequence path refuses only its event, which keeps the native sound.
                if path.is_empty() && !present(p.u32(at + 24)?) {
                    continue;
                }
                reason = Some("named event requires sequence translation".to_owned());
                break;
            }
            ensure!(event, "named event requires sequence translation");
            // A cue whose bank holds only events without actions plays nothing in the source
            // either (the sidearms' sixth reload part, `audio::silent`).
            if crate::d1_roi::platform::ps4() && super::silent(source, p.u32(at + 24)?)? {
                continue;
            }
            match sound(source, p.u32(at + 24)?, path) {
                Ok(sound) => sounds.push(sound),
                // A cue whose bank only plays an object of another bank has no media rows.
                // Rise of Iron PS4 keeps such a cue beside complete ones in one group (No Land
                // Beyond's second ready cue), so only its event keeps the native sound.
                Err(error) if crate::d1_roi::platform::ps4() => {
                    reason = Some(format!("{error:#}"));
                    break;
                }
                Err(error) => return Err(error),
            }
        }
        if let Some(reason) = reason {
            refused.push(json!({"hash":format!("{hash:08X}"),"reason":reason}));
        } else if !sounds.is_empty() {
            events.push(json!({"hash":format!("{hash:08X}"),"sounds":sounds}));
        } else if crate::d1_roi::platform::ps4() {
            silent.push(json!(format!("{hash:08X}")));
        }
    }
    let mut group = json!({"owner":format!("{owner:08X}"),"parent":format!("{parent:08X}"),
        "group":format!("{tag:08X}"),"events":events});
    if !refused.is_empty() {
        group["refused_events"] = json!(refused);
    }
    if !silent.is_empty() {
        group["silent_events"] = json!(silent);
    }
    Ok(group)
}

fn inspect(source: &Source, runtime: &Value) -> Result<Value> {
    let content = word(&runtime["content_key"])?;
    let mut groups = Vec::new();
    for component in runtime["components"]
        .as_array()
        .context("source runtime components")?
    {
        if word(&component["class"])? != 0x80802580 {
            continue;
        }
        let tag = word(&component["owner"])?;
        ensure!(
            source.reference(tag)? == 0x80800861,
            "source attachment owner class differs"
        );
        let p = source.read(tag)?;
        let r = p.pointer(24)?;
        ensure!(
            p.u32(r - 4)? == 0x80802580,
            "source attachment resource differs"
        );
        let table = r + source.field(0x5D8, 0x538);
        let selected = p
            .array(table, 0xD8, Some(0x808031DE))?
            .into_iter()
            .filter(|at| p.u32(*at).ok() == Some(content))
            .collect::<Vec<_>>();
        ensure!(
            selected.len() <= 1,
            "source named audio selection is ambiguous"
        );
        // A weapon whose content key has no row takes the default row, the 0xD8 bytes just
        // before the table, as `weapon/runtime.rs` reads it. A fixed `r + 0x500` held only for
        // Xbox One: on PS4 it read into the table's header region (a provider declaration,
        // `80AAFFCA`), so Hawkmoon, Thorn and 30 other weapons kept the donor's sounds. Their
        // default row names the type's group (hand cannons: `80A7DFC3` -> generic `80AAC535`).
        let row = selected.first().copied().unwrap_or(table - 0xD8);
        let parent = p.u32(row + 0x88)?;
        if !present(parent) {
            continue;
        }
        groups.push(group(source, tag, parent)?);
    }
    Ok(json!({"named_groups":groups,"content_key":content}))
}

/// Source events with one playable cue that the native groups lack, such as the sixth reload
/// part (`EB22859D`) of Rise of Iron hand cannons, which Shadowkeep's hand cannon groups do not
/// declare. Each becomes an added event of the group holding the matched event with the nearest
/// hash, whose native sound it copies for its trigger and acoustic settings, so the clips'
/// dispatch of that hash plays the source cue.
fn add_missing_events(report: &mut Value) -> Result<()> {
    let matched = report["matched_events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if matched.is_empty() {
        return Ok(());
    }
    let mut added = Vec::new();
    let mut still = Vec::new();
    for event in report["unmatched_events"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let sounds = event["sounds"].as_array().cloned().unwrap_or_default();
        let playable = sounds.len() == 1
            && sounds[0]["media"]
                .as_array()
                .is_some_and(|media| !media.is_empty());
        if !playable {
            still.push(event);
            continue;
        }
        let hash = hex(&event["hash"])?;
        let mut template = None;
        for candidate in &matched {
            let distance = hex(&candidate["hash"])?.abs_diff(hash);
            if template.is_none_or(|(best, _)| distance < best) {
                template = Some((distance, candidate));
            }
        }
        let (_, template) = template.context("named audio template event")?;
        let natives = template["native_sounds"]
            .as_array()
            .context("named template sounds")?;
        ensure!(
            natives.len() == 1,
            "named template event has several sounds"
        );
        let mut entry = json!({"hash":event["hash"],"sounds":sounds,"added":true,
            "template_event":template["hash"],"native_sounds":natives,
            "native_group":template["native_group"],"mapping":"added_event"});
        // An added event whose hash the native group declares without media replaces that
        // native event when the build inserts it (PS4).
        if crate::d1_roi::platform::ps4() && event["native_without_media"] == true {
            entry["replaces_native"] = json!(true);
        }
        added.push(entry);
    }
    if added.is_empty() {
        return Ok(());
    }
    report["added_events"] = json!(added);
    report["status"] = json!(if still.is_empty() {
        "source_named_events"
    } else {
        "partial_source_named_events"
    });
    report["unmatched_events"] = json!(still);
    Ok(())
}

pub(in crate::d1_roi) fn prepare(
    source: &Source,
    runtime: &Value,
    native: &mut Reader,
    target: &mut Value,
    folder: &Path,
) -> Result<Value> {
    let source_routing = inspect(source, runtime)?;
    crate::tiger::audio::add_to_rig(native, target, false)?;
    let mut report = crate::tiger::audio::compatibility(&source_routing, &target["audio"]);
    report["source_routing"] = source_routing;
    if crate::d1_roi::platform::ps4() {
        add_missing_events(&mut report)?;
    }
    let events = report["matched_events"]
        .as_array()
        .context("matched named audio")?;
    if events.is_empty() {
        return Ok(report);
    }
    let mut cues = BTreeSet::new();
    for event in events
        .iter()
        .chain(report["added_events"].as_array().into_iter().flatten())
    {
        let sources = event["sounds"].as_array().context("named source sounds")?;
        let targets = event["native_sounds"]
            .as_array()
            .context("named native sounds")?;
        // A single cue per event keeps trigger multiplicity and avoids pairing distinct
        // layered cue lists by incidental order. Layers within its bank remain intact.
        ensure!(
            sources.len() == 1 && targets.len() == 1,
            "named audio cue multiplicity needs translation"
        );
        cues.insert(hex(&sources[0]["tag"])?);
    }
    let (media, banks) = named_assets(source, native, folder, &cues)?;
    report["authoring_schema"] = json!(3);
    report["runtime_entity"] = target["runtime_entity"].clone();
    report["transcoded_media"] = json!(media);
    report["converted_banks"] = json!(banks);
    report["bank_fallbacks"] = json!([]);
    report["cue_settings"] = json!("selected_native_event");
    report["source_media_imported"] = json!(true);
    Ok(report)
}

/// Converts the banks and media of source cues that are each instantiated privately beside a
/// native cue, into the graph's `named-audio` folder. Returns the transcoded media rows and the
/// converted bank rows.
fn named_assets(
    source: &Source,
    native: &mut Reader,
    folder: &Path,
    cues: &BTreeSet<u32>,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let directory = folder.join("named-audio");
    let prepared = prepare_route(source, native, &directory, cues, Route::Named)?;
    let owned = prepared["nodes"]
        .as_array()
        .context("prepared audio nodes")?
        .iter()
        .filter_map(|node| node.get("audio_bank"))
        .map(|bank| serde_json::from_value::<bank::Bank>(bank.clone()))
        .collect::<std::result::Result<Vec<_>, _>>()?
        .into_iter()
        .flat_map(|bank| bank.objects)
        .collect::<BTreeSet<_>>();
    let mut media = Vec::new();
    let mut banks = Vec::new();
    for node in prepared["nodes"]
        .as_array()
        .context("prepared audio nodes")?
    {
        if node["storage"] == "audio_media" {
            media.push(json!({"source_tag":format!("{:08X}",word(&node["source_media_tag"])?),
                "media_id":format!("{:08X}",word(&node["source_media_id"])?),
                "file":format!("named-audio/{}",node["file"].as_str().context("audio file")?),"codec":"pcm_s16le"}));
        } else if node["storage"] == "audio_bank" {
            let bank: bank::Bank = serde_json::from_value(node["audio_bank"].clone())?;
            ensure!(
                bank.bank_dependencies().is_empty(),
                "named cue depends on another bank"
            );
            ensure!(
                bank.external_objects().is_disjoint(&owned),
                "named cue depends on private objects in another bank"
            );
            let tag = word(&node["source_bank_tag"])?;
            let file = format!("named-audio/{tag:08X}.bank.json");
            fs::write(folder.join(&file), serde_json::to_vec(&bank)?)?;
            banks.push(json!({"source_tag":format!("{tag:08X}"),"file":file,"version":113,"routing":"source"}));
        }
    }
    Ok((media, banks))
}

/// Whether a native cue is a shell: no media array, and a bank that holds only events and
/// actions, so its Play action targets an object of another bank. Shadowkeep's No Land Beyond
/// bolt cues `80BBE484..8D` take this form (bank `80BBE483` = event `107CB05E` and one Play of
/// `04790BE8`). The object's bank loads only with the Shadowkeep content that owns it, so an
/// imported weapon that fires such a cue plays nothing.
fn native_shell(native: &mut Reader, tag: u32) -> Result<bool> {
    if native.reference(tag)? != 0x80809802 {
        return Ok(false);
    }
    let cue = native.tag(tag, Some(0x80809802))?;
    if cue.0.len() != 0x30 {
        return Ok(false);
    }
    let bank = native.tag(cue.u32(0x14)?, None)?;
    let mut at = 0;
    let mut kinds = BTreeSet::new();
    while at + 8 <= bank.0.len() {
        let size = bank.u32(at + 4)? as usize;
        let body = bank
            .0
            .get(at + 8..at + 8 + size)
            .context("native shell bank chunk")?;
        if &bank.0[at..at + 4] == b"HIRC" {
            let count = u32::from_le_bytes(body.get(..4).context("HIRC count")?.try_into()?);
            let mut object = 4;
            for _ in 0..count {
                kinds.insert(*body.get(object).context("HIRC object type")?);
                let length = u32::from_le_bytes(
                    body.get(object + 1..object + 5)
                        .context("HIRC object size")?
                        .try_into()?,
                ) as usize;
                object += 5 + length;
            }
        }
        at += 8 + size;
    }
    Ok(kinds.contains(&3) && kinds.iter().all(|kind| matches!(kind, 3 | 4)))
}

/// First-person clip resource events whose matched native cue is a shell ([`native_shell`])
/// play the source cue instead, when it is complete: each becomes a `clip_events` row
/// (`clip_name`, `event_index`, the source sound, and the shell as native template and as
/// `clip_resource`, the cue the converted clip names now), and its bank and media join the named
/// audio. Parhelion's clip audio authoring gives each a private cue with the shell's settings.
pub(in crate::d1_roi) fn add_clip_events(
    source: &Source,
    native: &mut Reader,
    target: &Value,
    report: &mut Value,
    first_person: &Value,
    folder: &Path,
) -> Result<()> {
    let mut named = BTreeMap::<(u32, usize), Vec<(u32, u32, String)>>::new();
    for key in ["clips", "extra_clips"] {
        for clip in first_person[key].as_array().into_iter().flatten() {
            let Some(events) = clip["report"]["audio"]["events"].as_array() else {
                continue;
            };
            let file = clip["file"].as_str().context("first-person clip file")?;
            let name = Payload(fs::read(folder.join(file))?).u32(0x120)?;
            for (index, event) in events.iter().enumerate() {
                let (Some(resource), Some(cue), Some(path)) = (
                    event["native_resource"].as_u64(),
                    event["source_resource"].as_u64(),
                    event["path"].as_str(),
                ) else {
                    continue;
                };
                if !path.ends_with(".wwise_event") {
                    continue;
                }
                named.entry((name, index)).or_default().push((
                    u32::try_from(resource)?,
                    u32::try_from(cue)?,
                    path.to_owned(),
                ));
            }
        }
    }
    let mut rows = Vec::new();
    let mut skipped = Vec::new();
    let mut cues = BTreeSet::new();
    let media_template = super::template(native, 26, 6)?;
    for ((name, index), bindings) in named {
        let (resource, cue, path) = bindings[0].clone();
        // Every clip of a name is patched alike, so they must agree on the event.
        if bindings.iter().any(|binding| *binding != bindings[0])
            || !native_shell(native, resource)?
        {
            continue;
        }
        let sound = match sound(source, cue, &path) {
            Ok(sound) => sound,
            Err(error) => {
                skipped.push(
                    json!({"clip_name":format!("{name:08X}"),"event_index":index,
                    "native_cue":format!("{resource:08X}"),"reason":format!("{error:#}")}),
                );
                continue;
            }
        };
        let mut shell = crate::tiger::audio::sound_assets(native, resource, false)?;
        shell["media_template"] = json!(format!("{media_template:08X}"));
        cues.insert(cue);
        rows.push(
            json!({"clip_name":format!("{name:08X}"),"event_index":index,"sounds":[sound],
            "native_sounds":[shell],"clip_resource":format!("{resource:08X}"),
            "mapping":"native_shell_cue"}),
        );
    }
    if !skipped.is_empty() {
        report["clip_events_skipped"] = json!(skipped);
    }
    if rows.is_empty() {
        return Ok(());
    }
    merge_assets(source, native, target, report, folder, &cues)?;
    report["clip_events"] = json!(rows);
    Ok(())
}

/// Converts the banks and media of `cues` and adds them to the named audio, once per source bank
/// or media tag, as source routed audio.
fn merge_assets(
    source: &Source,
    native: &mut Reader,
    target: &Value,
    report: &mut Value,
    folder: &Path,
    cues: &BTreeSet<u32>,
) -> Result<()> {
    let (media, banks) = named_assets(source, native, folder, cues)?;
    if report["authoring_schema"] != 3 {
        report["authoring_schema"] = json!(3);
        report["runtime_entity"] = target["runtime_entity"].clone();
        report["bank_fallbacks"] = json!([]);
        report["cue_settings"] = json!("selected_native_event");
        report["source_media_imported"] = json!(true);
    }
    for (key, rows) in [("transcoded_media", media), ("converted_banks", banks)] {
        let list = report[key].as_array().cloned().unwrap_or_default();
        let mut merged = list.clone();
        for row in rows {
            if !list
                .iter()
                .any(|old| old["source_tag"] == row["source_tag"])
            {
                merged.push(row);
            }
        }
        report[key] = json!(merged);
    }
    Ok(())
}
