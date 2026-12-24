//! Buddies: an egg that typing keeps warm, what hatches from it, and where it
//! sits under the channels. Only how many keys were pressed is counted, all of
//! it stays in `buddy.json`, and Discord hears nothing of it.

use std::{
    hash::{BuildHasher, RandomState},
    path::Path,
};

use anyhow::Result;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use serde::{Deserialize, Serialize};

use crate::{
    app::{Action, App},
    menu::{Ask, Item, Page, Pick},
    text::{clean, cut, wrap},
};

const FILE: &str = "buddy.json";
/// How many keys hatch an egg, and after how many what's counted is kept.
const WARM: u32 = 150;
const KEEP_EVERY: u32 = 25;
const SHINES: u32 = 0xf1_c4_0f;
/// One in so many is shiny.
const SHINY: usize = 40;
const LONGEST_NAME: usize = 16;
/// The rows a buddy takes under the channels.
pub const TALL: u16 = 5;
/// How wide they're drawn.
const WIDE: usize = 10;

struct Species {
    name: &'static str,
    /// Of all the weights, how likely it hatches.
    weight: usize,
    /// `E` is an eye.
    art: [&'static str; 3],
    says: &'static str,
}

const SPECIES: [Species; 12] = [
    species("cat", 12, [r" /\_/\", r"( E.E )", r" > ^ <"], "mrrp?"),
    species("dog", 12, [r" /^-^\", r"/ E E \", r"V\ Y /V"], "woof!"),
    species("duck", 12, [r"  __", r"<(E )___", r" ( ._> /"], "quack."),
    species("frog", 12, [r"  E..E", r" (----)", r"( >__< )"], "ribbit"),
    species("fox", 6, [r" /\ /\", r"( E E )~", r" \ v /"], "yip yip"),
    species("owl", 6, [r" ,___,", r" (E,E)", r" /)_)"], "hoo's typing?"),
    species("penguin", 6, [r"  .-.", r" (EvE)", r"/(_)_)\"], "noot"),
    species("octopus", 6, [r"  .-.", r" (E E)", r" /|||\~"], "blub blub"),
    species("ghost", 3, [r"  .-.", r" (E E)", r" |~~~|"], "boo. sorry."),
    species("robot", 3, [r" [_|_]", r" [E E]", r" /|_|\"], "beep boop"),
    species(
        "dragon",
        1,
        [r" <\_/>", r"( E E )>", r" /vvv\~"],
        "tiny rawr",
    ),
    species(
        "crab",
        1,
        [r" _~^^^~_", r"\) E E (/", r"  '_-_'"],
        "it's memory safe!",
    ),
];

const fn species(
    name: &'static str,
    weight: usize,
    art: [&'static str; 3],
    says: &'static str,
) -> Species {
    Species {
        name,
        weight,
        art,
        says,
    }
}

/// The egg, as it gets warmer.
const EGG: [[&str; 3]; 3] = [
    [r"  .-.", r" /   \", r" \___/"],
    [r"  .-.", r" / , \", r" \_'_/"],
    [r"  .-.", r" /_zZ_\", r" \_Z_/"],
];
const NAMES: [&str; 16] = [
    "Mochi", "Pip", "Beans", "Noodle", "Waffle", "Pixel", "Biscuit", "Gizmo", "Pickle", "Turnip",
    "Bug", "Toast", "Comet", "Olive", "Nugget", "Socks",
];
const CHEERS: [&str; 6] = [
    "good one!",
    "you tell them!",
    "*nods*",
    "typing machine!",
    "ooh, send another",
    "*happy wiggle*",
];
const PETTED: [&str; 5] = ["♥", "♥ ♥", "again!", "*leans in*", "best human ♥"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Buddy {
    species: String,
    pub name: String,
    shiny: bool,
    pets: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Den {
    /// The keys pressed since there's an egg, while there is one.
    egg: Option<u32>,
    buddies: Vec<Buddy>,
    /// The one that's out.
    with: usize,
    hidden: bool,
    /// What it said last, and whether it was petted since the last key.
    #[serde(skip)]
    says: String,
    #[serde(skip)]
    petted: bool,
    #[serde(skip)]
    keys: usize,
    /// It isn't what's in the file any more.
    #[serde(skip)]
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Do {
    Pet,
    Name(String),
    /// Lets another one out.
    Pick(usize),
    Egg,
    Hide,
}

/// A number below `most`, by chance: the standard library's hashers start
/// from random keys, which is enough for a game.
fn chance(most: usize) -> usize {
    RandomState::new().hash_one(0) as usize % most
}

fn one_of(of: &[&'static str]) -> String {
    of[chance(of.len())].into()
}

impl Buddy {
    fn hatch() -> Self {
        let mut roll = chance(SPECIES.iter().map(|species| species.weight).sum());
        let species = SPECIES.iter().find(|species| {
            let hit = roll < species.weight;
            roll = roll.saturating_sub(species.weight);
            hit
        });
        Self {
            species: species.unwrap_or(&SPECIES[0]).name.into(),
            name: one_of(&NAMES),
            shiny: chance(SHINY) == 0,
            pets: 0,
        }
    }

    /// A file may name one this version doesn't know.
    fn species(&self) -> &'static Species {
        let mut known = SPECIES.iter();
        let found = known.find(|species| species.name == self.species);
        found.unwrap_or(&SPECIES[0])
    }

    /// Such as `a rare shiny fox`.
    fn kind(&self) -> String {
        let rarity = match self.species().weight {
            1 => "a legendary",
            3 => "a rare",
            6 => "an uncommon",
            _ => "a common",
        };
        let shiny = if self.shiny { " shiny" } else { "" };
        format!("{rarity}{shiny} {}", self.species().name)
    }

    fn colour(&self) -> Color {
        match (self.shiny, self.species().weight) {
            (true, _) => Color::Yellow,
            (_, 1) => Color::Red,
            (_, 3) => Color::Magenta,
            (_, 6) => Color::Cyan,
            _ => Color::Reset,
        }
    }
}

impl Den {
    pub fn read(root: &Path) -> Self {
        let kept = std::fs::read(root.join(FILE)).ok();
        kept.and_then(|kept| serde_json::from_slice(&kept).ok())
            .unwrap_or_default()
    }

    /// shortcut: of two terminals open at once, the one that writes last wins;
    /// merge what they hatched if anyone raises buddies in both.
    pub fn write(&self, root: &Path) -> Result<()> {
        Ok(std::fs::write(root.join(FILE), serde_json::to_vec(self)?)?)
    }

    fn out(&self) -> Option<&Buddy> {
        self.buddies.get(self.with)
    }

    /// Whether there's something to draw under the channels.
    pub fn shows(&self) -> bool {
        !self.hidden && (self.egg.is_some() || self.out().is_some())
    }

    /// Lays the first egg, for whoever asks for a buddy.
    pub fn open(&mut self) {
        if self.egg.is_none() && self.buddies.is_empty() {
            self.act(Do::Egg);
        }
    }

    /// Takes a pressed key's warmth in; says what hatched.
    pub fn key(&mut self) -> Option<String> {
        self.keys = self.keys.wrapping_add(1);
        self.petted = false;
        let warmth = self.egg.as_mut()?;
        *warmth += 1;
        self.changed |= warmth.is_multiple_of(KEEP_EVERY);
        if *warmth < WARM {
            return None;
        }
        self.egg = None;
        let buddy = Buddy::hatch();
        let news = format!(
            "Your egg hatched! {} is {}. /buddy has more.",
            buddy.name,
            buddy.kind()
        );
        self.says = buddy.species().says.into();
        self.with = self.buddies.len();
        self.buddies.push(buddy);
        self.changed = true;
        Some(news)
    }

    /// Something happened that a buddy may have a word on.
    pub fn cheer(&mut self) {
        if chance(3) == 0 {
            self.says = match chance(3) {
                0 => self.out().map_or("", |buddy| buddy.species().says).into(),
                _ => one_of(&CHEERS),
            };
        }
    }

    pub fn say(&mut self, words: &str) {
        self.says = words.into();
    }

    pub fn act(&mut self, what: Do) {
        self.changed = true;
        match what {
            Do::Pet => {
                self.petted = true;
                self.says = one_of(&PETTED);
                if let Some(buddy) = self.buddies.get_mut(self.with) {
                    buddy.pets += 1;
                }
            }
            Do::Name(name) => {
                let name: String = clean(name.trim()).chars().take(LONGEST_NAME).collect();
                if let Some(buddy) = self.buddies.get_mut(self.with)
                    && !name.is_empty()
                {
                    buddy.name = name;
                    self.says = "that's me!".into();
                }
            }
            Do::Pick(at) => {
                self.with = at;
                self.says = "hi!".into();
            }
            Do::Egg => self.egg = self.egg.or(Some(0)),
            Do::Hide => self.hidden ^= true,
        }
    }

    pub fn draw(&self, frame: &mut Frame<'_>, area: Rect) {
        let (art, title, words, style) = match (self.egg, self.out()) {
            // An egg waits its turn beside a buddy, in its words.
            (Some(warmth), None) => {
                let stage = warmth as usize * EGG.len() / WARM as usize;
                let art = EGG[stage.min(EGG.len() - 1)].map(str::to_owned);
                let words = ["keep typing to warm it", "it moved!", "it's cracking!"];
                let words = words[stage.min(words.len() - 1)];
                (art, "An egg".into(), words, Style::new())
            }
            (_, Some(buddy)) => {
                // It blinks as you type, so nothing has to wake for it.
                let eye = match () {
                    () if self.petted => "^",
                    () if self.keys % 12 == 11 => "-",
                    () => "o",
                };
                let art = buddy.species().art.map(|row| row.replace('E', eye));
                let style = Style::new().fg(buddy.colour());
                (art, buddy.name.clone(), &*self.says, style)
            }
            (None, None) => return,
        };
        let left = usize::from(area.width).saturating_sub(WIDE + 3);
        let mut words = wrap(words, left.max(1), true).into_iter();
        let rows = art.into_iter().map(|row| {
            let words = words.next().unwrap_or_default();
            let row = Span::styled(format!("{row:<WIDE$} "), style);
            Line::from(vec![row, cut(&words, left).into()])
        });
        let title = format!(
            " {} ",
            cut(&title, usize::from(area.width.saturating_sub(4)))
        );
        let block = Block::bordered()
            .border_style(Style::new().dim())
            .title(title);
        frame.render_widget(Paragraph::new(rows.collect::<Vec<_>>()).block(block), area);
    }
}

impl App {
    pub fn buddy_items(&self) -> Vec<Item> {
        let den = &self.den;
        let stay = |label: String, note: &str, what| {
            Item::new(label, note, Pick::Stay(Action::Buddy(what)))
        };
        let mut items = Vec::new();
        if let Some(warmth) = den.egg {
            let warm = warmth * 100 / WARM;
            // First, so that Enter doesn't hide a new egg.
            let egg = format!("An egg, {warm}% warm");
            let back = Pick::Do(Action::Nothing);
            items.push(Item::new(egg, "go on typing, and it hatches", back));
        }
        if let Some(buddy) = den.out() {
            let who = format!("{} is {}", buddy.name, buddy.kind());
            items.push(Item::heading(who));
            let pets = match buddy.pets {
                0 => String::new(),
                1 => "petted once".into(),
                times => format!("petted {times} times"),
            };
            items.push(stay(format!("Pet {}", buddy.name), &pets, Do::Pet));
            let page = Page::Ask(Ask::BuddyName);
            items.push(Item::new("Give it a name…", "", Pick::Show(page)));
        }
        if den.egg.is_none() {
            items.push(stay("Get another egg".into(), "", Do::Egg));
        }
        let mark = if den.hidden { "○" } else { "●" };
        let label = format!("{mark} Show under the channels");
        items.push(stay(label, "", Do::Hide));
        if den.buddies.len() > 1 {
            items.push(Item::heading("Your buddies"));
            let buddies = den.buddies.iter().enumerate();
            items.extend(buddies.map(|(at, buddy)| {
                let mark = if at == den.with { "●" } else { "○" };
                let label = format!("{mark} {}", buddy.name);
                stay(label, &buddy.kind(), Do::Pick(at)).coloured(if buddy.shiny {
                    SHINES
                } else {
                    0
                })
            }));
        }
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_egg_hatches_from_typing_and_everyone_can_be_drawn() {
        let mut den = Den::default();
        assert!(!den.shows());
        assert_eq!(den.key(), None);
        den.open();
        let news: Vec<_> = (0..WARM).filter_map(|_| den.key()).collect();
        assert_eq!(news.len(), 1);
        assert_eq!((den.egg, den.buddies.len()), (None, 1));
        // Asking again lays no second egg by itself; one asked for hatches too.
        den.open();
        assert_eq!(den.egg, None);
        den.act(Do::Egg);
        assert_eq!((0..WARM).filter_map(|_| den.key()).count(), 1);
        assert_eq!((den.buddies.len(), den.with), (2, 1));
        den.act(Do::Name("  \x1b[31mSir Reginald the Very Long ".into()));
        assert_eq!(den.out().unwrap().name.chars().count(), LONGEST_NAME);
        assert!(!den.out().unwrap().name.contains('\x1b'));
        den.act(Do::Pet);
        let kept = serde_json::to_vec(&den).unwrap();
        let back: Den = serde_json::from_slice(&kept).unwrap();
        assert_eq!((&back.buddies, back.with), (&den.buddies, 1));
        for species in &SPECIES {
            assert!(species.art.iter().all(|row| row.len() <= WIDE));
            assert!(species.art.concat().contains('E'), "{}", species.name);
        }
    }
}
