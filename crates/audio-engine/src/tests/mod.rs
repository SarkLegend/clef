use std::time::Duration;

use crossbeam_channel::{Receiver, bounded};

use crate::{
    AudioEngine, AudioEvent,
    output::{Output, Writer},
    pipeline::Pipeline,
};

mod decode;
mod engine;
mod fixtures;
mod formats;
mod output;
mod pipeline;
fn wait_for_event(engine: &AudioEngine, matches: impl Fn(&AudioEvent) -> bool) -> AudioEvent {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        if let Some(event) = engine.try_event().unwrap() {
            if matches(&event) {
                return event;
            }
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    panic!("Decoder did not publish the expected event");
}

pub(super) fn warm_output(writer: &mut Writer, output: &mut Output, rate: u32) {
    let frames = crate::eq::fade_frames(rate) as usize;
    writer.play(true);
    for _ in 0..frames {
        writer.push([0.0, 0.0]);
        let mut sink = [0.0_f32; 2];
        output.render(&mut sink, 2);
    }
}

pub(super) struct Events(Receiver<(u64, AudioEvent)>);

impl Events {
    pub(super) fn try_iter(&self) -> impl Iterator<Item = AudioEvent> {
        self.0.try_iter().map(|(_, event)| event)
    }
}

pub(super) fn pipeline(capacity: usize) -> (Pipeline, Output, Events) {
    let (tx, rx) = bounded(32);
    let (pipeline, output) = Pipeline::new(8000, capacity, tx);
    (pipeline, output, Events(rx))
}
