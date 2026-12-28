//! Gives a USB camera to each channel with `usb = "any"` (spec section 9).
//!
//! A receiver knows a camera by its channel, so a camera must keep its channel. The bridge writes
//! which camera had which channel in a small file, and uses it at the next start.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::camera::{FoundCamera, native_backend};
use crate::config::{CameraSource, Config, UvcAddress};

/// The camera that had a channel last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Known {
    place: String,
    unit: Option<String>,
}

/// The channels with `usb = "any"`, and the cameras that they have and had.
pub struct UsbSlots {
    slots: Vec<usize>,
    file: Option<PathBuf>,
    known: BTreeMap<usize, Known>,
    current: BTreeMap<usize, UvcAddress>,
}

/// The USB cameras of this computer.
pub fn find() -> Vec<FoundCamera> {
    native_backend()
        .map(|b| b.usb_cameras())
        .unwrap_or_default()
}

impl UsbSlots {
    pub fn new(cfg: &Config) -> Self {
        let slots: Vec<usize> = cfg
            .cameras
            .iter()
            .filter(|c| address(&c.source) == Some(&UvcAddress::Any))
            .map(|c| c.channel)
            .collect();
        let file = cfg.usb_memory.clone().filter(|_| !slots.is_empty());
        let mut known: BTreeMap<usize, Known> = BTreeMap::new();
        if let Some(text) = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()) {
            match serde_json::from_str(&text) {
                Ok(k) => known = k,
                Err(e) => log::warn!("the file with the channels of the USB cameras is bad: {e}"),
            }
            known.retain(|slot, _| slots.contains(slot));
        }
        Self {
            slots,
            file,
            known,
            current: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// The config with an address for each channel that gets a camera. A channel with no camera
    /// keeps `Any`, which does not open. With `replace`, a new camera can take the channel of a
    /// camera that is not there, when no other channel is free.
    pub fn assign(&mut self, cfg: &Config, found: &[FoundCamera], replace: bool) -> Config {
        let found = self.not_claimed(cfg, found);
        let mut out = cfg.clone();
        self.current.clear();
        for (slot, i) in self.plan(&found, replace) {
            let f = found[i];
            for c in &mut out.cameras {
                if let (true, CameraSource::Uvc(u)) = (c.channel == slot, &mut c.source) {
                    u.address = f.address.clone();
                }
            }
            self.current.insert(slot, f.address.clone());
            self.known.insert(
                slot,
                Known {
                    place: f.place.clone(),
                    unit: f.unit.clone(),
                },
            );
        }
        out
    }

    /// Whether a new start of the bridge would give a camera to a different channel.
    pub fn changed(&self, cfg: &Config, found: &[FoundCamera]) -> bool {
        let found = self.not_claimed(cfg, found);
        self.plan(&found, true)
            .iter()
            .any(|(slot, i)| self.current.get(slot) != Some(&found[*i].address))
    }

    /// Writes the channels to the file, when they are not the same as in the file.
    pub fn save(&self) -> Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let text = serde_json::to_string_pretty(&self.known)?;
        if std::fs::read_to_string(file).is_ok_and(|old| old == text) {
            return Ok(());
        }
        // A loss of power must not leave half a file.
        let new = file.with_extension("new");
        let write = || {
            let mut f = std::fs::File::create(&new)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&new, file)
        };
        write().with_context(|| format!("write {}", file.display()))
    }

    /// The cameras that no other channel of the config names.
    fn not_claimed<'a>(&self, cfg: &Config, found: &'a [FoundCamera]) -> Vec<&'a FoundCamera> {
        found
            .iter()
            .filter(|f| {
                !cfg.cameras
                    .iter()
                    .any(|c| address(&c.source) == Some(&f.address))
            })
            .collect()
    }

    /// The camera of each channel, as an index in `found`.
    fn plan(&self, found: &[&FoundCamera], replace: bool) -> BTreeMap<usize, usize> {
        let mut plan = BTreeMap::new();
        let mut free: Vec<usize> = (0..found.len()).collect();
        // The same camera in the same place.
        for (slot, k) in &self.known {
            let same = |i: &usize| found[*i].place == k.place && found[*i].unit == k.unit;
            if let Some(at) = free.iter().position(same) {
                plan.insert(*slot, free.remove(at));
            }
        }
        // The same camera in a new place. Many cheap cameras have the same serial number, so this
        // is certain only when one camera and one channel have it.
        for (slot, k) in &self.known {
            if plan.contains_key(slot) || k.unit.is_none() {
                continue;
            }
            let one = found.iter().filter(|f| f.unit == k.unit).count() == 1
                && self.known.values().filter(|o| o.unit == k.unit).count() == 1;
            let at = free.iter().position(|i| found[*i].unit == k.unit);
            if let (true, Some(at)) = (one, at) {
                plan.insert(*slot, free.remove(at));
            }
        }
        // A new camera: first a channel that no camera had.
        for i in free {
            let slot = self
                .slots
                .iter()
                .filter(|s| !plan.contains_key(*s))
                .filter(|s| replace || !self.known.contains_key(*s))
                .min_by_key(|s| (self.known.contains_key(*s), **s));
            match slot {
                Some(s) => plan.insert(*s, i),
                None => break,
            };
        }
        plan
    }
}

