//! Audio devices, playback, recording and file handling.
pub mod decode;
pub mod player;
pub mod process;
pub mod recorder;
pub mod track;

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Input,
    Output,
}

/// A device as the settings show it. `id` stays the same between sessions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

pub fn devices(direction: Direction) -> Result<Vec<DeviceInfo>> {
    let host = cpal::default_host();
    let mut out = Vec::new();
    for device in host.devices().context("can't list audio devices")? {
        let matches = match direction {
            Direction::Input => device.supports_input(),
            Direction::Output => device.supports_output(),
        };
        let (true, Ok(id), Ok(description)) = (matches, device.id(), device.description()) else {
            continue;
        };
        let id = id.to_string();
        // Monitors record what the speakers play, not a microphone.
        if direction == Direction::Input && id.ends_with(".monitor") {
            continue;
        }
        out.push(DeviceInfo { id, name: description.name().to_owned() });
    }
    Ok(out)
}

/// The chosen device, or the system default when none is chosen or it is unplugged.
fn find_device(direction: Direction, id: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if let Some(id) = id
        && let Ok(mut devices) = host.devices()
        && let Some(device) = devices.find(|d| d.id().is_ok_and(|found| found.to_string() == id))
    {
        return Ok(device);
    }
    match direction {
        Direction::Input => host.default_input_device().context("no microphone was found"),
        Direction::Output => host.default_output_device().context("no audio output was found"),
    }
}
