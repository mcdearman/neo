//! Windows' radios, Bluetooth's and Wi-Fi's: whether one is on, and
//! turning it on and off.

use windows::core::Result;
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioState};
pub use windows::Devices::Radios::RadioKind;

fn all(kind: RadioKind) -> Result<Vec<Radio>> {
    let all = Radio::GetRadiosAsync()?.join()?;
    Ok(all.into_iter().filter(|r| r.Kind() == Ok(kind)).collect())
}

/// Whether a radio of this kind is on, or `None` where there is none.
pub fn is_on(kind: RadioKind) -> Option<bool> {
    let radios = all(kind).ok().filter(|r| !r.is_empty())?;
    Some(radios.iter().any(|r| r.State() == Ok(RadioState::On)))
}

/// Turns every radio of this kind on or off.
pub fn set(kind: RadioKind, on: bool) -> bool {
    // On a thread of its own: waiting for these on the window's thread can
    // wait for ever.
    std::thread::spawn(move || -> Result<bool> {
        if Radio::RequestAccessAsync()?.join()? != RadioAccessStatus::Allowed {
            return Ok(false);
        }
        let radios = all(kind)?;
        let mut done = !radios.is_empty();
        for radio in radios {
            done &= radio.SetStateAsync(if on { RadioState::On } else { RadioState::Off })?.join()? == RadioAccessStatus::Allowed;
        }
        Ok(done)
    })
    .join()
    .is_ok_and(|done| done == Ok(true))
}
