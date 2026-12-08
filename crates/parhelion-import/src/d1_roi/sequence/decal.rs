//! Source decal events become native kind-23 events that place Bungie's port of the resource.
//!
//! Correction (2026-12-02, Ghidra): native kind 23 places a SCREEN-EFFECT VOLUME (`8080707E`)
//! in the pool the map's grade volumes share (`7FF63BCBE970`), not a ground decal. Its effect
//! acts while the camera is inside the extents (`+10/+14`). Sword closures keep these events as
//! delays (`closure::Sword`): the scorch port below flashed the whole screen white. The
//! "private copy never drew" note below was looking for a ground mark the resource never draws.
//!
//! Source `8080052F` (kind 20, `24` bytes on PS4) names a decal (`80801B7B`) at `+20` and its
//! locator ordinal in the PS4 byte `+1D`. The node ends there: what follows is the next node's
//! class marker or, after a sequence's last node, its next array (the locator array, `80800184`). Native `808093C2` (kind 23, `118` bytes) holds the locator ordinal at `+40` and
//! the decal (`8080707E`) at `+44`, followed by three constant-one programs written here.
//! Shadowkeep keeps ported Rise of Iron decals with the same header (flags and extents, `+08` to
//! `+28`) and its own textures and techniques, so each source decal with a port in [`PORTS`]
//! places that stock decal itself, as every stock sequence names its decals. A private copy of
//! the port (same bytes under a Parhelion tag id) was placed in game and never drew: Young Wolf's
//! Howl's full-energy heavy scorch had a live decal handle on a ground-facing locator like the
//! solar detonation's and stayed invisible, while the stock strike scorch of the donor's jump
//! slam (sequence `81A6AC31`, decal `80C195A9`) drew on the same ground (2026-11-28). A source
//! decal without a port keeps its timing as a delay.
use super::*;
use crate::d1_roi::Source;

const SOURCE_CLASS: u32 = 0x8080_1B7B;

/// Source decals and the stock decal with their header (`+08` to `+28` equal, checked with
/// `techdump raw` when each port was added):
/// - the sword strike scorch (18 by 7.5, Young Wolf's Howl strike `80A88EE9`, Crown-Splitter
///   strike `81A6AC31`). Four other stock scorch copies (`80BC8A91`, `80C0E65C`, `80C4E448`,
///   `80FA3789`) share the scorch's header, textures and tint;
/// - the burn decal of Howling Flames' burn status (`80A7E350`);
/// - the solar scorches of Young Wolf's Howl's heavy strikes (sequences `80A89160`, `80A8915F`,
///   `80A7E575`): `80A89171` (10 by 5, 5 s) and `80A89170` (10 by 5) become sandbox `80C0D151`
///   and `80A6A555` (5 by 10) globals `80C23FF3`, the two decals of Shadowkeep's generic solar
///   detonation (sequence `80F2E9FF`), live while a Kell Echo burned (`techdump livetags`,
///   2026-11-28). Thirty other stock decals share the 10 by 5 header.
const PORTS: [(u32, u32); 5] = [
    (0x80A6_AB9B, 0x80C1_95A9),
    (0x80A7_E4EB, 0x80F3_C632),
    (0x80A8_9171, 0x80C0_D151),
    (0x80A8_9170, 0x80C0_D151),
    (0x80A6_A555, 0x80C2_3FF3),
];

pub struct Decal {
    offset: usize,
    locator: u8,
    port: u32,
}

impl Decal {
    pub fn read(source: &Source, owner: &Payload, at: usize) -> Result<Self> {
        ensure!(
            crate::d1_roi::platform::ps4()
                && owner.u32(at.checked_sub(4).context("Source decal marker")?)? == 0x8080052F
                && owner.u8(at + 0x1C)? == 20
                && owner.u16(at + 0x1E)? == 0,
            "Source decal class, kind or packed fields differ"
        );
        let resource = owner.u32(at + 0x20)?;
        ensure!(
            source.reference(resource)? == SOURCE_CLASS,
            "Source decal event does not name a decal"
        );
        let port = PORTS
            .iter()
            .find(|(from, _)| *from == resource)
            .map(|&(_, to)| to)
            .context("Source decal has no Shadowkeep port")?;
        let locator = owner.u8(at + 0x1D)?;
        let count = owner
            .array(
                owner.pointer(24)? + crate::d1_roi::platform::sequence(0x1B0),
                5,
                Some(0x80800429),
            )?
            .len();
        ensure!(
            usize::from(locator) < count,
            "Source decal locator is undeclared"
        );
        ensure!(
            source.read(resource)?.0.len() >= 0x28,
            "Source decal extent differs"
        );
        source.unchanged()?;
        Ok(Self {
            offset: at,
            locator,
            port,
        })
    }

    pub fn mapping(&self) -> (usize, NativeEvent) {
        (
            self.offset,
            NativeEvent {
                source_class: 0x8080052F,
                source_kind: 20,
                class: 0x808093C2,
            },
        )
    }

    pub fn locator(&self) -> u8 {
        self.locator
    }

    pub fn write(
        &self,
        target: &mut Payload,
        event: usize,
        locators: &BTreeMap<u8, u8>,
    ) -> Result<()> {
        target.bytes::<0x118>(event)?;
        let instance = usize::try_from(target.u64(event + 8)?)?;
        ensure!(
            target.u32(event.checked_sub(4).context("Native decal marker")?)? == 0x808093C2
                && target.u32(event + 0x30)? == 23
                && target.u32(event + 4)? == 0x808093C1
                && target.u32(
                    instance
                        .checked_sub(4)
                        .context("Native decal runtime marker")?
                )? == 0x808093C1
                && target.u64(instance + 8)? == event as u64,
            "Native decal event pair, kind or class differs"
        );
        let locator = *locators
            .get(&self.locator)
            .context("Native decal locator mapping is absent")?;
        let mut output = target.clone();
        put(
            &mut output.0,
            event + 0x40,
            &u32::from(locator).to_le_bytes(),
        )?;
        put(&mut output.0, event + 0x44, &self.port.to_le_bytes())?;
        // Stock decal events hold three constant-one programs. Empty ones place no decal.
        super::light::unit_programs(&mut output, event, &[0x48, 0x90, 0xD8])?;
        *target = output;
        Ok(())
    }
}
