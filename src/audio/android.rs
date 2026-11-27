//! Feed Oboe from a Rust-owned thread so Android audio callbacks never run game decoders.
use oboe::{AudioOutputStream, AudioOutputStreamSync, AudioStream, AudioStreamBuilder, Stereo};
use rodio::mixer::{Mixer, MixerSource, mixer};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};

pub(super) struct AndroidOutput {
    mixer: Mixer,
    playback: Option<(Sender<bool>, JoinHandle<()>)>,
}

impl AndroidOutput {
    pub fn open() -> anyhow::Result<Self> {
        let (mixer, source) = mixer(2.try_into().unwrap(), 48000.try_into().unwrap());
        let (control, commands) = mpsc::channel();
        let (ready, opened) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("game-audio".into())
            .spawn(move || {
                if let Err(error) = play(source, commands, ready) {
                    eprintln!("Android audio: {error}");
                }
            })?;
        opened.recv()??;
        Ok(Self {
            mixer,
            playback: Some((control, worker)),
        })
    }

    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }

    pub fn active(&self, active: bool) -> bool {
        self.playback
            .as_ref()
            .is_some_and(|(tx, _)| tx.send(active).is_ok())
    }
}

impl Drop for AndroidOutput {
    fn drop(&mut self) {
        if let Some((control, worker)) = self.playback.take() {
            drop(control);
            let _ = worker.join();
        }
    }
}

fn play(
    mut source: MixerSource,
    commands: Receiver<bool>,
    ready: mpsc::SyncSender<oboe::Status>,
) -> oboe::Status {
    let opened = AudioStreamBuilder::default()
        .set_format::<i16>()
        .set_channel_count::<Stereo>()
        .set_sample_rate(48000)
        .open_stream()
        .and_then(|mut stream| {
            stream.start()?;
            Ok(stream)
        });
    let mut stream = match opened {
        Ok(stream) => stream,
        Err(error) => {
            let _ = ready.send(Err(error));
            return Ok(());
        }
    };
    if ready.send(Ok(())).is_err() {
        return Ok(());
    }

    let mut active = true;
    let mut buffer = [(0i16, 0i16); 480];
    let mut offset = buffer.len();
    loop {
        let request = if active {
            match commands.try_recv() {
                Ok(value) => Some(value),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => break,
            }
        } else {
            let Ok(value) = commands.recv() else { break };
            Some(value)
        };
        if let Some(value) = request {
            if value != active {
                if value {
                    stream.start()?;
                } else {
                    stream.pause()?;
                }
                active = value;
            }
            continue;
        }
        if offset == buffer.len() {
            let mut sample =
                || (source.next().unwrap_or(0.).clamp(-1., 1.) * 32767.).round() as i16;
            for frame in &mut buffer {
                *frame = (sample(), sample());
            }
            offset = 0;
        }
        match stream.write(&buffer[offset..], 20_000_000) {
            Ok(frames) => offset += frames as usize,
            Err(oboe::Error::Timeout | oboe::Error::WouldBlock) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
