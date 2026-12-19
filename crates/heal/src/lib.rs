//! SwarmHUD S7: the end-to-end tps_bar incident on the three-node swarm.
//!
//! Owner (node 3) boots the factory slot image with the staged bug (x/2500*100), self-tests it (2,475 of 2,501
//! inputs fail), and sends a signed SOS to the Doctor (node 1). The Doctor answers with a signed patch (the canonical
//! x*100/2500 fixture; no live codegen in S7). The Owner installs it with the real S6 RepairSlot (bank swap after
//! 2,501 + 2,501 vectors) and notifies the Witness (node 2), which re-verifies independently in its own sandbox,
//! answers AGREE or DISAGREE (DISAGREE makes the Owner roll back) and serves GET /swarm/status on 127.0.0.1.
//! Every text is an SWM1-Q signed message over the S4/S5 multi-link transport. The HUD is not involved.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod agents;
pub mod cluster;
pub mod endpoint;
pub mod s9net;
pub mod status_http;
pub mod wire;

pub use agents::{Agent, Doctor, DoctorMode, Out, Owner, OwnerFaults, OwnerState, Witness, DOCTOR, OWNER, WITNESS};
pub use endpoint::Endpoint;
