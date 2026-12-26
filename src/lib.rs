//! Everything but the windows, so that it can be tested without a screen. The program itself is main.rs and window/.
pub mod chat;
pub mod figure;
pub mod modules;
pub mod music;
pub mod notices;
pub mod panel;
pub mod sound;
pub mod system;
pub mod wake;

pub type Error = Box<dyn std::error::Error>;
