//! Sound on macOS, by its audio queues: they take any rate and follow the device that is chosen.
use super::{AHEAD, Clip, RATE};
use crate::Error;
use objc2::runtime::AnyClass;
use objc2::msg_send;
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::Sender;

type Queue = *mut c_void;

#[repr(C)]
struct Format {
    rate: f64,
    id: u32,
    flags: u32,
    packet_bytes: u32,
    packet_frames: u32,
    frame_bytes: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

#[repr(C)]
struct Buffer {
    capacity: u32,
    data: *mut c_void,
    size: u32,
    user: *mut c_void,
    packet_capacity: u32,
    packets: *mut c_void,
    packet_count: u32,
}

type Played = unsafe extern "C" fn(*mut c_void, Queue, *mut Buffer);
type Heard = unsafe extern "C" fn(*mut c_void, Queue, *mut Buffer, *const c_void, u32, *const c_void);

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewOutput(format: *const Format, call: Played, user: *mut c_void, run_loop: *const c_void, mode: *const c_void, flags: u32, queue: *mut Queue) -> i32;
    fn AudioQueueNewInput(format: *const Format, call: Heard, user: *mut c_void, run_loop: *const c_void, mode: *const c_void, flags: u32, queue: *mut Queue) -> i32;
    fn AudioQueueAllocateBuffer(queue: Queue, bytes: u32, buffer: *mut *mut Buffer) -> i32;
    fn AudioQueueEnqueueBuffer(queue: Queue, buffer: *mut Buffer, packets: u32, descriptions: *const c_void) -> i32;
    fn AudioQueueStart(queue: Queue, at: *const c_void) -> i32;
    fn AudioQueueDispose(queue: Queue, now: u8) -> i32;
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {} // for its class AVCaptureDevice

/// 16 bits a sample, as the clips have them.
fn format(channels: u8, rate: u32) -> Format {
    let frame = channels as u32 * 2;
    Format { rate: rate as f64, id: u32::from_be_bytes(*b"lpcm"), flags: 4 | 8, packet_bytes: frame, packet_frames: 1, frame_bytes: frame, channels: channels as u32, bits: 16, reserved: 0 }
}

/// A queue with what its calls need. Both go when this is dropped: the queue first, so that no call comes late.
struct Line<T> {
    queue: Queue,
    user: *mut T,
}

// SAFETY: a queue may be used from any thread, and what it was given goes along with it.
unsafe impl<T: Send> Send for Line<T> {}

impl<T> Drop for Line<T> {
    fn drop(&mut self) {
        // SAFETY: made in play() or record() and given up only here; after a disposal at once there are no more calls.
        unsafe {
            if !self.queue.is_null() {
                AudioQueueDispose(self.queue, 1);
            }
            drop(Box::from_raw(self.user));
        }
    }
}

struct Source {
    clip: Arc<Clip>,
    at: usize,
    held: Arc<AtomicUsize>, // buffers not yet played
}

/// Fills a buffer that was played and gives it back, as long as there is something to say.
unsafe extern "C" fn played(user: *mut c_void, queue: Queue, buffer: *mut Buffer) {
    // SAFETY: `user` is the Source of this queue, which calls from one thread at a time; the buffer is the queue's and this long.
    unsafe {
        let source = &mut *user.cast::<Source>();
        let frame = source.clip.channels as usize;
        let rest = &source.clip.samples[source.at..];
        let count = rest.len().min((*buffer).capacity as usize / 2 / frame * frame);
        std::ptr::copy_nonoverlapping(rest.as_ptr(), (*buffer).data.cast::<i16>(), count);
        source.at += count;
        (*buffer).size = count as u32 * 2;
        if count == 0 || AudioQueueEnqueueBuffer(queue, buffer, 0, null()) != 0 {
            source.held.fetch_sub(1, SeqCst);
        }
    }
}

/// Stops when dropped.
pub struct Playing {
    held: Arc<AtomicUsize>,
    _line: Line<Source>,
}

pub fn play(clip: Arc<Clip>) -> Result<Playing, Error> {
    const BUFFERS: usize = 3;
    let failed = |code: i32| Error::from(format!("The sound could not be played ({code})."));
    let held = Arc::new(AtomicUsize::new(BUFFERS));
    let format = format(clip.channels, clip.rate);
    let bytes = clip.rate * AHEAD / 1000 / 2 * format.frame_bytes;
    let mut line = Line { queue: null_mut(), user: Box::into_raw(Box::new(Source { clip, at: 0, held: held.clone() })) };
    // SAFETY: the format lives through the call, the source as long as the queue. Until it is started, only this thread uses either.
    unsafe {
        let code = AudioQueueNewOutput(&format, played, line.user.cast(), null(), null(), 0, &mut line.queue);
        if code != 0 {
            return Err(failed(code));
        }
        for _ in 0..BUFFERS {
            let mut buffer = null_mut();
            let code = AudioQueueAllocateBuffer(line.queue, bytes, &mut buffer);
            if code != 0 {
                return Err(failed(code));
            }
            played(line.user.cast(), line.queue, buffer);
        }
        let code = AudioQueueStart(line.queue, null());
        if code != 0 {
            return Err(failed(code));
        }
    }
    Ok(Playing { held, _line: line })
}

impl Playing {
    /// How it ended, once it has.
    pub fn over(&mut self) -> Option<Result<(), Error>> {
        (self.held.load(SeqCst) == 0).then_some(Ok(()))
    }
}

/// Stops when dropped.
pub struct Recording {
    _line: Line<Sender<Vec<i16>>>,
}

unsafe extern "C" fn heard(user: *mut c_void, queue: Queue, buffer: *mut Buffer, _: *const c_void, _: u32, _: *const c_void) {
    // SAFETY: `user` is the Sender of this queue; the buffer is the queue's, and `size` of it was written.
    unsafe {
        let samples = std::slice::from_raw_parts((*buffer).data.cast::<i16>(), (*buffer).size as usize / 2);
        let _ = (*user.cast::<Sender<Vec<i16>>>()).send(samples.to_vec());
        AudioQueueEnqueueBuffer(queue, buffer, 0, null());
    }
}

pub fn record(tell: Sender<Vec<i16>>) -> Result<Recording, Error> {
    let failed = |code: i32| Error::from(format!("The microphone cannot be used ({code})."));
    if let Some(class) = AnyClass::get(c"AVCaptureDevice") {
        // SAFETY: the name and types are those of AVFoundation. Not asked yet is 0: then macOS asks once the queue starts.
        let leave: isize = unsafe { msg_send![class, authorizationStatusForMediaType: &*NSString::from_str("soun")] }; // AVMediaTypeAudio
        if leave == 1 || leave == 2 {
            return Err("The microphone is off for this app. Turn it on in System Settings, Privacy & Security, Microphone.".into());
        }
    }
    let format = format(1, RATE);
    let mut line = Line { queue: null_mut(), user: Box::into_raw(Box::new(tell)) };
    // SAFETY: as in play().
    unsafe {
        let code = AudioQueueNewInput(&format, heard, line.user.cast(), null(), null(), 0, &mut line.queue);
        if code != 0 {
            return Err(failed(code));
        }
        for _ in 0..4 {
            let mut buffer = null_mut();
            let code = AudioQueueAllocateBuffer(line.queue, RATE * 2 / 20, &mut buffer);
            if code != 0 {
                return Err(failed(code));
            }
            AudioQueueEnqueueBuffer(line.queue, buffer, 0, null());
        }
        let code = AudioQueueStart(line.queue, null());
        if code != 0 {
            return Err(failed(code));
        }
    }
    Ok(Recording { _line: line })
}
