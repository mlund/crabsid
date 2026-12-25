// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Audio output via cpal. The default device's preferred sample rate and
//! channel layout are used so the player's resampler matches the device exactly.

use crate::engine::{Frame, SILENCE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SampleRate, SizedSample, Stream, StreamConfig};
use std::error::Error;

/// Configuration probed from the default output device, used to construct
/// the player at the right sample rate before the audio stream is started.
pub struct AudioOutput {
    device: cpal::Device,
    config: StreamConfig,
    sample_format: SampleFormat,
    /// Device-native sample rate; engines render at this rate.
    pub sample_rate: u32,
}

/// Sound going out, until this is dropped.
pub struct AudioStream {
    _stream: Stream,
}

impl AudioOutput {
    /// Probes the system default output device.
    pub fn probe() -> Result<Self, Box<dyn Error>> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("no default audio output device")?;
        let supported = device.default_output_config()?;
        let sample_rate: SampleRate = supported.sample_rate();
        let config = StreamConfig {
            channels: supported.channels(),
            sample_rate,
            // Default lets the platform pick a buffer size it actually supports
            // (CoreAudio in particular dislikes Fixed sizes).
            buffer_size: cpal::BufferSize::Default,
        };
        Ok(Self {
            device,
            config,
            sample_format: supported.sample_format(),
            sample_rate,
        })
    }

    /// Starts the audio stream. `fill` provides stereo, which is spread over
    /// however many channels the device has.
    pub fn start<F>(self, fill: F) -> Result<AudioStream, Box<dyn Error>>
    where
        F: FnMut(&mut [Frame]) + Send + 'static,
    {
        let stream = match self.sample_format {
            SampleFormat::F32 => build_stream::<f32, _>(&self.device, &self.config, fill)?,
            SampleFormat::I16 => build_stream::<i16, _>(&self.device, &self.config, fill)?,
            SampleFormat::U16 => build_stream::<u16, _>(&self.device, &self.config, fill)?,
            other => return Err(format!("unsupported audio sample format: {other:?}").into()),
        };
        stream.play()?;
        Ok(AudioStream { _stream: stream })
    }
}

fn build_stream<T, F>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut fill: F,
) -> Result<Stream, cpal::BuildStreamError>
where
    T: SizedSample + FromSample<f32>,
    F: FnMut(&mut [Frame]) + Send + 'static,
{
    let channels = config.channels as usize;
    let mut stereo = Vec::<Frame>::new();
    device.build_output_stream(
        config,
        move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
            stereo.resize(output.len() / channels, SILENCE);
            fill(&mut stereo);
            for (slots, frame) in output.chunks_mut(channels).zip(&stereo) {
                spread(*frame, slots);
            }
        },
        |err| eprintln!("audio stream error: {err}"),
        None,
    )
}

/// Writes one frame to a device's channels. Alternating the sides keeps mono
/// music equally loud in every speaker, however many there are.
fn spread<T: FromSample<f32> + SizedSample>([left, right]: Frame, slots: &mut [T]) {
    if let [mono] = slots {
        *mono = T::from_sample(f32::midpoint(left, right));
        return;
    }
    for pair in slots.chunks_mut(2) {
        for (slot, side) in pair.iter_mut().zip([left, right]) {
            *slot = T::from_sample(side);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! spread_tests {
        ($($name:ident: $frame:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let mut slots = $expected.map(|_| 9.0_f32);
                    spread($frame, &mut slots);
                    assert_eq!(slots, $expected);
                }
            )*
        };
    }

    spread_tests! {
        mono_device_gets_the_average: [1.0, 0.5] => [0.75],
        stereo_device_gets_both_sides: [1.0, 0.5] => [1.0, 0.5],
        surround_device_repeats_the_sides: [1.0, 0.5] => [1.0, 0.5, 1.0, 0.5, 1.0, 0.5],
        odd_channel_count_is_filled: [1.0, 0.5] => [1.0, 0.5, 1.0],
        // Invariant: mono tunes sound as before on a mono device.
        equal_sides_survive_mono_exactly: [0.1, 0.1] => [0.1],
    }
}
