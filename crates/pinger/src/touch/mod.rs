//! Touch controls (Q332): a thumb stick and buttons on the glass, for tablets
//! and phones.
//!
//! * [`layout`]: where they sit (pure, tested), and where that leaves the
//!   console.
//! * [`draw`]: the nodes that show them.
//! * `input::touch` turns fingers into the same commands as the keys: the
//!   rules, recordings and agents never know.
//!
//! [`TouchControls`] says whether they are on: from the start with `--touch`
//! (the web page asks for it on a device whose pointer is a finger), and
//! after that whichever was used last, the glass or the keyboard, decides. It
//! is presentation only and never hashed.

pub mod draw;
pub mod layout;

use bevy::prelude::*;

pub use layout::{Button, Form, TouchLayout, steer};

/// The touch controls' state: what is on show and what is held.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct TouchControls {
    /// They are shown and used.
    pub on: bool,
    /// A phone's second page of buttons is up.
    pub more: bool,
    /// The finger on the stick, and where it wants to go on the scope
    /// ([`TouchLayout::stick_value`]); [`steer`] makes levers of it.
    pub stick: Option<(u64, Vec2)>,
    /// The fingers on buttons.
    pub held: Vec<(u64, Button)>,
}

impl TouchControls {
    /// On from the start (`--touch`).
    pub fn shown() -> Self {
        Self {
            on: true,
            ..default()
        }
    }

    /// Let go of everything.
    pub fn release(&mut self) {
        if self.stick.is_some() || !self.held.is_empty() {
            self.stick = None;
            self.held.clear();
        }
    }
}
