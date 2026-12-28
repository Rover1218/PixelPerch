use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT, SND_PURGE};
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReminderKind {
    Water,
    Habit,
}

#[derive(Default)]
struct RingSlot {
    running: Option<Arc<AtomicBool>>,
}

static WATER_RING: Mutex<RingSlot> = Mutex::new(RingSlot { running: None });
static HABIT_RING: Mutex<RingSlot> = Mutex::new(RingSlot { running: None });
static SOUND_LOCK: Mutex<()> = Mutex::new(());

pub fn start(kind: ReminderKind) {
    stop(kind);
    let flag = Arc::new(AtomicBool::new(true));
    {
        let mut g = slot(kind).lock().unwrap_or_else(|e| e.into_inner());
        g.running = Some(flag.clone());
    }
    let path = ensure_wav(kind);
    thread::Builder::new().name(format!("reminder-ring-{kind:?}")).spawn(move || {
        // rhythmic repeat until stopped
        while flag.load(Ordering::SeqCst) {
            play_file(&path);
            // wait for pattern duration + gap
            for _ in 0..30 {
                if !flag.load(Ordering::SeqCst) { break; }
                thread::sleep(Duration::from_millis(100));
            }
            if !flag.load(Ordering::SeqCst) { break; }
            // gap between repeats
            for _ in 0..20 {
                if !flag.load(Ordering::SeqCst) { break; }
                thread::sleep(Duration::from_millis(100));
            }
        }
        let _guard = SOUND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { let _ = PlaySoundW(PCWSTR::null(), None, SND_PURGE); }
    }).ok();
}

pub fn stop(kind: ReminderKind) {
    let mut g = slot(kind).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(flag) = g.running.take() {
        flag.store(false, Ordering::SeqCst);
    }
    let _guard = SOUND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { let _ = PlaySoundW(PCWSTR::null(), None, SND_PURGE); }
}

pub fn stop_all() {
    stop(ReminderKind::Water);
    stop(ReminderKind::Habit);
}

pub fn is_ringing(kind: ReminderKind) -> bool {
    let g = slot(kind).lock().unwrap_or_else(|e| e.into_inner());
    g.running.as_ref().is_some_and(|f| f.load(Ordering::SeqCst))
}

fn slot(kind: ReminderKind) -> &'static Mutex<RingSlot> {
    match kind {
        ReminderKind::Water => &WATER_RING,
        ReminderKind::Habit => &HABIT_RING,
    }
}

fn play_file(path: &PathBuf) {
    let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let _guard = SOUND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let _ = PlaySoundW(PCWSTR(wide.as_ptr()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
    }
}

fn ensure_wav(kind: ReminderKind) -> PathBuf {
    let name = match kind { ReminderKind::Water => "pixelperch-reminder-water.wav", ReminderKind::Habit => "pixelperch-reminder-habit.wav" };
    let path = std::env::temp_dir().join(name);
    if !path.exists() {
        let bytes = make_wav(kind);
        let _ = fs::write(&path, bytes);
    }
    path
}

fn make_wav(kind: ReminderKind) -> Vec<u8> {
    // 16-bit PCM mono 22.05kHz WAV with a short pleasant rhythmic pattern.
    let sample_rate: u32 = 22_050;
    let (notes, gap_ms, repeat): (&[(f32, u32)], u32, usize) = match kind {
        // Water: soft rising triad, gentle
        ReminderKind::Water => (&[(740.0, 140), (988.0, 140), (1175.0, 180)], 90, 2),
        // Habit/medication: distinct rhythmic two-note pattern
        ReminderKind::Habit => (&[(880.0, 120), (660.0, 120), (880.0, 160)], 70, 3),
    };

    let mut samples: Vec<i16> = Vec::new();
    for _ in 0..repeat {
        for (freq, ms) in notes.iter().copied() {
            push_tone(&mut samples, sample_rate, freq, ms);
            push_silence(&mut samples, sample_rate, gap_ms);
        }
        push_silence(&mut samples, sample_rate, 140);
    }

    let mut bytes: Vec<u8> = Vec::with_capacity(44 + samples.len() * 2);
    let data_len = (samples.len() * 2) as u32;
    let byte_rate = sample_rate * 2;
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // channels
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes()); // block align
    bytes.extend_from_slice(&16u16.to_le_bytes()); // bits
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    bytes
}

fn push_tone(out: &mut Vec<i16>, sample_rate: u32, freq: f32, ms: u32) {
    let n = (sample_rate as usize * ms as usize) / 1000;
    for i in 0..n {
        let t = i as f32 / sample_rate as f32;
        let env = envelope(i, n);
        let wave = (2.0 * std::f32::consts::PI * freq * t).sin();
        let soft = (wave * 0.75 + (2.0 * std::f32::consts::PI * freq * 2.0 * t).sin() * 0.12).clamp(-1.0, 1.0);
        let v = (soft * env * 0.28 * i16::MAX as f32) as i16;
        out.push(v);
    }
}

fn push_silence(out: &mut Vec<i16>, sample_rate: u32, ms: u32) {
    let n = (sample_rate as usize * ms as usize) / 1000;
    out.extend(std::iter::repeat_n(0i16, n));
}

fn envelope(i: usize, n: usize) -> f32 {
    let a = ((n as f32) * 0.08).max(1.0);
    let r = ((n as f32) * 0.20).max(1.0);
    if (i as f32) < a { i as f32 / a }
    else if i as f32 > (n as f32 - r) { (n as f32 - i as f32) / r }
    else { 1.0 }
}
