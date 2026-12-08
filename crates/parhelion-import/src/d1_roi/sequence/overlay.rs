//! Source shader overlay events become native overlay events that play Shadowkeep's own overlay.
//!
//! Rise of Iron draws a shader over the target's meshes with event `808007A2` (kind 1, `28`
//! bytes): the overlay at `+20` and a word at `+24`. Shadowkeep's event is `80806B98` (kind 5,
//! `140` bytes) with the overlay (`808071D9`: one technique per mesh kind) at `+40`. Bungie ported
//! Rise of Iron's solar burn status sequence (Young Wolf's Howl's `80A7E350`) as globals sequence
//! `815B905C`, keeping its event names and timing, and its overlay event names globals overlay
//! `80FEA47D`: the same base (`80C23E40`), textures and heat curve as the port of the source
//! overlay (`80FDE22F`, activities only), shaded red to orange to yellow. A source overlay with a
//! counterpart in [`PORTS`] becomes that overlay event, written as the stock one is: no
//! locator (`FF`), the overlay, no second resource, `18` at `+48` and three constant-one programs
//! at `+68`, `+B0` and `+F8`. Every other source overlay keeps its timing as a delay.
//!
//! Burning a Kell Echo with an Incendiary Grenade and with Hammer Strike raised live references
//! to `80FEA47D` (`techdump livetags`, 2026-11-28).
use super::*;
use crate::d1_roi::{Source, dependency};

/// Source overlays and the always-loaded stock overlay that plays the same look natively.
const PORTS: [(u32, u32); 1] = [(0x80A6_A4D4, 0x80FE_A47D)];

pub struct Overlay {
    offset: usize,
    overlay: u32,
    /// The source event's class and kind.
    source: (u32, u32),
    /// A sword overlay's private copy ([`native_resource`]), which the event names instead.
    private: Option<dependency::Asset>,
}

/// The class of an overlay: one technique per mesh kind.
pub(crate) const CLASS: u32 = 0x8080_71D9;

/// The overlay a PS4 sword's heavy action closure plays: Shadowkeep's sword heavy-action overlay,
/// which every stock full-energy sword heavy plays (Abide the Return `80BC8365`, Falling
/// Guillotine `81A6AC2A`, Crown-Splitter `80BC12D8`, `81A6AB6E`) and the game draws in the weapon
/// element's shader on the player. Each of its 21 techniques reads object channel 0 of the mesh
/// it draws on (TFX `4D 00`, unchecked) into an intensity term (output 3), which only stock gear
/// carries: on an imported weapon the draw passes a null block and the client faults at
/// exe+0x125E78E reading 0 (Young Wolf's Howl and Bolt-Caster grounded heavies, 2026-12-03;
/// renderer types 5 and 14). The channel's `x` is the weapon's element: `x / 3` picks the colour
/// of a four-stop gradient (`3A 12`, thresholds `0, 1/3, 2/3, 1`: kinetic white, solar orange,
/// arc blue, void violet), the order of [`super::light::FlashElement`]. The closure plays a
/// private copy per element whose techniques push that element's threshold instead
/// ([`native_resource`]): live with the solar one, Raze-Lighter's and Young Wolf's Howl's
/// full-energy heavies drew the element overlay without a fault, and Bolt-Caster drew it orange
/// (2026-12-03). The light-swing overlay `80F2F770` reads no object channel but is not the heavy's
/// look, and drew nothing on a heavy.
pub(crate) const SWORD_OVERLAY: u32 = 0x81A6_B60E;

thread_local! {
    static SWORD_ACTION: std::cell::Cell<Option<(u32, u32)>> = const { std::cell::Cell::new(None) };
}

/// While alive, a source kind-20 event (`8080052F`, which places a screen-effect volume) becomes
/// a native overlay event playing the overlay of `(overlay, element)` at the same time, shaded in
/// that element ([`super::light::FlashElement`] order). A PS4 sword's heavy action closure sets
/// it: its source action has no overlay of its own, and the element overlay only reaches the
/// player from the action slot. Dropping it restores the previous value.
pub(crate) struct SwordAction(Option<(u32, u32)>);

impl SwordAction {
    pub(crate) fn set(overlay: Option<(u32, u32)>) -> Self {
        Self(SWORD_ACTION.with(|cell| cell.replace(overlay)))
    }
}

impl Drop for SwordAction {
    fn drop(&mut self) {
        SWORD_ACTION.with(|cell| cell.set(self.0));
    }
}

impl Overlay {
    /// The overlay a source kind-20 event at `at` plays in a sword's action ([`SwordAction`]).
    pub fn sword(at: usize) -> Option<Self> {
        SWORD_ACTION
            .with(std::cell::Cell::get)
            .map(|(overlay, element)| Self {
                offset: at,
                overlay,
                source: (0x8080052F, 20),
                private: Some(dependency::Asset {
                    symbol: format!("sword-overlay-{overlay:08X}-{element}"),
                    class: CLASS,
                    // The stock overlay and the element, which [`native_resource`] completes with
                    // the packages.
                    payload: Payload(
                        overlay
                            .to_le_bytes()
                            .into_iter()
                            .chain(element.to_le_bytes())
                            .collect(),
                    ),
                    patches: Vec::new(),
                }),
            })
    }

