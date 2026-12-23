---
name: rust-audio-realtime
description: 'Use when creating or editing `crates/audio-engine` or touching real-time audio playback paths in the native Rust player.'
---

# Real-time audio engine

- Keep the `cpal` output callback strictly real-time safe. Never allocate on the heap, acquire a `Mutex` or `RwLock`, panic or call `unwrap` or `expect`, log, or perform file I/O. Allocate buffers before starting the stream.
- Use two playback threads. The decoder thread uses `symphonia` to decode PCM, upmixes mono, converts to the output sample rate, and writes interleaved stereo `f32` PCM to a `ringbuf` SPSC buffer. The `cpal` callback reads from that buffer, applies lock-free gain, and zero-fills any unwritten output on underrun. Store gain as `f32::to_bits` in an `AtomicU32` and recover it with `f32::from_bits` in the callback.
- Send `Play`, `Pause`, `Resume`, `Stop`, `Seek`, `SetVolume`, and `PreloadNext` to the decoder thread over a bounded lock-free `crossbeam-channel` with a positive capacity. Keep channel operations out of the callback.
- Pre-open the next track on the decoder thread and start feeding its PCM immediately after the current track's final frame. Keep the ring buffer fed across EOF for gapless playback.
- Isolate decoding, seeking, gain scaling, and the ring-buffer pipeline from physical `cpal` devices. Unit-test these paths headlessly with synthetic WAV fixtures.
- Before using an unfamiliar `symphonia`, `cpal`, or `ringbuf` API, check the exact version in `Cargo.lock` and read that version's source in `$CARGO_HOME/registry/src/`.
