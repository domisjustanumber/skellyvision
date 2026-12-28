//! The sensors of the board that Linux shows in sysfs: the temperature of the chip, and the analogue
//! inputs of a Rockchip SoC. A system without them has no features for them.

use std::fs;
use std::path::{Path, PathBuf};

/// The thermal zones that have the temperature of the main chip. A laptop has others, for example of
/// its battery.
const CHIP_ZONES: [&str; 3] = ["cpu-thermal", "soc-thermal", "x86_pkg_temp"];
/// The registers have room for this number of analogue inputs.
pub const MAX_ANALOG_INPUTS: usize = 16;

#[derive(Debug, Default)]
pub struct BoardSensors {
    temperature: Option<PathBuf>,
    /// The raw values of the analogue inputs, input 0 first.
    inputs: Vec<PathBuf>,
    volts_per_step: f64,
}

impl BoardSensors {
    /// Finds the sensors under `sys`, which is `/sys`.
    pub fn find(sys: &Path) -> Self {
        let temperature = folders(&sys.join("class/thermal"))
            .into_iter()
            .find(|d| CHIP_ZONES.contains(&text(&d.join("type")).as_str()))
            .map(|d| d.join("temp"));
        let adc = folders(&sys.join("bus/iio/devices"))
            .into_iter()
            .find(|d| text(&d.join("name")).ends_with("saradc"));
        let mut sensors = Self {
            temperature,
            ..Self::default()
        };
        if let Some(adc) = adc
            && let Some(millivolts) = number(&adc.join("in_voltage_scale"))
        {
            sensors.volts_per_step = millivolts / 1000.0;
            sensors.inputs = (0..MAX_ANALOG_INPUTS)
                .map(|i| adc.join(format!("in_voltage{i}_raw")))
                .take_while(|p| p.exists())
                .collect();
        }
        sensors
    }

    pub fn has_temperature(&self) -> bool {
        self.temperature.is_some()
    }

    pub fn analog_inputs(&self) -> usize {
        self.inputs.len()
    }

    /// The temperature of the chip in degrees Celsius.
    pub fn temperature_c(&self) -> Option<f64> {
        Some(number(self.temperature.as_ref()?)? / 1000.0)
    }

    /// The voltage at an analogue input.
    pub fn analog_input_v(&self, input: usize) -> Option<f64> {
        Some(number(self.inputs.get(input)?)? * self.volts_per_step)
    }
}

fn folders(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

fn text(file: &Path) -> String {
    fs::read_to_string(file)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn number(file: &Path) -> Option<f64> {
    text(file).parse().ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A folder with the sensors of a LuckFox Aura, and a battery zone before the zone of the chip.
    pub fn aura_sys() -> tempfile::TempDir {
        let sys = tempfile::tempdir().unwrap();
        let write = |name: &str, value: &str| {
            let file = sys.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, value).unwrap();
        };
        write("class/thermal/thermal_zone0/type", "acpitz\n");
        write("class/thermal/thermal_zone0/temp", "1000\n");
        write("class/thermal/thermal_zone1/type", "cpu-thermal\n");
        write("class/thermal/thermal_zone1/temp", "50270\n");
        write("bus/iio/devices/device0/name", "accel_3d\n");
        write("bus/iio/devices/device1/name", "21f10000.saradc\n");
        write("bus/iio/devices/device1/in_voltage_scale", "0.25\n");
        write("bus/iio/devices/device1/in_voltage0_raw", "8000\n");
        write("bus/iio/devices/device1/in_voltage1_raw", "400\n");
        sys
    }

    #[test]
    fn the_sensors_give_degrees_and_volts() {
        let sys = aura_sys();
        let s = BoardSensors::find(sys.path());
        assert_eq!(s.temperature_c(), Some(50.27));
        assert_eq!(s.analog_inputs(), 2);
        assert_eq!(s.analog_input_v(0), Some(2.0));
        assert_eq!(s.analog_input_v(1), Some(0.1));
        assert_eq!(s.analog_input_v(2), None);
    }

    #[test]
    fn a_system_without_sensors_has_none() {
        let sys = tempfile::tempdir().unwrap();
        let s = BoardSensors::find(sys.path());
        assert!(!s.has_temperature() && s.analog_inputs() == 0);
        assert_eq!(s.temperature_c(), None);
    }
}
