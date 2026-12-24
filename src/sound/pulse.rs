//! Sound over PulseAudio's protocol, which PipeWire speaks as well. No system library.
use super::{AHEAD, Clip, RATE};
use crate::Error;
use futures::FutureExt;
use futures::executor::block_on;
use futures::future::BoxFuture;
use pulseaudio::protocol::stream::{BufferAttr, StreamFlags};
use pulseaudio::protocol::{ChannelMap, DEFAULT_SINK, DEFAULT_SOURCE, PlaybackStreamParams, RecordStreamParams, SampleFormat, SampleSpec};
use pulseaudio::{AsPlaybackSource, Client, RecordStream};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::task::{Context, Poll, Waker};

fn connect() -> Result<Client, Error> {
    Client::from_env(c"Mirror Nikki").map_err(|e| format!("The sound of this computer cannot be reached ({e}).").into())
}

fn spec(channels: u8, sample_rate: u32) -> (SampleSpec, ChannelMap) {
    (SampleSpec { format: SampleFormat::S16Le, channels, sample_rate }, if channels == 1 { ChannelMap::mono() } else { ChannelMap::stereo() })
}

fn unplayed(why: impl std::fmt::Display) -> Error {
    format!("The sound could not be played ({why}).").into()
}

/// Stops when dropped.
pub struct Playing {
    done: BoxFuture<'static, Result<(), Error>>,
    _client: Client,
}

pub fn play(clip: Arc<Clip>) -> Result<Playing, Error> {
    let client = connect()?;
    let (sample_spec, channel_map) = spec(clip.channels, clip.rate);
    let frame = clip.channels as usize;
    let bytes = clip.rate * frame as u32 * 2 / 1000 * AHEAD;
    let mut at = 0;
    let give = move |room: &mut [u8]| {
        let rest = &clip.samples[at..];
        let count = rest.len().min(room.len() / 2 / frame * frame);
        rest[..count].iter().zip(room.chunks_exact_mut(2)).for_each(|(s, r)| r.copy_from_slice(&s.to_le_bytes()));
        at += count;
        count * 2
    };
    let params = PlaybackStreamParams {
        sample_spec, channel_map, sink_name: Some(DEFAULT_SINK.to_owned()),
        buffer_attr: BufferAttr { target_length: bytes, ..Default::default() },
        flags: StreamFlags { adjust_latency: true, ..Default::default() },
        ..Default::default()
    };
    let stream = block_on(client.create_playback_stream(params, give.as_playback_source())).map_err(unplayed)?;
    Ok(Playing { done: async move { stream.play_all().await.map_err(unplayed) }.boxed(), _client: client })
}

impl Playing {
    /// How it ended, once it has. Not to be asked again then.
    pub fn over(&mut self) -> Option<Result<(), Error>> {
        match self.done.poll_unpin(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(end) => Some(end),
            Poll::Pending => None,
        }
    }
}

/// Stops when dropped.
pub struct Recording {
    _stream: RecordStream,
    _client: Client,
}

pub fn record(tell: Sender<Vec<i16>>) -> Result<Recording, Error> {
    let client = connect()?;
    let (sample_spec, channel_map) = spec(1, RATE);
    let mut half: VecDeque<u8> = VecDeque::new(); // a sample may come in two pieces
    let sink = move |bytes: &[u8]| {
        half.extend(bytes);
        let mut samples = Vec::with_capacity(half.len() / 2);
        while half.len() > 1 {
            samples.push(i16::from_le_bytes([half.pop_front().unwrap(), half.pop_front().unwrap()]));
        }
        let _ = tell.send(samples);
    };
    let params = RecordStreamParams {
        sample_spec, channel_map, source_name: Some(DEFAULT_SOURCE.to_owned()),
        buffer_attr: BufferAttr { fragment_size: RATE * 2 / 20, ..Default::default() },
        flags: StreamFlags { adjust_latency: true, ..Default::default() },
        ..Default::default()
    };
    let stream = block_on(client.create_record_stream(params, sink)).map_err(|e| Error::from(format!("The microphone cannot be used ({e}).")))?;
    Ok(Recording { _stream: stream, _client: client })
}