    pub fn read(source: &Source, owner: &Payload, at: usize) -> Result<Self> {
        ensure!(
            crate::d1_roi::platform::ps4(),
            "Source overlay events convert on PS4 only"
        );
        ensure!(
            owner.u32(at.checked_sub(4).context("Source overlay marker")?)? == 0x808007A2
                && crate::d1_roi::platform::event_kind(owner, at)? == 1,
            "Source overlay class or kind differs"
        );
        owner.bytes::<0x28>(at)?;
        ensure!(
            owner.u32(at + 0x24)? == 0,
            "Source overlay event has fields without a native counterpart"
        );
        let resource = owner.u32(at + 0x20)?;
        let overlay = PORTS
            .iter()
            .find(|(from, _)| *from == resource)
            .map(|&(_, to)| to)
            .context("Source overlay has no Shadowkeep counterpart")?;
        source.unchanged()?;
        Ok(Self {
            offset: at,
            overlay,
            source: (0x808007A2, 1),
            private: None,
        })
    }

    pub fn mapping(&self) -> (usize, NativeEvent) {
        (
            self.offset,
            NativeEvent {
                source_class: self.source.0,
                source_kind: self.source.1,
                class: 0x80806B98,
            },
        )
    }

    /// A sword overlay's private copy, a dependency of its sequence.
    pub fn asset(&self) -> Option<&dependency::Asset> {
        self.private.as_ref()
    }

    /// Writes the event; a sword overlay's names its private copy through the returned patch.
    pub fn write(&self, target: &mut Payload, event: usize) -> Result<Option<ResourcePatch>> {
        target.bytes::<0x140>(event)?;
        let instance = usize::try_from(target.u64(event + 8)?)?;
        ensure!(
            target.u32(event.checked_sub(4).context("Native overlay marker")?)? == 0x80806B98
                && target.u32(event + 0x30)? == 5
                && target.u32(event + 4)? == 0x80806B97
                && target.u32(
                    instance
                        .checked_sub(4)
                        .context("Native overlay runtime marker")?
                )? == 0x80806B97
                && target.u64(instance + 8)? == event as u64,
            "Native overlay event pair, kind or class differs"
        );
        let mut output = target.clone();
        put(&mut output.0, event + 0x38, &[0; 0x108])?;
        put(&mut output.0, event + 0x38, &0xFFu32.to_le_bytes())?;
        let overlay = if self.private.is_some() {
            u32::MAX
        } else {
            self.overlay
        };
        put(&mut output.0, event + 0x40, &overlay.to_le_bytes())?;
        put(&mut output.0, event + 0x44, &u32::MAX.to_le_bytes())?;
        put(&mut output.0, event + 0x48, &0x18u32.to_le_bytes())?;
        super::light::unit_programs(&mut output, event, &[0x68, 0xB0, 0xF8])?;
        *target = output;
        Ok(self.private.as_ref().map(|asset| ResourcePatch {
            offset: event + 0x40,
            symbol: asset.symbol.clone(),
            source: self.source.0,
            source_class: self.source.0,
            native_class: CLASS,
        }))
    }
}

/// A sword overlay's private copy completed on its stock overlay ([`SWORD_OVERLAY`]) and element,
/// named in `leading`: each technique word, unresolved, and the private technique that replaces
/// it with its stock template. A private technique pushes the element's gradient threshold where
/// the stock one reads it from object channel 0 ([`super::light::element_constant`]), so it draws
/// on meshes without object channels in the weapon's own element.
pub(crate) fn native_resource(
    native: &mut crate::tiger::reader::Reader,
    leading: &Payload,
) -> Result<(Payload, Vec<(usize, dependency::Asset, u32)>)> {
    ensure!(
        leading.0.len() == 8 && leading.u32(0)? == SWORD_OVERLAY,
        "Private sword overlay names another overlay"
    );
    let element = leading.u32(4)?;
    ensure!(
        native.reference(SWORD_OVERLAY)? == CLASS,
        "Stock sword overlay class differs"
    );
    let mut overlay = (*native.tag(SWORD_OVERLAY, None)?).clone();
    let mut techniques = BTreeMap::<u32, dependency::Asset>::new();
    let mut shading = Vec::new();
    for at in (0..overlay.0.len().saturating_sub(3)).step_by(4) {
        let tag = overlay.u32(at)?;
        if !(0x8080_0000..0x8200_0000).contains(&tag)
            || native.reference(tag).ok() != Some(super::light::TECHNIQUE_CLASS)
        {
            continue;
        }
        if !techniques.contains_key(&tag) {
            let mut payload = (*native.tag(tag, None)?).clone();
            let replaced = super::light::element_constant(&mut payload, 0, element)?;
            ensure!(
                replaced > 0 && !super::light::reads_object_channel(&payload)?,
                "Stock sword overlay technique {tag:08X} reads its object channel otherwise"
            );
            techniques.insert(
                tag,
                dependency::Asset {
                    symbol: format!("sword-overlay-technique-{tag:08X}-{element}"),
                    class: super::light::TECHNIQUE_CLASS,
                    payload,
                    patches: Vec::new(),
                },
            );
        }
        put(&mut overlay.0, at, &u32::MAX.to_le_bytes())?;
        shading.push((at, techniques[&tag].clone(), tag));
    }
    ensure!(!shading.is_empty(), "Stock sword overlay has no techniques");
    Ok((overlay, shading))
}
