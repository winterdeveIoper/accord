//! Screens and cameras of the call: watching others', and sharing this
//! account's.

use std::any::Any;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use tokio::sync::Notify;
use yapfast_core::{
    picture::{self, FrameBuffer},
    stream_worker::{Shareable, Source},
    voice::{self, CameraPhase, Resolution, SharePhase, StreamAudio, StreamQuality},
};

use crate::{
    app::{Action, App, Focus},
    menu::{Item, Page, Pick},
    pictures::Picture,
    text::clean,
};

/// Told when a frame of a video is there to take.
pub static FRAMES: Notify = Notify::const_new();

/// What's shown over everything, by the id of whose it is in the call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    Screen(String),
    Camera(String),
}

/// A camera's frame, in memory [`take`] can read.
struct Pixels {
    size: (u32, u32),
    rgba: Vec<u8>,
}

impl FrameBuffer for Pixels {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.rgba
    }
}

/// Has the call's engine tell [`FRAMES`] of each frame.
pub fn start() {
    picture::set_frame_buffers(|width, height| {
        Box::new(Pixels {
            size: (width, height),
            rgba: vec![0; width as usize * height as usize * 4],
        })
    });
    picture::set_frame_wake(|| FRAMES.notify_one());
}

/// Asks for frames that fit `bounds`, and takes the newest if there's one.
pub fn take(call: &voice::State, stage: &Stage, bounds: (u32, u32)) -> Option<Picture> {
    match stage {
        Stage::Screen(user) => {
            let watching = call.watching.iter().find(|watch| watch.user == *user)?;
            let frames = watching.frames.as_ref()?;
            frames.want(bounds.0, bounds.1);
            let shown =
                frames.take(|width, height, rgba| Picture::frame(rgba, (width, height), bounds));
            shown.flatten()
        }
        Stage::Camera(id) => {
            let feed = camera(call, id)?;
            feed.show_at(Some(bounds));
            feed.show_large(true);
            let shown = feed.take(|frame| {
                let frame = (frame as &dyn Any).downcast_ref::<Pixels>()?;
                Picture::frame(&frame.rgba, frame.size, bounds)
            });
            shown.flatten()
        }
    }
}

pub fn camera<'a>(call: &'a voice::State, id: &str) -> Option<&'a picture::Feed> {
    let mut people = call.participants.iter();
    people.find(|person| person.id == id)?.video.as_ref()
}

impl App {
    /// The screens and cameras to watch, with a name for each.
    pub fn stages(&self) -> Vec<(Stage, String)> {
        let mut stages = Vec::new();
        for person in &self.call.participants {
            let name = clean(&person.user);
            if person.streaming && !person.local {
                let stage = Stage::Screen(person.id.clone());
                stages.push((stage, format!("{name}'s screen")));
            }
            if person.video.is_some() {
                let whose = match person.local {
                    true => "Your camera".into(),
                    false => format!("{name}'s camera"),
                };
                stages.push((Stage::Camera(person.id.clone()), whose));
            }
        }
        stages
    }

    /// Watches the only one there is, or asks which.
    pub fn watch(&mut self) -> Option<Action> {
        let stages = self.stages();
        match stages.as_slice() {
            [] => {
                self.notice = Some(match self.call.active() {
                    true => "Nobody shares a screen or camera in this call.".into(),
                    false => "Join a call first.".into(),
                });
                None
            }
            [(stage, _)] => Some(Action::Watch(Some(stage.clone()))),
            _ => {
                self.show_menu(Page::Stages);
                None
            }
        }
    }

    pub fn stage_key(&self, key: KeyEvent) -> Option<Action> {
        let step = match key.code {
            KeyCode::Right | KeyCode::Down => 1,
            KeyCode::Left | KeyCode::Up => -1,
            KeyCode::Esc | KeyCode::Enter | KeyCode::Tab => return Some(Action::Watch(None)),
            _ => return None,
        };
        let stages = self.stages();
        let on = self.stage.as_ref();
        let at = stages.iter().position(|(stage, _)| Some(stage) == on)?;
        let next = (at as isize + step).rem_euclid(stages.len() as isize) as usize;
        (next != at).then(|| Action::Watch(Some(stages[next].0.clone())))
    }

