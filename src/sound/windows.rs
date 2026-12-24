//! Sound on Windows, by waveOut and waveIn: they take any rate and follow the device that is chosen.
use super::{Clip, RATE};
use crate::Error;
use std::ptr::{null_mut, read_volatile};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Duration;
use windows_sys::Win32::Media::Audio::*;
use windows_sys::Win32::Media::*;

const HEAD: u32 = size_of::<WAVEHDR>() as u32;
const DONE: u32 = WHDR_DONE;

/// 16 bits a sample, as the clips have them.
fn format(channels: u8, rate: u32) -> WAVEFORMATEX {
    let frame = channels as u16 * 2;
    WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: channels as u16, nSamplesPerSec: rate, nAvgBytesPerSec: rate * frame as u32, nBlockAlign: frame, wBitsPerSample: 16, cbSize: 0 }
}

/// Whether Windows is through with it. It writes there from a thread of its own.
fn done(head: *const WAVEHDR) -> bool {
    // SAFETY: the caller's own header, which lives; the flags are one aligned number (the struct is packed, so read by its place).
    unsafe { read_volatile((&raw const (*head).dwFlags).cast::<[u8; 4]>()) }.iter().rev().fold(0, |n, b| n << 8 | *b as u32) & DONE != 0
}

/// Stops when dropped.
pub struct Playing {
    out: HWAVEOUT,
    head: Box<WAVEHDR>,
    _clip: Arc<Clip>, // read from while it plays
}

// SAFETY: the handle may be used from any thread.
unsafe impl Send for Playing {}

pub fn play(clip: Arc<Clip>) -> Result<Playing, Error> {
    let failed = |code: u32| Error::from(if code == MMSYSERR_NODRIVER || code == MMSYSERR_BADDEVICEID { "This computer has nothing to play sound with.".into() } else { format!("The sound could not be played ({code}).") });
    let format = format(clip.channels, clip.rate);
    let mut out = null_mut();
    // SAFETY: the format lives through the call; without a callback there is nothing else to keep.
    let code = unsafe { waveOutOpen(&mut out, WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL) };
    if code != MMSYSERR_NOERROR {
        return Err(failed(code));
    }
    // SAFETY: all zero is a valid header.
    let mut head: Box<WAVEHDR> = Box::new(unsafe { std::mem::zeroed() });
    head.lpData = clip.samples.as_ptr().cast_mut().cast();
    head.dwBufferLength = clip.samples.len() as u32 * 2;
    let mut playing = Playing { out, head, _clip: clip };
    // SAFETY: the samples and the header stay where they are until drop() has taken them back. They are only read.
    let code = unsafe {
        match waveOutPrepareHeader(out, &mut *playing.head, HEAD) {
            MMSYSERR_NOERROR => waveOutWrite(out, &mut *playing.head, HEAD),
            code => code,
        }
    };
    if code == MMSYSERR_NOERROR { Ok(playing) } else { Err(failed(code)) }
}

impl Playing {
    /// How it ended, once it has.
    pub fn over(&mut self) -> Option<Result<(), Error>> {
        done(&*self.head).then_some(Ok(()))
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        // SAFETY: opened in play() and given up only here. After the reset nothing is read any more.
        unsafe {
            waveOutReset(self.out);
            waveOutUnprepareHeader(self.out, &mut *self.head, HEAD);
            waveOutClose(self.out);
        }
    }
}

/// Stops when dropped.
pub struct Recording {
    end: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

pub fn record(tell: Sender<Vec<i16>>) -> Result<Recording, Error> {
    let format = format(1, RATE);
    let (opened, news) = std::sync::mpsc::channel();
    let end = Arc::new(AtomicBool::new(false));
    let over = end.clone();
    // All on one thread, which looks at its buffers twenty times a second.
    let thread = std::thread::spawn(move || {
        const LONG: usize = RATE as usize / 20;
        let mut into = null_mut();
        // SAFETY: the format lives through the call; without a callback there is nothing else to keep.
        let code = unsafe { waveInOpen(&mut into, WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL) };
        if code != MMSYSERR_NOERROR {
            let _ = opened.send(code);
            return;
        }
        let mut sound = vec![[0i16; LONG]; 8];
        // SAFETY: all zero is a valid header. Buffers and headers stay in place until they are taken back below.
        unsafe {
            let mut heads: Vec<WAVEHDR> = vec![std::mem::zeroed(); sound.len()];
            for (head, sound) in heads.iter_mut().zip(&mut sound) {
                head.lpData = sound.as_mut_ptr().cast();
                head.dwBufferLength = LONG as u32 * 2;
                waveInPrepareHeader(into, head, HEAD);
                waveInAddBuffer(into, head, HEAD);
            }
            let _ = opened.send(waveInStart(into));
            let mut next = 0;
            while !over.load(Relaxed) {
                if !done(&heads[next]) {
                    std::thread::sleep(Duration::from_millis(15));
                    continue;
                }
                let got = heads[next].dwBytesRecorded as usize / 2;
                if tell.send(std::slice::from_raw_parts(sound[next].as_ptr(), got.min(LONG)).to_vec()).is_err() {
                    break;
                }
                heads[next].dwFlags &= !DONE;
                if waveInAddBuffer(into, &mut heads[next], HEAD) != MMSYSERR_NOERROR {
                    break; // it was unplugged
                }
                next = (next + 1) % heads.len();
            }
            waveInReset(into);
            for head in &mut heads {
                waveInUnprepareHeader(into, head, HEAD);
            }
            waveInClose(into);
        }
    });
    let recording = Recording { end, thread: Some(thread) };
    match news.recv().unwrap_or(MMSYSERR_ERROR) {
        MMSYSERR_NOERROR => Ok(recording),
        MMSYSERR_NODRIVER | MMSYSERR_BADDEVICEID => Err("This computer has no microphone.".into()),
        code => Err(format!("The microphone cannot be used ({code}). See Settings, Privacy & security, Microphone: desktop apps must be let to it.").into()),
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.end.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
