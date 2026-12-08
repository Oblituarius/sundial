//! The native template graph whose owners a source effect graph's owners translate from.
use super::*;

/// Stock owners that join a fallback template from a lender graph, by family: the owner's tag,
/// its payload and the lender graph that registers it.
pub(super) type Borrowed = BTreeMap<Family, (u32, Payload, Payload)>;

pub(super) struct Choice {
    pub(super) template: Template,
    /// Empty unless the template is a fallback one.
    pub(super) borrowed: Borrowed,
}

/// The first listed template that fits the source families, or failing that the first fallback
/// template whose missing families can be borrowed. Templates are read in list order.
pub(super) fn choose(
    native: &mut Reader,
    owners: &[intake::Owner],
    families: &BTreeSet<Family>,
) -> Result<Choice> {
    if let Some(template) = listed(native, families)? {
        return Ok(Choice {
            template,
            borrowed: Borrowed::new(),
        });
    }
    let (template, borrowed) = fallback(native, owners, families)?;
    Ok(Choice { template, borrowed })
}

/// Template `tag`, which must hold every source family and may add only an effect context, which
/// no connection names and is left out, as [`listed`] allows.
pub(super) fn forced(native: &mut Reader, tag: u32, families: &BTreeSet<Family>) -> Result<Choice> {
    let template = Template::read(native, tag)?;
    let provided = template.owners.keys().copied().collect::<BTreeSet<_>>();
    ensure!(
        provided.is_superset(families)
            && provided
                .difference(families)
                .all(|family| *family == Family::Context),
        "Native template {tag:08X} does not hold the source owner families"
    );
    Ok(Choice {
        template,
        borrowed: Borrowed::new(),
    })
}

/// An exact family match wins. Otherwise a template may add only a channel bank and a receiver,
/// whose rows then have no source counterpart and are left out with them, as Rise of Iron machine
/// gun spawn `80A6A704`, with effect context, sequence and category owners only, takes
/// `80B80F16`. The first such superset is kept while the exact search continues. Failing that, a
/// template may also add an effect context that no connection names, which is left out the same
/// way, since a translated graph holds only owners with a source counterpart: Rise of Iron sword
/// strikes `80A88E3A` and `80A88E3B` have a network, receiver, sequence, category and channel bank,
/// which no stock graph has without an effect context.
fn listed(native: &mut Reader, families: &BTreeSet<Family>) -> Result<Option<Template>> {
    let mut superset = None;
    let mut with_context = None;
    for &candidate in &TEMPLATES {
        let template = Template::read(native, candidate)?;
        let provided = template.owners.keys().copied().collect::<BTreeSet<_>>();
        if provided == *families {
            return Ok(Some(template));
        }
        if !provided.is_superset(families) {
            continue;
        }
        let extra = provided.difference(families).copied().collect::<Vec<_>>();
        if superset.is_none()
            && extra
                .iter()
                .all(|family| matches!(family, Family::Channel | Family::Receiver))
        {
            superset = Some(template);
        } else if with_context.is_none()
            && extra.iter().all(|family| {
                matches!(family, Family::Channel | Family::Receiver | Family::Context)
            })
            && unlinked(&template, Family::Context)
        {
            with_context = Some(template);
        }
    }
    Ok(superset.or(with_context))
}

/// Whether no connection of the template names its owner of `family`.
fn unlinked(template: &Template, family: Family) -> bool {
    let Some(&(ordinal, _, _)) = template.owners.get(&family) else {
        return true;
    };
    template
        .links
        .connections
        .iter()
        .chain(&template.links.named_connections)
        .all(|connection| {
            [&connection.consumer, &connection.provider]
                .iter()
                .all(|endpoint| endpoint.selector != ordinal as u64)
        })
}

/// Failing both, a fallback template may lack families whose source owner is a shared framework
/// owner. Their stock owners join from a lender graph that names the same stock owner, keeping
/// that graph's registrations and unbound requests, since each component's registrations come
/// from its own entity.
fn fallback(
    native: &mut Reader,
    owners: &[intake::Owner],
    families: &BTreeSet<Family>,
) -> Result<(Template, Borrowed)> {
    // The stock counterpart of each family whose source owner is a framework owner.
    let shared = owners
        .iter()
        .filter_map(|(_, owner, _, family)| {
            let family = (*family)?;
            FRAMEWORK
                .iter()
                .find(|(source, _)| crate::d1_roi::platform::tag(*source) == *owner)
                .map(|&(_, stock)| (family, stock))
        })
        .collect::<BTreeMap<_, _>>();
    let mut found = None;
    for &candidate in &FALLBACK_TEMPLATES {
        let template = Template::read(native, candidate)?;
        let provided = template.owners.keys().copied().collect::<BTreeSet<_>>();
        let missing = families.difference(&provided).copied().collect::<Vec<_>>();
        if !provided
            .difference(families)
            .all(|family| matches!(family, Family::Channel | Family::Receiver))
            || !missing.iter().all(|family| shared.contains_key(family))
        {
            continue;
        }
        let borrowed = borrow(native, &missing, &shared)?;
        if families
            .iter()
            .all(|family| template.owners.contains_key(family) || borrowed.contains_key(family))
        {
            found = Some((template, borrowed));
            break;
        }
    }
    found.with_context(|| {
        format!("No native effect template has the source graph's owner families {families:?}")
    })
}

/// Each missing family's stock owner from the first listed template or lender graph that names
/// the family's shared stock owner. A family no graph names is left out.
fn borrow(
    native: &mut Reader,
    missing: &[Family],
    shared: &BTreeMap<Family, u32>,
) -> Result<Borrowed> {
    let mut borrowed = Borrowed::new();
    for &family in missing {
        for &lender in TEMPLATES.iter().chain(&LENDERS) {
            let lender = Template::read(native, lender)?;
            if let Some((_, tag, owner)) = lender.owners.get(&family)
                && shared.get(&family) == Some(tag)
            {
                borrowed.insert(family, (*tag, owner.clone(), lender.graph.clone()));
                break;
            }
        }
    }
    Ok(borrowed)
}
