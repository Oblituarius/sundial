//! Source camera shake events become native feedback events that play Bungie's own feedback.
//!
//! Rise of Iron shakes the camera with its own event, `80801B64` (kind 36), naming a shake
//! (`80801B5A`: falloff radii, durations and an amplitude program). Shadowkeep has no such event:
//! a sword strike shakes the camera through its kind-12 feedback event, whose feedback resource
//! lists the shake member (`80803E99`) beside the rumble members, as Crown-Splitter's strike
//! `81A6AC31` plays `80C23A3F`. Each source shake with a counterpart in [`PORTS`] becomes that
//! feedback event, written as the stock strike's is: ten constant scale programs (the sixth
//! 0.8), no fallback, kept when stopped, and the stock constant one at `+330`. The stock feedback
//! is in the globals package, so the event names it directly. A source shake without one keeps
//! its timing as a delay.
use super::{program::Program, *};
use crate::d1_roi::Source;

const SOURCE_CLASS: u32 = 0x8080_1B5A;

/// Source shakes and the stock feedback that plays the same moment natively: Young Wolf's Howl's
/// strike shake (`80A88EE9`) and Crown-Splitter's strike feedback.
const PORTS: [(u32, u32); 1] = [(0x80AA_9F6F, 0x80C2_3A3F)];

/// The stock strike feedback event's ten scale constants.
const SCALES: [f32; 10] = [1.0, 1.0, 1.0, 1.0, 1.0, 0.8, 1.0, 1.0, 1.0, 1.0];

pub struct Shake {
    offset: usize,
    feedback: u32,
}

impl Shake {
    pub fn read(source: &Source, owner: &Payload, at: usize) -> Result<Self> {
        ensure!(
            owner.u32(at.checked_sub(4).context("Source shake marker")?)? == 0x80801B64
                && crate::d1_roi::platform::event_kind(owner, at)? == 36,
            "Source shake class or kind differs"
        );
        let resource = owner.u32(at + 0x20)?;
        ensure!(
            source.reference(resource)? == SOURCE_CLASS,
            "Source shake event does not name a shake"
        );
        let feedback = PORTS
            .iter()
            .find(|(from, _)| *from == resource)
            .map(|&(_, to)| to)
            .context("Source shake has no Shadowkeep counterpart")?;
        source.unchanged()?;
        Ok(Self {
            offset: at,
            feedback,
        })
    }

    pub fn mapping(&self) -> (usize, NativeEvent) {
        (
            self.offset,
            NativeEvent {
                source_class: 0x80801B64,
                source_kind: 36,
                class: 0x80803D8D,
            },
        )
    }

    pub fn write(&self, target: &mut Payload, event: usize) -> Result<()> {
        target.bytes::<0x370>(event)?;
        let instance = usize::try_from(target.u64(event + 8)?)?;
        ensure!(
            target.u32(event.checked_sub(4).context("Native feedback marker")?)? == 0x80803D8D
                && target.u32(event + 0x30)? == 12
                && target.u32(event + 4)? == 0x80803D8C
                && target.u32(
                    instance
                        .checked_sub(4)
                        .context("Native feedback runtime marker")?
                )? == 0x80803D8C
                && target.u64(instance + 8)? == event as u64,
            "Native feedback event pair, kind or class differs"
        );
        let mut output = target.clone();
        put(&mut output.0, event + 0x38, &[0; 0x338])?;
        put(&mut output.0, event + 0x38, &0xFFu32.to_le_bytes())?;
        put(&mut output.0, event + 0x48, &self.feedback.to_le_bytes())?;
        for (i, scale) in SCALES.into_iter().enumerate() {
            Program::write(
                Some(&Program::constant(scale, 2)),
                &mut output,
                event + 0xA8 + i * 0x40,
                true,
            )?;
        }
        put(&mut output.0, event + 0x328, &u32::MAX.to_le_bytes())?;
        output.0[event + 0x32D] = 1;
        Program::write(
            Some(&Program::constant(1.0, 1)),
            &mut output,
            event + 0x330,
            true,
        )?;
        *target = output;
        Ok(())
    }
}
