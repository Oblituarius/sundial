//! Attacker responses: what a hit gives back to the attacker. Rise of Iron's damage impulse
//! definition names the list `impulse_attacker_responses` (PS4 schema `80AACBA2`, `+100`), and a
//! query holds one at `+220`. Native profiles hold it at root `+B8` and native queries at `+1D8`.
//!
//! The list (source `80802769`, native `80804B0D`) holds relative pointers to objects, which keep
//! their layout in both builds:
//!
//! | Role | Source | Native | Fields |
//! | --- | --- | --- | --- |
//! | Entity graph | `80802830` | `80804B09` | 20 bytes: zero word pair, graph `+08`, zero `+0C..+14` |
//! | Program | `8080268E` | `80804B08` | 72 bytes: zero word pair, raw one-input program `+08`, `1` at `+38`, zero `+40` |
//!
//! Every Rise of Iron sword strike query (`80A7E574`, `80A7E576`, `80A88EE9`) and Supermassive
//! Vortex's profile `80A7E60C` hold graph `80A6A44E` and a program. Shadowkeep's Vortex and
//! Adaptive strikes (`81A6AC0D`, `81A6B5EF`) and the Adaptive profile `81A6B5F0` hold graph
//! `80BC8718` and the same programs on the same geometry. Only PS4 data has been measured.
use super::*;
use crate::{d1_roi::Source, presentation::append};

use super::program::Program;

enum Response {
    Graph(u32),
    Program(Program),
}

pub(crate) struct Attacker(Vec<Response>);

impl Attacker {
    /// The list whose array descriptor is at `field`.
    pub(crate) fn read(source: &Source, owner: &Payload, field: usize) -> Result<Self> {
        if owner.u64(field)? == 0 {
            ensure!(
                owner.u64(field + 8)? == 0,
                "Source attacker response list is malformed"
            );
            return Ok(Self(Vec::new()));
        }
        ensure!(
            crate::d1_roi::platform::ps4(),
            "Source attacker responses are measured on PS4 data only"
        );
        owner
            .array(field, 8, Some(0x80802769))?
            .into_iter()
            .map(|row| {
                let object = owner.pointer(row)?;
                match owner.u32(object - 4)? {
                    0x80802830 => {
                        let graph = owner.u32(object + 8)?;
                        ensure!(
                            owner.u64(object)? == 0
                                && owner.u32(object + 12)? == 0
                                && owner.u32(object + 16)? == 0
                                && source.reference(graph)? == 0x80800734,
                            "Source attacker response does not name an entity graph"
                        );
                        Ok(Response::Graph(graph))
                    }
                    0x8080268E => {
                        ensure!(
                            owner.u64(object)? == 0
                                && owner.u64(object + 0x38)? == 1
                                && owner.u64(object + 0x40)? == 0,
                            "Source attacker program response fields differ"
                        );
                        Ok(Response::Program(
                            Program::read(owner, object + 8, false, 1)?
                                .context("Source attacker program response is empty")?,
                        ))
                    }
                    class => anyhow::bail!("Source attacker response class {class:08X} differs"),
                }
            })
            .collect::<Result<Vec<_>>>()
            .map(Self)
    }

    pub(crate) fn graphs(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().filter_map(|response| match response {
            Response::Graph(graph) => Some(*graph),
            Response::Program(_) => None,
        })
    }

    /// Write the list at `field` of a native payload. Each graph's word is left `FFFFFFFF` and
    /// returned with its offset and source graph, for the caller to bind.
    pub(crate) fn write(&self, output: &mut Payload, field: usize) -> Result<Vec<(usize, u32)>> {
        let mut graphs = Vec::new();
        if self.0.is_empty() {
            return Ok(graphs);
        }
        append(
            &mut output.0,
            field,
            0x80804B0D,
            &vec![0; self.0.len() * 8],
            8,
        )?;
        let rows = output.array(field, 8, Some(0x80804B0D))?;
        for (row, response) in rows.into_iter().zip(&self.0) {
            match response {
                Response::Graph(graph) => {
                    let node = native::object(output, 0x80804B09, 0x14)?;
                    native::relative(output, row, node)?;
                    put(&mut output.0, node + 8, &u32::MAX.to_le_bytes())?;
                    graphs.push((node + 8, *graph));
                }
                Response::Program(program) => {
                    let node = native::object(output, 0x80804B08, 0x48)?;
                    native::relative(output, row, node)?;
                    put(&mut output.0, node + 0x38, &1u64.to_le_bytes())?;
                    Program::write(Some(program), output, node + 8, false)?;
                }
            }
        }
        Ok(graphs)
    }
}