    /// Shows `stage`, or what was under it with none.
    pub fn set_stage(&mut self, stage: Option<Stage>) {
        self.frame = None;
        if stage.is_some() {
            self.close_menus();
            self.focus = Focus::Stage;
        } else if self.focus == Focus::Stage {
            self.focus = self.resting();
        } else if self.under == Focus::Stage {
            self.under = self.resting();
        }
        self.stage = stage;
    }

    pub fn stage_items(&self) -> Vec<Item> {
        let stages = self.stages().into_iter();
        let mut items: Vec<_> = stages
            .map(|(stage, name)| Item::new(name, "", Pick::Do(Action::Watch(Some(stage)))))
            .collect();
        if items.is_empty() {
            items.push(Item::heading("Nobody shares a screen or camera now."));
        }
        items
    }

    /// What the commands offer in a call.
    pub fn sharing_items(&self) -> Vec<Item> {
        let act = |label: &str, note: &str, action| Item::new(label, note, Pick::Do(action));
        let mut items = Vec::new();
        if !self.stages().is_empty() {
            items.push(Item::new(
                "Watch a screen or camera…",
                "F7",
                Pick::Show(Page::Stages),
            ));
        }
        match self.call.sharing {
            Some(_) => items.extend([
                act("Stop sharing your screen", "F8", Action::StopShare),
                act("Share something else…", "", Action::Share),
                Item::new("Stream quality and sound…", "", Pick::Show(Page::Quality)),
            ]),
            None => items.extend([
                act("Share your screen…", "F8", Action::Share),
                Item::new("Stream quality and sound…", "", Pick::Show(Page::Quality)),
            ]),
        }
        let camera = match self.call.camera_phase {
            CameraPhase::Off => "Turn your camera on",
            _ => "Turn your camera off",
        };
        items.push(act(camera, "F9", Action::Camera));
        items.push(act("Which camera…", "", Action::Cameras));
        items
    }

    pub fn quality_items(&self) -> Vec<Item> {
        const SIZES: [(Resolution, &str); 5] = [
            (Resolution::P480, "480p"),
            (Resolution::P720, "720p"),
            (Resolution::P1080, "1080p"),
            (Resolution::P1440, "1440p"),
            (Resolution::Source, "As large as it is"),
        ];
        let quality = self.quality();
        let row = |label: String, on: bool, action| {
            let mark = if on { "●" } else { "○" };
            Item::new(format!("{mark} {label}"), "", Pick::Do(action))
        };
        let mut items = vec![Item::heading("Size")];
        items.extend(SIZES.map(|(size, name)| {
            let on = quality.resolution == size;
            row(name.into(), on, Action::ShareSize(size))
        }));
        items.push(Item::heading("Frames a second"));
        items.extend(StreamQuality::FRAME_RATES.map(|rate| {
            row(
                rate.to_string(),
                quality.fps == rate,
                Action::ShareRate(rate),
            )
        }));
        items.push(Item::heading("Sound"));
        let sound = self.call.stream_audio != StreamAudio::Off;
        items.push(row(
            "Share this computer's sound".into(),
            sound,
            Action::ShareSound(true),
        ));
        items.push(row("No sound".into(), !sound, Action::ShareSound(false)));
        items
    }

    /// How the next screen is shared, or the one shared now.
    pub fn quality(&self) -> StreamQuality {
        self.chosen_quality.unwrap_or(self.call.quality)
    }

    /// What this account shows the call, for the call's line.
    pub fn shown_to_call(&self) -> String {
        let mut shown = String::new();
        if let Some(sharing) = &self.call.sharing {
            let title = sharing.source_title.as_deref().unwrap_or("your screen");
            let viewers = sharing.viewers.len();
            shown = match sharing.phase {
                SharePhase::Live => format!("  ▣ sharing {} to {viewers}", clean(title)),
                _ => "  ▣ starting to share…".into(),
            };
        }
        if self.call.camera_phase != CameraPhase::Off {
            shown.push_str("  ◉ camera on");
        }
        shown
    }
}

/// What can be shared, to pick from.
pub fn share_items(sources: Vec<Shareable>) -> Vec<Item> {
    let mut items = vec![Item::heading("Everyone in the call can watch it.")];
    items.extend(sources.into_iter().map(|source| {
        let kind = match source.source {
            Source::Window(_) => source.program.as_deref().unwrap_or("window"),
            Source::Camera(_) => "camera",
            _ => "screen",
        };
        let kind = kind.to_owned();
        let pick = Pick::Do(Action::ShareThis(source.source));
        Item::new(source.title, kind, pick)
    }));
    items
}
