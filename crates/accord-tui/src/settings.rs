//! The terminal's own settings, kept in `terminal.json` beside the login's
//! files, and the page they're changed on.

use std::path::Path;

use anyhow::Result;
use ratatui::style::Color;
use serde::{Deserialize, Serialize};
use yapfast_core::{
    noise::{self, Suppressor},
    volume,
};

use crate::{
    app::{Action, App},
    menu::{Ask, Item, Page, Pick},
};

const FILE: &str = "terminal.json";
const COLOURS: [(&str, Color); 7] = [
    ("cyan", Color::Cyan),
    ("blue", Color::Blue),
    ("green", Color::Green),
    ("yellow", Color::Yellow),
    ("magenta", Color::Magenta),
    ("red", Color::Red),
    ("white", Color::White),
];
/// In percent.
const VOLUMES: [u16; 8] = [25, 50, 75, 100, 125, 150, 175, 200];
const NOISE: [(Suppressor, &str, &str); 3] = [
    (Suppressor::DeepFilterNet, "Strong", "takes the most out"),
    (Suppressor::RNNoise, "Light", "easier on the processor"),
    (Suppressor::Off, "Off", "sends everything"),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub pictures: bool,
    /// Clicks and scrolls, which takes selecting text from the terminal.
    pub mouse: bool,
    /// Rings the terminal's bell for calls and mentions.
    pub bell: bool,
    pub twelve_hour: bool,
    /// One of [`COLOURS`], by name.
    pub colour: String,
    pub microphone: u16,
    pub speakers: u16,
    pub noise: Suppressor,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pictures: true,
            mouse: true,
            bell: true,
            twelve_hour: false,
            colour: COLOURS[0].0.into(),
            microphone: 100,
            speakers: 100,
            noise: Suppressor::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Set {
    Pictures,
    Mouse,
    Bell,
    Clock,
    Colour(&'static str),
    Microphone(u16),
    Speakers(u16),
    Noise(Suppressor),
}

impl Settings {
    /// Those kept in `root`, or the usual ones where there are none to read.
    pub fn read(root: &Path) -> Self {
        let kept = std::fs::read(root.join(FILE)).ok();
        kept.and_then(|kept| serde_json::from_slice(&kept).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, root: &Path) -> Result<()> {
        Ok(std::fs::write(
            root.join(FILE),
            serde_json::to_vec_pretty(self)?,
        )?)
    }

    pub fn colour(&self) -> Color {
        let mut colours = COLOURS.iter();
        let chosen = colours.find(|(name, _)| *name == self.colour);
        chosen.unwrap_or(&COLOURS[0]).1
    }

    /// How a message's time is written.
    pub fn clock(&self) -> &'static str {
        match self.twelve_hour {
            true => "%-I:%M %p",
            false => "%H:%M",
        }
    }

    pub fn change(&mut self, set: Set) {
        match set {
            Set::Pictures => self.pictures ^= true,
            Set::Mouse => self.mouse ^= true,
            Set::Bell => self.bell ^= true,
            Set::Clock => self.twelve_hour ^= true,
            Set::Colour(name) => self.colour = name.into(),
            Set::Microphone(percent) => self.microphone = percent,
            Set::Speakers(percent) => self.speakers = percent,
            Set::Noise(suppressor) => self.noise = suppressor,
        }
    }
}

fn choice(label: &str, note: &str, on: bool, set: Set) -> Item {
    let mark = if on { "●" } else { "○" };
    Item::new(
        format!("{mark} {label}"),
        note,
        Pick::Stay(Action::Set(set)),
    )
}

impl App {
    /// Puts the settings into effect, also in a call going on.
    pub fn apply_settings(&mut self) {
        let settings = &self.settings;
        self.pictures.hidden = !settings.pictures;
        volume::set_microphone(volume::from_slider(settings.microphone.into()));
        volume::set_speakers(volume::from_slider(settings.speakers.into()));
        noise::set(settings.noise);
    }

    pub fn settings_items(&self) -> Vec<Item> {
        let settings = &self.settings;
        let show = |label: &str, note: &str, page| Item::new(label, note, Pick::Show(page));
        let act = |label: &str, action| Item::new(label, "", Pick::Do(action));
        let noise = NOISE.iter().find(|(kind, ..)| *kind == settings.noise);
        let message = self.snapshot.custom_status.as_ref();
        let message = message.map_or("", |status| &status.text);
        vec![
            Item::heading("This terminal"),
            choice("Show pictures", "", settings.pictures, Set::Pictures),
            choice(
                "Use the mouse",
                "Shift and drag selects text",
                settings.mouse,
                Set::Mouse,
            ),
            choice(
                "Ring for calls and mentions",
                "the terminal's bell",
                settings.bell,
                Set::Bell,
            ),
            choice("12-hour clock", "", settings.twelve_hour, Set::Clock),
            show("Colour…", &settings.colour, Page::Colours),
            Item::heading("Calls"),
            act("Microphone…", Action::Devices(false)),
            act("Speakers…", Action::Devices(true)),
            act("Camera…", Action::Cameras),
            show(
                "Microphone volume…",
                &format!("{}%", settings.microphone),
                Page::Volume(false),
            ),
            show(
                "Speaker volume…",
                &format!("{}%", settings.speakers),
                Page::Volume(true),
            ),
            show(
                "Noise removal…",
                noise.map_or("", |(_, name, _)| name),
                Page::Noise,
            ),
            show("Stream quality and sound…", "", Page::Quality),
            Item::heading("Your account"),
            show("Show me as…", &self.snapshot.presence, Page::Status),
            show("Status message…", message, Page::Ask(Ask::StatusText)),
            show("Switch accounts…", "", Page::Accounts),
            act("Plugins…", Action::Plugins),
        ]
    }

    pub fn colour_choices(&self) -> Vec<Item> {
        let chosen = self.settings.colour();
        let items =
            COLOURS.map(|(name, colour)| choice(name, "", colour == chosen, Set::Colour(name)));
        items.into()
    }

    pub fn volume_choices(&self, speakers: bool) -> Vec<Item> {
        let (now, set): (_, fn(u16) -> Set) = match speakers {
            true => (self.settings.speakers, Set::Speakers),
            false => (self.settings.microphone, Set::Microphone),
        };
        let items =
            VOLUMES.map(|percent| choice(&format!("{percent}%"), "", percent == now, set(percent)));
        items.into()
    }

    pub fn noise_choices(&self) -> Vec<Item> {
        let items = NOISE.map(|(kind, name, note)| {
            choice(name, note, kind == self.settings.noise, Set::Noise(kind))
        });
        items.into()
    }
}
