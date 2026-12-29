use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use audio_engine::{AudioCommand, AudioError, AudioEvent};
use iced::Task;
use player_core::{Folder, PlaybackSnapshot, PlaybackState, TrackMetadata};

use crate::{Message, Player, library::Listing, playback::Audio};

mod desktop;
mod eq;
mod library;
mod lists;
mod playback;
mod queue_and_playlists;

pub(super) struct Output {
    pub(super) capacity: AtomicUsize,
    pub(super) commands: Mutex<Vec<AudioCommand>>,
    pub(super) events: Mutex<VecDeque<AudioEvent>>,
    pub(super) snapshot: Mutex<PlaybackSnapshot>,
    pub(super) eq_updates: Mutex<Vec<player_core::EqSettings>>,
}

impl Output {
    pub(super) fn take(&self) -> Vec<AudioCommand> {
        std::mem::take(&mut *self.commands.lock().unwrap())
    }

    pub(super) fn playing(&self, path: &str, seconds: u64) {
        let snapshot = PlaybackSnapshot {
            state: PlaybackState::Playing,
            track: Some(path.into()),
            duration: Some(Duration::from_secs(60)),
            position: Duration::from_secs(seconds),
            volume: 1.0,
        };
        *self.snapshot.lock().unwrap() = snapshot.clone();
        self.event(AudioEvent::Snapshot(snapshot));
    }

    pub(super) fn event(&self, event: AudioEvent) {
        self.events.lock().unwrap().push_back(event);
    }
}

impl Audio for Output {
    fn send(&self, command: AudioCommand) -> Result<(), AudioError> {
        let mut commands = self.commands.lock().unwrap();
        if commands.len() >= self.capacity.load(Ordering::Relaxed) {
            return Err(AudioError::QueueFull);
        }
        commands.push(command);
        Ok(())
    }

    fn play_at(&self, path: PathBuf, position: Duration, paused: bool) -> Result<(), AudioError> {
        self.send(AudioCommand::Play(path))?;
        let mut commands = self.commands.lock().unwrap();
        if !position.is_zero() {
            commands.push(AudioCommand::Seek(position));
        }
        if paused {
            commands.push(AudioCommand::Pause);
        }
        Ok(())
    }

    fn snapshot(&self) -> PlaybackSnapshot {
        self.snapshot.lock().unwrap().clone()
    }

    fn try_event(&self) -> Result<Option<AudioEvent>, AudioError> {
        Ok(self.events.lock().unwrap().pop_front())
    }

    fn set_eq(&self, settings: &player_core::EqSettings) {
        self.eq_updates.lock().unwrap().push(settings.clone());
    }
}

pub(super) fn root() -> Arc<Folder> {
    Arc::new(Folder {
        path: "music".into(),
        track_count: 5,
        tracks: ["music/a.FLAC", "music/b.opus", "music/c.mp3", "music/d.mp3"]
            .map(PathBuf::from)
            .into(),
        children: vec![Folder {
            path: "music/live".into(),
            track_count: 1,
            tracks: vec!["music/live/e.mp3".into()],
            children: Vec::new(),
        }],
    })
}

pub(super) fn send(player: &mut Player, message: Message) {
    // Drop the returned tasks. Tests supply their results without an Iced runtime.
    drop(player.update(message));
}

// Exercise the real blocking worker without starting a GUI or running
// unrelated tasks such as persistence, cover loading, or widget operations.
pub(super) fn worker_result(task: Task<Message>) -> Message {
    use iced::futures::StreamExt;
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            while let Some(action) = stream.next().await {
                if let iced_runtime::Action::Output(message) = action {
                    return message;
                }
            }
            panic!("The worker did not return a message.");
        })
}

pub(super) fn listed(player: &mut Player, root: Arc<Folder>) {
    let selected = player.state.selected_folder.as_deref();
    let result = Listing::new(root, selected);
    send(
        player,
        Message::Listed(player.library.request, Ok(Arc::new(result))),
    );
}

pub(super) fn player() -> (Player, Arc<Output>) {
    let output = Arc::new(Output {
        capacity: usize::MAX.into(),
        commands: Mutex::default(),
        events: Mutex::default(),
        snapshot: Mutex::new(PlaybackSnapshot {
            state: PlaybackState::Stopped,
            track: None,
            position: Duration::ZERO,
            duration: None,
            volume: 1.0,
        }),
        eq_updates: Mutex::default(),
    });
    let mut player = Player {
        engine: Some(output.clone()),
        ..Player::default()
    };
    send(&mut player, Message::Picked(Some("music".into())));
    listed(&mut player, root());
    (player, output)
}

pub(super) fn tags(path: &str) -> TrackMetadata {
    TrackMetadata {
        path: path.into(),
        title: Some("Atlantic".into()),
        artist: Some("North Line".into()),
        album: None,
        track_number: None,
        duration: Some(Duration::from_secs(60)),
        codec: Some("MP3".into()),
        sample_rate_hz: Some(44100),
        replay_gain: player_core::ReplayGain::default(),
    }
}

pub(super) fn headless_renderer() -> iced::Renderer {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(<iced::Renderer as iced::advanced::renderer::Headless>::new(
            iced::Font::DEFAULT,
            iced::Pixels(16.0),
            None,
        ))
        .expect("headless renderer should initialize")
}

pub(super) struct ScrollableProbe {
    pub(super) found: Vec<(Option<iced::widget::Id>, iced::Rectangle, iced::Vector)>,
}

impl iced::advanced::widget::Operation for ScrollableProbe {
    fn scrollable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: iced::Rectangle,
        _content_bounds: iced::Rectangle,
        translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.found.push((id.cloned(), bounds, translation));
    }

    fn container(&mut self, _id: Option<&iced::widget::Id>, _bounds: iced::Rectangle) {}

    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }
}

pub(super) fn find_scrollables(
    ui: &mut iced_runtime::user_interface::UserInterface<'_, Message, iced::Theme, iced::Renderer>,
    renderer: &iced::Renderer,
) -> Vec<(Option<iced::widget::Id>, iced::Rectangle, iced::Vector)> {
    let mut probe = ScrollableProbe { found: Vec::new() };
    ui.operate(renderer, &mut probe);
    probe.found
}

pub(super) fn find_text_input_bounds(
    ui: &mut iced_runtime::user_interface::UserInterface<'_, Message, iced::Theme, iced::Renderer>,
    renderer: &iced::Renderer,
    target_id: &'static str,
) -> Option<iced::Rectangle> {
    struct TextInputProbe<'a> {
        target: iced::widget::Id,
        found: &'a mut Option<iced::Rectangle>,
    }

    impl iced::advanced::widget::Operation for TextInputProbe<'_> {
        fn text_input(
            &mut self,
            id: Option<&iced::widget::Id>,
            bounds: iced::Rectangle,
            _state: &mut dyn iced::advanced::widget::operation::TextInput,
        ) {
            if id == Some(&self.target) {
                *self.found = Some(bounds);
            }
        }

        fn container(&mut self, _id: Option<&iced::widget::Id>, _bounds: iced::Rectangle) {}

        fn traverse(
            &mut self,
            operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation),
        ) {
            operate(self);
        }
    }

    let mut found = None;
    let mut probe = TextInputProbe {
        target: iced::widget::Id::new(target_id),
        found: &mut found,
    };
    ui.operate(renderer, &mut probe);
    found
}

pub(super) fn wheel_event(delta_y: f32) -> iced::Event {
    iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
        delta: iced::mouse::ScrollDelta::Lines { x: 0.0, y: delta_y },
    })
}

pub(super) fn click_event() -> iced::Event {
    iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left))
}
