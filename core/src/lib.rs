//! caffai core: sessions, Focus Run, profiles and the control socket.
//! The `caffai` binary is the CLI and the background engine (`caffai serve`); the Swift app is only a client.
pub mod duration;
pub mod engine;
pub mod focus;
pub mod lid;
pub mod profiles;
pub mod proto;
pub mod safety;
pub mod server;
pub mod sys;
pub mod usage;
pub mod util;