fn address(source: &CameraSource) -> Option<&UvcAddress> {
    match source {
        CameraSource::Uvc(u) => Some(&u.address),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(port: &str, unit: Option<&str>) -> FoundCamera {
        FoundCamera {
            address: UvcAddress::UsbPort(port.into()),
            place: port.into(),
            unit: unit.map(Into::into),
        }
    }

    /// Channel 0 has a fixed port. Channels 1 and 2 take any USB camera.
    fn config(file: Option<PathBuf>) -> Config {
        let mut c = Config::parse(
            "[[camera]]\nchannel = 0\nusb_port = \"9-1\"\n\
             [[camera]]\nchannel = 1\nusb = \"any\"\n[[camera]]\nchannel = 2\nusb = \"any\"\n",
        )
        .unwrap();
        c.usb_memory = file;
        c
    }

    fn ports(c: &Config) -> Vec<Option<&str>> {
        c.cameras[1..]
            .iter()
            .map(|c| match address(&c.source) {
                Some(UvcAddress::UsbPort(p)) => Some(p.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_camera_on_any_port_gets_a_channel_and_a_named_port_stays_with_its_own() {
        let cfg = config(None);
        let mut s = UsbSlots::new(&cfg);
        let found = [camera("9-1", None), camera("1-1.2", None)];
        assert_eq!(ports(&s.assign(&cfg, &found, false)), [Some("1-1.2"), None]);
        assert!(!s.changed(&cfg, &found));
        let more = [camera("1-1.1", None), camera("1-1.2", None)];
        assert!(s.changed(&cfg, &more));
        let now = s.assign(&cfg, &more, true);
        assert_eq!(ports(&now), [Some("1-1.2"), Some("1-1.1")]);
        assert!(!s.changed(&cfg, &[]), "an unplugged camera is not a change");
    }

    #[test]
    fn a_camera_keeps_its_channel_when_the_other_is_gone_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config(Some(dir.path().join("usb.json")));
        // The two cameras have the same serial number, as cheap cameras do.
        let (a, b) = (camera("1-1", Some("x")), camera("1-2", Some("x")));
        let mut s = UsbSlots::new(&cfg);
        s.assign(&cfg, &[a, b.clone()], false);
        s.save().unwrap();
        let mut s = UsbSlots::new(&cfg);
        assert_eq!(ports(&s.assign(&cfg, &[b], false)), [None, Some("1-2")]);
    }

    #[test]
    fn a_camera_with_its_own_serial_number_keeps_its_channel_on_a_new_port() {
        let cfg = config(None);
        let mut s = UsbSlots::new(&cfg);
        let (a, b) = (camera("1-1", Some("a")), camera("1-2", Some("b")));
        s.assign(&cfg, &[a.clone(), b], false);
        let found = [a, camera("3-4", Some("b"))];
        assert!(s.changed(&cfg, &found));
        let now = s.assign(&cfg, &found, true);
        assert_eq!(ports(&now), [Some("1-1"), Some("3-4")]);
    }

    #[test]
    fn a_new_camera_takes_the_channel_of_a_missing_one_only_when_it_must() {
        let cfg = config(None);
        let mut s = UsbSlots::new(&cfg);
        s.assign(&cfg, &[camera("1-1", None)], false);
        // One channel is free, so the missing camera keeps its own.
        let now = s.assign(&cfg, &[camera("1-2", None)], true);
        assert_eq!(ports(&now), [None, Some("1-2")]);
        // No channel is free: not at the start, when the missing camera can still come.
        let found = [camera("1-2", None), camera("1-3", None)];
        assert_eq!(ports(&s.assign(&cfg, &found, false)), [None, Some("1-2")]);
        let now = s.assign(&cfg, &found, true);
        assert_eq!(ports(&now), [Some("1-3"), Some("1-2")]);
    }

    #[test]
    fn a_bad_file_is_the_same_as_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("usb.json");
        std::fs::write(&file, "{").unwrap();
        let cfg = config(Some(file));
        let mut s = UsbSlots::new(&cfg);
        let now = s.assign(&cfg, &[camera("1-1", None)], false);
        assert_eq!(ports(&now), [Some("1-1"), None]);
        s.save().unwrap();
    }
}
